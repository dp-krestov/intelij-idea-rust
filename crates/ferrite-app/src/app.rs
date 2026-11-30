//! Главное окно Ferrite IDE.

mod agent_ui;
mod buildtool_ui;
mod newproject_ui;
mod structure;
mod ui;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

use eframe::egui::{self, FontId, Key, KeyboardShortcut, Modifiers};
use ferrite_core::check::{self, Diagnostic};
use ferrite_core::diagnostics::{parse_location, Location};
use ferrite_core::outline::{outline, SymbolKind};
use ferrite_core::project::{find_project_root, source_root, walk_files, BuildSystem, Node};
use ferrite_core::runner::{self, JobHandle, RunEvent};
use ferrite_core::search::{self, Hit, SearchMsg};
use ferrite_core::byte_to_char;

use crate::config::Config;
use crate::editor::Tab;
use crate::theme;
use crate::tree;

/// Активное окно инструментов слева (как в IntelliJ: в одной группе виден один инструмент).
#[derive(Clone, Copy, PartialEq, Eq)]
enum LeftTool {
    Project,
    Structure,
}

/// Search Everywhere (Shift Shift).
struct SearchEverywhere {
    query: String,
    files: Vec<PathBuf>,
    selected: usize,
    focus: bool,
    /// Время открытия — для анимации появления.
    born: f64,
}

const CONSOLE_MAX: usize = 20_000;
/// Пауза после последнего нажатия клавиши перед проверкой javac (как в IntelliJ).
const CHECK_DELAY: f64 = 0.8;

#[derive(PartialEq, Clone, Copy)]
enum BottomTab {
    Run,
    Problems,
    Find,
}

struct CheckResult {
    path: PathBuf,
    version: u64,
    result: std::io::Result<Vec<Diagnostic>>,
}

enum Picked {
    Folder(PathBuf),
    File(PathBuf),
    /// Домашняя папка JDK (Add JDK from disk…).
    Jdk(PathBuf),
    /// Папка вывода компилятора (Project Structure).
    Output(PathBuf),
    /// JAR-библиотека (Project Structure → Libraries → +).
    Jar(PathBuf),
    /// Папка для нового проекта (окно New Project).
    NpLocation(PathBuf),
}

#[derive(Clone, Copy, PartialEq)]
enum PickMode {
    Folder,
    File,
    Jdk,
    Output,
    Jar,
    NpLocation,
}

#[derive(Clone, Copy, PartialEq)]
enum LineKind {
    Info,
    Out,
    Err,
}

struct ConsoleLine {
    text: String,
    kind: LineKind,
    loc: Option<Location>,
    /// Что пользователь ввёл на этой строке (stdin) — показывается зелёным после текста программы.
    input: Option<String>,
}

#[derive(Default)]
struct FindState {
    query: String,
    case: bool,
    rx: Option<Receiver<SearchMsg>>,
    cancel: Option<Arc<AtomicBool>>,
    hits: Vec<Hit>,
    status: String,
    focus: bool,
}

enum Dialog {
    NewClass { dir: PathBuf, name: String },
    NewFile { dir: PathBuf, name: String },
    NewFolder { dir: PathBuf, name: String },
    Delete { path: PathBuf },
}

pub struct FerriteApp {
    cfg: Config,
    root: Option<PathBuf>,
    tree: Option<Node>,
    build_sys: BuildSystem,
    tabs: Vec<Tab>,
    active: usize,
    console: VecDeque<ConsoleLine>,
    run_rx: Option<Receiver<RunEvent>>,
    job: Option<JobHandle>,
    stdin_line: String,
    /// Была ли программа запущена в прошлом кадре (чтобы дать фокус вводу при старте).
    console_had_job: bool,
    bottom: BottomTab,
    show_bottom: bool,
    left: Option<LeftTool>,
    show_notifications: bool,
    notifications: Vec<String>,
    last_status: String,
    expanded: HashSet<PathBuf>,
    tree_selected: Option<PathBuf>,
    /// Вид Java-файла для иконки в дереве (класс/интерфейс/enum/record), читается лениво.
    java_kinds: HashMap<PathBuf, (Option<std::time::SystemTime>, Option<(SymbolKind, bool)>)>,
    /// Настройки проекта (Project Structure), уже применённые к сборке.
    proj: ferrite_core::settings::ProjectSettings,
    /// Открытое окно Project Structure.
    ps: Option<structure::PsState>,
    /// Найденные JDK (ищутся при первом открытии списка SDK).
    detected_jdks: Option<Vec<ferrite_core::jdk::Jdk>>,
    /// Открытое окно Run Anything.
    run_any: Option<structure::RunAnything>,
    /// Окно AI-агента.
    agent: agent_ui::AgentPanel,
    show_agent: bool,
    /// Окно Gradle / Maven.
    build_tool: buildtool_ui::BuildToolState,
    show_build_tool: bool,
    /// Окно New Project.
    new_project: Option<newproject_ui::NewProjectDialog>,
    last_ctrl: f64,
    ctrl_was_down: bool,
    search: Option<SearchEverywhere>,
    last_shift: f64,
    shift_was_down: bool,
    settings_open: bool,
    settings_page: u8,
    settings_filter: String,
    menu_open: bool,
    main_classes: Option<Vec<String>>,
    /// Всплывающие уведомления в правом нижнем углу.
    toasts: Vec<crate::fx::Toast>,
    /// Последнее открытое левое окно — чтобы панель плавно сворачивалась с прежним содержимым.
    last_left: LeftTool,
    /// (число ошибок, когда оно изменилось) — для короткой пульсации индикатора.
    err_pulse: (usize, f64),
    /// Время первого кадра — для экрана загрузки.
    splash_start: Option<f64>,
    /// Где был последний клик: 0 — редактор, 1 — левое окно инструментов, 2 — нижнее (для подсветки полосы).
    focus_area: u8,
    left_rect: egui::Rect,
    bottom_rect: egui::Rect,
    welcome_page: usize,
    welcome_filter: String,
    find: FindState,
    dialog: Option<Dialog>,
    status: String,
    mem: (f64, String),
    was_focused: bool,
    last_main: Option<String>,
    /// Последняя строка консоли не завершена переводом строки (вывод через `print`).
    console_open: bool,
    check_tx: std::sync::mpsc::Sender<CheckResult>,
    check_rx: Receiver<CheckResult>,
    check_running: bool,
    javac_missing: bool,
    picker_rx: Option<Receiver<Picked>>,
    ctx: egui::Context,
}

impl FerriteApp {
    pub fn new(cc: &eframe::CreationContext<'_>, arg: Option<PathBuf>) -> Self {
        let cfg = Config::load();
        theme::set_accent(cfg.accent);
        theme::set_text_aa(cfg.text_aa);
        theme::set_rainbow(cfg.rainbow);
        theme::set_font_weight(cfg.font_weight);
        theme::set_hint_mode(cfg.hint_mode);
        theme::apply(&cc.egui_ctx, cfg.dark, cfg.font_size);
        let (check_tx, check_rx) = channel();
        let mut app = FerriteApp {
            cfg,
            root: None,
            tree: None,
            build_sys: BuildSystem::Plain,
            tabs: Vec::new(),
            active: 0,
            console: VecDeque::new(),
            run_rx: None,
            job: None,
            stdin_line: String::new(),
            console_had_job: false,
            bottom: BottomTab::Run,
            show_bottom: false,
            left: Some(LeftTool::Project),
            show_notifications: false,
            notifications: Vec::new(),
            last_status: String::new(),
            expanded: HashSet::new(),
            tree_selected: None,
            java_kinds: HashMap::new(),
            proj: Default::default(),
            ps: None,
            detected_jdks: None,
            run_any: None,
            agent: Default::default(),
            show_agent: false,
            build_tool: Default::default(),
            show_build_tool: false,
            new_project: None,
            last_ctrl: -10.0,
            ctrl_was_down: false,
            search: None,
            last_shift: -10.0,
            shift_was_down: false,
            settings_open: false,
            settings_page: 0,
            settings_filter: String::new(),
            menu_open: false,
            main_classes: None,
            toasts: Vec::new(),
            last_left: LeftTool::Project,
            err_pulse: (0, 0.0),
            splash_start: None,
            focus_area: 0,
            left_rect: egui::Rect::NOTHING,
            bottom_rect: egui::Rect::NOTHING,
            welcome_page: 0,
            welcome_filter: String::new(),
            find: FindState::default(),
            dialog: None,
            status: String::new(),
            mem: (-10.0, String::new()),
            was_focused: true,
            last_main: None,
            console_open: false,
            check_tx,
            check_rx,
            check_running: false,
            javac_missing: false,
            picker_rx: None,
            ctx: cc.egui_ctx.clone(),
        };
        let start = arg.or_else(|| app.cfg.recent.first().cloned());
        if let Some(p) = start {
            if p.is_dir() {
                app.open_project(p);
            } else if p.is_file() {
                if let Some(parent) = find_project_root(&p).or_else(|| p.parent().map(Path::to_path_buf)) {
                    app.open_project(parent.to_path_buf());
                }
                app.open_file(&p);
            }
        }
        app
    }

    fn font(&self) -> FontId {
        FontId::monospace(self.cfg.font_size)
    }

    // ---------- проект и файлы ----------

    fn open_project(&mut self, root: PathBuf) {
        let root = root.canonicalize().map(strip_unc).unwrap_or(root);
        self.save_all();
        self.tabs.clear();
        self.active = 0;
        self.build_sys = BuildSystem::detect(&root);
        let mut node = Node::new(root.clone(), true);
        node.ensure_loaded();
        self.tree = Some(node);
        self.expanded.clear();
        self.expanded.insert(root.clone());
        // Как IntelliJ при первом открытии: раскрываем путь до исходников.
        let src = source_root(&root);
        for a in src.ancestors().take_while(|a| a.starts_with(&root)) {
            self.expanded.insert(a.to_path_buf());
        }
        self.tree_selected = None;
        self.java_kinds.clear();
        // Настройки Project Structure этого проекта: SDK, уровень языка, папки.
        self.proj = ferrite_core::settings::ProjectSettings::load(&root);
        ferrite_core::settings::apply(&root, &self.proj);
        self.ps = None;
        self.cfg.push_recent(root.clone());
        let pname = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.toast(format!("Проект «{pname}» открыт"), crate::fx::ToastKind::Info);
        self.cfg.save();
        self.status = format!("Открыт проект {} ({})", root.display(), self.build_sys.name());
        self.root = Some(root.clone());
        self.last_main = None;
        self.main_classes = None;
        self.find.hits.clear();
        self.javac_missing = false;
        // Для Maven один раз вычисляем classpath зависимостей, чтобы проверка видела библиотеки.
        if self.build_sys == BuildSystem::Maven {
            let ctx = self.ctx.clone();
            std::thread::spawn(move || {
                let _ = check::cache_maven_classpath(&root);
                ctx.request_repaint();
            });
        }
        // Сведения о Gradle/Maven (задачи, мод Minecraft, версия Java).
        self.refresh_build_info();
        // Проект IntelliJ IDEA без настроек Ferrite — переносим SDK, уровень языка, папки и библиотеки.
        if let Some(r) = self.root.clone() {
            if ferrite_core::idea::has_idea(&r) && !r.join(".ferrite").join("project.txt").exists() {
                self.import_intellij(true);
            }
        }
    }

    fn toast(&mut self, text: String, kind: crate::fx::ToastKind) {
        let born = self.ctx.input(|i| i.time);
        self.toasts.push(crate::fx::Toast { text, kind, born });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
        self.ctx.request_repaint();
    }

    fn pick_project(&mut self) {
        self.spawn_picker_mode(PickMode::Folder);
    }

    fn pick_file(&mut self) {
        self.spawn_picker_mode(PickMode::File);
    }

    /// Системный диалог открывается в отдельном коротком процессе (`ferrite --pick-folder`):
    /// Explorer подгружает в процесс расширения оболочки (облака, архиваторы) на десятки МБ,
    /// и они остались бы в памяти IDE навсегда. Окно IDE при этом не блокируется.
    fn spawn_picker_mode(&mut self, mode: PickMode) {
        if self.picker_rx.is_some() {
            return;
        }
        let folder = !matches!(mode, PickMode::File | PickMode::Jar);
        let Ok(exe) = std::env::current_exe() else { return };
        let (tx, rx) = channel();
        let ctx = self.ctx.clone();
        let dir = self.root.clone();
        std::thread::spawn(move || {
            let mut cmd = std::process::Command::new(exe);
            cmd.arg(if folder { "--pick-folder" } else { "--pick-file" });
            if let Some(d) = dir {
                cmd.arg(d);
            }
            if let Ok(out) = cmd.stderr(std::process::Stdio::null()).output() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    let p = PathBuf::from(s);
                    let _ = tx.send(match mode {
                        PickMode::Folder => Picked::Folder(p),
                        PickMode::File => Picked::File(p),
                        PickMode::Jdk => Picked::Jdk(p),
                        PickMode::Output => Picked::Output(p),
                        PickMode::Jar => Picked::Jar(p),
                        PickMode::NpLocation => Picked::NpLocation(p),
                    });
                }
            }
            drop(tx);
            ctx.request_repaint();
        });
        self.picker_rx = Some(rx);
    }

    fn open_file(&mut self, path: &Path) -> bool {
        // Тот же канонический вид, что у корня проекта: иначе навигация и дерево не узнают файл.
        let canon = path.canonicalize().map(strip_unc).unwrap_or_else(|_| path.to_path_buf());
        let path = canon.as_path();
        if let Some(i) = self.tabs.iter().position(|t| same_path(&t.path, path)) {
            self.active = i;
            return true;
        }
        match Tab::open(path.to_path_buf()) {
            Ok(t) => {
                if t.large {
                    self.status = format!("{}: большой файл — подсветка и анализ отключены", t.title);
                }
                self.tabs.push(t);
                self.active = self.tabs.len() - 1;
                true
            }
            Err(e) => {
                self.status = format!("Не удалось открыть {}: {e}", path.display());
                false
            }
        }
    }

    fn open_at_line(&mut self, path: &Path, line0: usize) {
        if self.open_file(path) {
            self.tabs[self.active].jump_to_line(line0);
        }
    }

    fn save_active(&mut self) {
        if let Some(t) = self.tabs.get_mut(self.active) {
            match t.save() {
                Ok(()) => self.status = format!("Сохранено: {}", t.title),
                Err(e) => self.status = format!("Ошибка сохранения {}: {e}", t.title),
            }
        }
    }

    fn save_all(&mut self) {
        let mut n = 0;
        for t in self.tabs.iter_mut().filter(|t| t.dirty) {
            match t.save() {
                Ok(()) => n += 1,
                Err(e) => self.status = format!("Ошибка сохранения {}: {e}", t.title),
            }
        }
        if n > 0 {
            self.status = format!("Сохранено файлов: {n}");
        }
    }

    fn close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        if self.tabs[i].dirty {
            let _ = self.tabs[i].save(); // автосохранение, как в IntelliJ
        }
        self.tabs.remove(i);
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len().saturating_sub(1);
        } else if i < self.active {
            self.active -= 1;
        }
    }

    // ---------- навигация ----------

    fn goto_definition(&mut self) {
        let Some(tab) = self.tabs.get(self.active) else { return };
        let Some(word) = tab.word_at_cursor() else { return };
        // 1. Текущий файл.
        if let Some(s) = tab.outline.symbols.iter().find(|s| s.name == word) {
            let ch = byte_to_char(&tab.text, s.offset);
            self.tabs[self.active].jump_to_char(ch);
            return;
        }
        // 2. Весь проект (сначала файл с именем типа, затем перебор).
        let Some(root) = self.root.clone() else { return };
        let mut found: Option<(PathBuf, usize)> = None;
        let mut scanned = 0;
        let by_name = format!("{word}.java");
        let try_file = |p: &Path, found: &mut Option<(PathBuf, usize)>| {
            if let Ok(src) = std::fs::read_to_string(p) {
                if let Some(s) = outline(&src).symbols.iter().find(|s| s.name == word) {
                    *found = Some((p.to_path_buf(), ferrite_core::line_of_byte(&src, s.offset)));
                }
            }
        };
        walk_files(&root, &["java"], &mut |p| {
            if p.file_name().is_some_and(|n| n.to_string_lossy() == by_name) {
                try_file(p, &mut found);
            }
            found.is_none()
        });
        if found.is_none() {
            walk_files(&root, &["java"], &mut |p| {
                scanned += 1;
                try_file(p, &mut found);
                found.is_none() && scanned < 5000
            });
        }
        match found {
            Some((p, line)) => self.open_at_line(&p, line),
            None => self.status = format!("Определение `{word}` не найдено"),
        }
    }

    fn start_find(&mut self, ctx: &egui::Context) {
        let Some(root) = self.root.clone() else { return };
        if self.find.query.is_empty() {
            return;
        }
        if let Some(c) = self.find.cancel.take() {
            c.store(true, Ordering::Relaxed);
        }
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let (q, case, c2, ctx2) = (self.find.query.clone(), self.find.case, cancel.clone(), ctx.clone());
        std::thread::spawn(move || {
            search::search(&root, &q, case, c2, tx);
            ctx2.request_repaint();
        });
        self.find.hits.clear();
        self.find.rx = Some(rx);
        self.find.cancel = Some(cancel);
        self.find.status = "Поиск…".into();
        self.bottom = BottomTab::Find;
        self.show_bottom = true;
    }

    // ---------- сборка и запуск ----------

    fn main_class(&mut self) -> Option<String> {
        // Как в IntelliJ: выбранная конфигурация запуска важнее текущего файла.
        if let Some(m) = &self.last_main {
            return Some(m.clone());
        }
        if let Some(t) = self.tabs.get(self.active) {
            if t.outline.has_main {
                if let Some(fqn) = t.outline.main_type_fqn() {
                    self.last_main = Some(fqn.clone());
                    return Some(fqn);
                }
            }
        }
        if let Some(m) = &self.last_main {
            return Some(m.clone());
        }
        // Ищем любой класс с main в проекте.
        let root = self.root.clone()?;
        let mut res = None;
        walk_files(&source_root(&root), &["java"], &mut |p| {
            if let Ok(src) = std::fs::read_to_string(p) {
                if src.contains("void main") {
                    let o = outline(&src);
                    if o.has_main {
                        res = o.main_type_fqn();
                    }
                }
            }
            res.is_none()
        });
        self.last_main = res.clone();
        res
    }

    fn launch(&mut self, ctx: &egui::Context, run: bool) {
        let Some(root) = self.root.clone() else {
            self.status = "Сначала откройте проект".into();
            return;
        };
        if self.job.as_ref().is_some_and(|j| j.is_running()) {
            self.status = "Процесс уже запущен (Ctrl+F2 — остановить)".into();
            return;
        }
        // Gradle-проект мода Minecraft: ▶ запускает игру (runClient), как конфигурация в IntelliJ.
        if run && self.build_sys == BuildSystem::Gradle && self.last_main.is_none() {
            if let Some(t) = self.mod_run_task() {
                self.run_build_task(ctx, &t);
                return;
            }
        }
        self.save_all();
        let steps = if run {
            match self.main_class() {
                Some(m) => runner::run_steps(&root, &m),
                None => {
                    self.status = "Не найден класс с методом main".into();
                    return;
                }
            }
        } else {
            runner::build_steps(&root)
        };
        let steps = match steps {
            Ok(s) => s,
            Err(e) => {
                self.status = format!("Ошибка: {e}");
                return;
            }
        };
        self.console.clear();
        let (tx, rx) = channel();
        let c = ctx.clone();
        self.job = Some(runner::spawn(steps, tx, Arc::new(move || c.request_repaint())));
        self.run_rx = Some(rx);
        self.bottom = BottomTab::Run;
        self.show_bottom = true;
        self.status = if run { "Запуск…".into() } else { "Сборка…".into() };
    }

    fn stop(&mut self) {
        if let Some(j) = &self.job {
            j.stop();
            self.status = "Остановлено".into();
        }
    }

    fn push_console(&mut self, text: String, kind: LineKind) {
        self.console_open = false;
        let loc = (kind != LineKind::Info).then(|| parse_location(&text)).flatten();
        self.console.push_back(ConsoleLine { text, kind, loc, input: None });
        while self.console.len() > CONSOLE_MAX {
            self.console.pop_front();
        }
    }

    /// Кусок вывода процесса: дописывает незавершённую строку и разбивает по `\n`.
    /// Отправить строку в stdin запущенной программы и показать её в консоли (как в IntelliJ — на строке приглашения).
    fn send_console_input(&mut self, line: String) {
        let Some(j) = &self.job else { return };
        if !j.send_input(&line) {
            return;
        }
        if self.console_open {
            if let Some(l) = self.console.back_mut() {
                l.input = Some(line);
                self.console_open = false;
                return;
            }
        }
        self.push_console(String::new(), LineKind::Out);
        if let Some(l) = self.console.back_mut() {
            l.input = Some(line);
        }
        self.console_open = false;
    }

    fn push_output(&mut self, chunk: &str, kind: LineKind) {
        let ends_open = !chunk.ends_with('\n');
        let body = chunk.strip_suffix('\n').unwrap_or(chunk);
        for (i, part) in body.split('\n').enumerate() {
            let append = i == 0 && self.console_open && self.console.back().is_some_and(|l| l.kind == kind);
            if append {
                let l = self.console.back_mut().unwrap();
                l.text.push_str(part);
                l.loc = parse_location(&l.text);
            } else {
                self.push_console(part.to_string(), kind);
            }
        }
        self.console_open = ends_open;
    }

    fn pump_events(&mut self) {
        if let Some(rx) = &self.run_rx {
            let evs: Vec<RunEvent> = rx.try_iter().take(5000).collect();
            for e in evs {
                match e {
                    RunEvent::Info(s) => self.push_console(s, LineKind::Info),
                    RunEvent::Stdout(s) => self.push_output(&s, LineKind::Out),
                    RunEvent::Stderr(s) => self.push_output(&s, LineKind::Err),
                    RunEvent::StepDone(code) => {
                        if code != Some(0) {
                            let c = code.map(|c| c.to_string()).unwrap_or_else(|| "?".into());
                            self.push_console(format!("Процесс завершился с кодом {c}"), LineKind::Info);
                        }
                    }
                    RunEvent::Finished(ok) => {
                        self.push_console(
                            if ok { "Процесс завершён успешно".into() } else { "Процесс завершён с ошибкой".into() },
                            LineKind::Info,
                        );
                        self.status = if ok { "Готово".into() } else { "Завершено с ошибкой".into() };
                        let what = self.last_main.as_deref().map(|m| m.rsplit('.').next().unwrap_or(m).to_string()).unwrap_or_else(|| "Сборка".into());
                        if ok {
                            self.toast(format!("{what}: выполнено успешно"), crate::fx::ToastKind::Success);
                        } else {
                            self.toast(format!("{what}: завершено с ошибкой"), crate::fx::ToastKind::Error);
                        }
                    }
                }
            }
        }
        // Результаты выбора файла/папки из процесса-диалога.
        if let Some(rx) = &self.picker_rx {
            match rx.try_recv() {
                Ok(p) => {
                    self.picker_rx = None;
                    match p {
                        Picked::Folder(p) => self.open_project(p),
                        Picked::Jdk(p) => self.add_jdk(p),
                        Picked::Output(p) => {
                            if let Some(ps) = self.ps.as_mut() {
                                ps.draft.output = Some(p);
                            }
                        }
                        Picked::Jar(p) => self.add_library(p),
                        Picked::NpLocation(p) => {
                            if let Some(d) = self.new_project.as_mut() {
                                d.location = p;
                            }
                        }
                        Picked::File(p) => {
                            if self.root.is_none() {
                                if let Some(parent) = find_project_root(&p).or_else(|| p.parent().map(Path::to_path_buf)) {
                                    self.open_project(parent.to_path_buf());
                                }
                            }
                            self.open_file(&p);
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.picker_rx = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        // Результаты фоновой проверки javac.
        while let Ok(r) = self.check_rx.try_recv() {
            self.check_running = false;
            match r.result {
                Ok(diags) => {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.path == r.path) {
                        if t.version == r.version {
                            t.javac_diags = diags;
                            t.javac_version = Some(r.version);
                        }
                    }
                }
                Err(e) => {
                    self.javac_missing = true;
                    self.status = format!("Проверка javac недоступна ({e}) — только синтаксис");
                    self.toast("JDK не найден: ошибки ищутся только по синтаксису".into(), crate::fx::ToastKind::Error);
                }
            }
        }
        if let Some(rx) = &self.find.rx {
            for m in rx.try_iter() {
                match m {
                    SearchMsg::Hit(h) => self.find.hits.push(h),
                    SearchMsg::Done { files, truncated } => {
                        self.find.status = format!(
                            "{} совпадений в {files} файлах{}",
                            self.find.hits.len(),
                            if truncated { " (показаны первые)" } else { "" }
                        );
                    }
                }
            }
        }
    }

    /// Запускает проверку javac для активной вкладки, когда пользователь сделал паузу в наборе.
    /// Одновременно идёт не больше одной проверки — короткоживущая JVM не копится в памяти.
    fn schedule_check(&mut self, ctx: &egui::Context) {
        if self.check_running || self.javac_missing {
            return;
        }
        let Some(root) = self.root.clone() else { return };
        let now = ctx.input(|i| i.time);
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        let Some(due) = tab.check_due else { return };
        if !tab.is_java || tab.large {
            tab.check_due = None;
            return;
        }
        let wait = due + CHECK_DELAY - now;
        if wait > 0.0 {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
            return;
        }
        tab.check_due = None;
        self.check_running = true;
        let (path, text, version) = (tab.path.clone(), tab.text.clone(), tab.version);
        let tx = self.check_tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = check::check_with_javac(&root, &path, &text);
            let _ = tx.send(CheckResult { path, version, result });
            ctx.request_repaint();
        });
    }

    /// Все проблемы активного файла для панели Problems.
    fn active_problems(&self) -> Vec<(usize, usize, Diagnostic)> {
        let Some(t) = self.tabs.get(self.active) else { return Vec::new() };
        t.diagnostics()
            .into_iter()
            .map(|d| {
                let line = ferrite_core::line_of_byte(&t.text, d.start);
                let ls = ferrite_core::line_start_byte(&t.text, line);
                let col = t.text[ls..d.start].chars().count();
                (line + 1, col + 1, d)
            })
            .collect()
    }

    // ---------- горячие клавиши ----------

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let sc = |m: Modifiers, k: Key| KeyboardShortcut::new(m, k);
        let cs = Modifiers::COMMAND | Modifiers::SHIFT;
        let hit = |s: KeyboardShortcut| ctx.input_mut(|i| i.consume_shortcut(&s));

        // Порядок важен: сначала сочетания с большим числом модификаторов
        // (egui сравнивает «логически» и не смотрит на лишний Alt/Shift).
        if hit(sc(Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT, Key::S)) {
            self.open_project_structure();
        }
        if hit(sc(cs, Key::S)) {
            self.save_all();
        }
        if hit(sc(cs, Key::F)) {
            self.bottom = BottomTab::Find;
            self.show_bottom = true;
            self.find.focus = true;
            if let Some(w) = self.tabs.get(self.active).and_then(|t| t.word_at_cursor()) {
                if self.find.query.is_empty() {
                    self.find.query = w;
                }
            }
        }
        if hit(sc(Modifiers::COMMAND, Key::S)) {
            self.save_active();
        }
        if hit(sc(Modifiers::COMMAND, Key::F4)) {
            self.close_tab(self.active);
        }
        if hit(sc(Modifiers::COMMAND, Key::O)) {
            self.pick_project();
        }
        if hit(sc(Modifiers::SHIFT, Key::F10)) {
            self.launch(ctx, true);
        }
        if hit(sc(Modifiers::COMMAND, Key::F9)) {
            self.launch(ctx, false);
        }
        if hit(sc(Modifiers::COMMAND, Key::F2)) {
            self.stop();
        }
        if hit(sc(Modifiers::COMMAND, Key::B)) || hit(sc(Modifiers::NONE, Key::F12)) {
            self.goto_definition();
        }
        // F2 / Shift+F2 — следующая / предыдущая ошибка (как в IntelliJ).
        let prev_err = hit(sc(Modifiers::SHIFT, Key::F2));
        let next_err = !prev_err && hit(sc(Modifiers::NONE, Key::F2));
        if prev_err || next_err {
            if let Some(t) = self.tabs.get_mut(self.active) {
                self.status = t.goto_problem(next_err).unwrap_or_else(|| "Ошибок нет".into());
            }
        }
        if hit(sc(Modifiers::ALT, Key::Num6)) {
            self.bottom = BottomTab::Problems;
            self.show_bottom = true;
        }
        if hit(sc(Modifiers::COMMAND, Key::Tab)) && !self.tabs.is_empty() {
            self.active = (self.active + 1) % self.tabs.len();
        }
        if hit(sc(Modifiers::ALT, Key::Num1)) {
            self.toggle_left(LeftTool::Project);
        }
        if hit(sc(Modifiers::ALT, Key::Num7)) {
            self.toggle_left(LeftTool::Structure);
        }
        if hit(sc(cs, Key::N)) {
            self.open_search();
        }
        // Shift Shift — Search Everywhere (двойное нажатие одного Shift без других клавиш).
        let now = ctx.input(|i| i.time);
        let (shift_now, other_key) = ctx.input(|i| {
            (
                i.modifiers.shift && !i.modifiers.ctrl && !i.modifiers.alt,
                i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, .. } | egui::Event::Text(_))),
            )
        });
        if other_key {
            self.last_shift = -10.0;
        }
        // Ctrl Ctrl — Run Anything, как в IntelliJ.
        let ctrl_now = ctx.input(|i| i.modifiers.ctrl && !i.modifiers.shift && !i.modifiers.alt);
        if other_key {
            self.last_ctrl = -10.0;
        }
        if self.ctrl_was_down && !ctrl_now && !other_key && !ctx.input(|i| i.pointer.any_down()) {
            if now - self.last_ctrl < 0.4 {
                self.open_run_anything();
                self.last_ctrl = -10.0;
            } else {
                self.last_ctrl = now;
            }
        }
        self.ctrl_was_down = ctrl_now;
        let shift_tap = self.shift_was_down && !shift_now && !other_key;
        self.shift_was_down = shift_now;
        if shift_tap {
            if now - self.last_shift < 0.4 {
                self.open_search();
                self.last_shift = -10.0;
            } else {
                self.last_shift = now;
            }
        }
        if hit(sc(Modifiers::ALT, Key::Num4)) {
            self.show_bottom = !self.show_bottom;
        }
        let zoom_in = hit(sc(Modifiers::COMMAND, Key::Equals)) || hit(sc(Modifiers::COMMAND, Key::Plus));
        let zoom_out = hit(sc(Modifiers::COMMAND, Key::Minus));
        if zoom_in || zoom_out {
            self.cfg.font_size = (self.cfg.font_size + if zoom_in { 1.0 } else { -1.0 }).clamp(8.0, 40.0);
            theme::apply(ctx, self.cfg.dark, self.cfg.font_size);
            self.cfg.save();
        }
    }

    fn apply_dialog(&mut self, d: Dialog) -> std::io::Result<()> {
        match d {
            Dialog::NewClass { dir, name } => {
                let name = name.trim().trim_end_matches(".java").to_string();
                if name.is_empty() {
                    return Ok(());
                }
                let root = self.root.clone().unwrap_or_else(|| dir.clone());
                let pkg = package_for(&root, &dir);
                let mut src = String::new();
                if !pkg.is_empty() {
                    src.push_str(&format!("package {pkg};\n\n"));
                }
                src.push_str(&format!("public class {name} {{\n\n    public static void main(String[] args) {{\n        System.out.println(\"Hello from {name}!\");\n    }}\n}}\n"));
                let path = dir.join(format!("{name}.java"));
                create_new(&path, &src)?;
                self.refresh_dir(&dir);
                self.expanded.insert(dir.clone());
                self.open_file(&path);
            }
            Dialog::NewFile { dir, name } => {
                if name.trim().is_empty() {
                    return Ok(());
                }
                let path = dir.join(name.trim());
                create_new(&path, "")?;
                self.refresh_dir(&dir);
                self.expanded.insert(dir.clone());
                self.open_file(&path);
            }
            Dialog::NewFolder { dir, name } => {
                if name.trim().is_empty() {
                    return Ok(());
                }
                std::fs::create_dir_all(dir.join(name.trim()))?;
                self.refresh_dir(&dir);
                self.expanded.insert(dir.clone());
            }
            Dialog::Delete { path } => {
                if path.is_dir() {
                    std::fs::remove_dir_all(&path)?;
                } else {
                    std::fs::remove_file(&path)?;
                }
                // Закрыть вкладки удалённых файлов (без сохранения).
                self.tabs.retain(|t| !t.path.starts_with(&path));
                self.active = self.active.min(self.tabs.len().saturating_sub(1));
                if let Some(parent) = path.parent() {
                    self.refresh_dir(parent);
                }
                self.status = format!("Удалено: {}", path.display());
            }
        }
        Ok(())
    }

    fn refresh_dir(&mut self, dir: &Path) {
        if let Some(t) = self.tree.as_mut() {
            tree::invalidate(t, dir);
        }
        self.build_sys = self.root.as_deref().map(BuildSystem::detect).unwrap_or(BuildSystem::Plain);
    }
}

fn create_new(path: &Path, content: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    f.write_all(content.as_bytes())
}

/// Имя пакета для каталога относительно корня исходников.
fn package_for(root: &Path, dir: &Path) -> String {
    let src = source_root(root);
    let base = if dir.starts_with(&src) { src } else { root.to_path_buf() };
    dir.strip_prefix(&base)
        .map(|rel| rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("."))
        .unwrap_or_default()
}

fn same_path(a: &Path, b: &Path) -> bool {
    a == b || (a.canonicalize().ok().map(strip_unc) == b.canonicalize().ok().map(strip_unc))
}

/// `canonicalize` на Windows возвращает `\?\C:\...` — убираем префикс для читаемости и совместимости с javac.
fn strip_unc(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => p,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package() {
        let tmp = std::env::temp_dir().join("ferrite_pkg_test");
        let _ = std::fs::create_dir_all(tmp.join("src/main/java/com/acme"));
        assert_eq!(package_for(&tmp, &tmp.join("src/main/java/com/acme")), "com.acme");
        assert_eq!(package_for(&tmp, &tmp.join("src/main/java")), "");
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
