//! Окно Project Structure, меню шестерёнки и Run Anything — по образцу IntelliJ IDEA.
//!
//! Настройки здесь не «для вида»: SDK, уровень языка, папка вывода и разметка папок модуля
//! сохраняются в `.ferrite/project.txt` и сразу применяются к сборке, запуску и проверке ошибок.

use super::ui::{icon_button, primary_button, row, secondary_button};
use super::*;
use eframe::egui::{Align, Align2, Color32, Frame, Id, Layout, Margin, PopupCloseBehavior, Rect, Response, RichText, Sense, Stroke, Ui, Vec2};
use ferrite_core::completion;
use ferrite_core::jdk::{self, level_label, Jdk, LANGUAGE_LEVELS};
use ferrite_core::settings::{Mark, ProjectSettings};

use crate::fx;
use crate::icons;
use crate::theme::Theme;

/// Страницы окна (порядок как в IntelliJ).
const PAGES: &[(u8, &str)] = &[(0, "Project"), (1, "Modules"), (2, "Libraries"), (3, "Facets"), (4, "Artifacts"), (5, "SDKs"), (6, "Global Libraries"), (7, "Problems")];

pub(super) struct PsState {
    pub page: u8,
    pub draft: ProjectSettings,
    /// Настройки на момент открытия/последнего Apply — для кнопки Apply.
    baseline: ProjectSettings,
    module_tab: u8,
    sel_dir: Option<PathBuf>,
    expanded: HashSet<PathBuf>,
    sdk_sel: Option<PathBuf>,
    lib_sel: Option<PathBuf>,
    lib_confirm_delete: bool,
    /// История переходов по страницам (стрелки ← →).
    history: Vec<u8>,
    hist_pos: usize,
}

pub(super) struct RunAnything {
    query: String,
    selected: usize,
    focus: bool,
    born: f64,
    mains: Vec<String>,
}

enum RunChoice {
    Main(String),
    Command(String),
}

impl FerriteApp {
    pub(super) fn open_project_structure(&mut self) {
        let Some(root) = self.root.clone() else {
            self.status = "Сначала откройте проект".into();
            return;
        };
        self.ensure_jdks();
        let mut expanded = HashSet::new();
        let mut draft = self.proj.clone();
        draft.name = self.proj.display_name(&root);
        expanded.insert(root);
        self.ps = Some(PsState {
            page: 0,
            baseline: draft.clone(),
            draft,
            module_tab: 0,
            sel_dir: None,
            expanded,
            sdk_sel: self.proj.sdk.clone(),
            lib_sel: None,
            lib_confirm_delete: false,
            history: vec![0],
            hist_pos: 0,
        });
    }

    pub(super) fn open_run_anything(&mut self) {
        if self.root.is_none() {
            return;
        }
        let mains = self.scan_main_classes();
        self.run_any = Some(RunAnything { query: String::new(), selected: 0, focus: true, born: self.ctx.input(|i| i.time), mains });
    }

    fn ensure_jdks(&mut self) {
        if self.detected_jdks.is_none() {
            self.detected_jdks = Some(jdk::detect());
        }
    }

    /// JDK, «настроенные» в IDE (как список SDK IntelliJ): добавленные вручную + JDK проекта.
    fn configured_jdks(&self, extra: Option<&Path>) -> Vec<Jdk> {
        let mut v: Vec<Jdk> = Vec::new();
        for p in self.cfg.jdks.iter().map(PathBuf::as_path).chain(extra) {
            if v.iter().any(|j| j.home == p) {
                continue;
            }
            if let Some(j) = jdk::read_jdk(p) {
                v.push(j);
            }
        }
        v
    }

    /// Добавить JDK в список SDK (из «Add JDK from disk…» или из найденных).
    pub(super) fn add_jdk(&mut self, home: PathBuf) {
        // Пользователь может выбрать папку bin — поднимемся к домашней папке JDK.
        let home = if jdk::read_jdk(&home).is_none() && home.ends_with("bin") { home.parent().map(Path::to_path_buf).unwrap_or(home) } else { home };
        match jdk::read_jdk(&home) {
            Some(j) => {
                if !self.cfg.jdks.contains(&j.home) {
                    self.cfg.jdks.push(j.home.clone());
                    self.cfg.save();
                }
                if let Some(ps) = self.ps.as_mut() {
                    ps.sdk_sel = Some(j.home.clone());
                    if ps.page == 0 {
                        ps.draft.sdk = Some(j.home.clone());
                    }
                }
                self.toast(format!("Добавлен SDK {} ({})", j.short_name(), j.description()), crate::fx::ToastKind::Success);
            }
            None => self.toast(format!("В папке нет JDK (bin/javac): {}", home.display()), crate::fx::ToastKind::Error),
        }
    }

    /// Libraries → «+»: JAR копируется в папку `lib/` проекта (её подхватывают сборка и проверка).
    pub(super) fn add_library(&mut self, jar: PathBuf) {
        let Some(root) = self.root.clone() else { return };
        let lib = root.join("lib");
        let Some(name) = jar.file_name() else { return };
        let dst = lib.join(name);
        match std::fs::create_dir_all(&lib).and_then(|_| if dst == jar { Ok(0) } else { std::fs::copy(&jar, &dst) }) {
            Ok(_) => {
                if let Some(ps) = self.ps.as_mut() {
                    ps.lib_sel = Some(dst);
                }
                self.toast(format!("Библиотека {} добавлена в lib/", name.to_string_lossy()), crate::fx::ToastKind::Success);
            }
            Err(e) => self.toast(format!("Не удалось скопировать JAR: {e}"), crate::fx::ToastKind::Error),
        }
    }

    fn apply_project_settings(&mut self, draft: &ProjectSettings) {
        let Some(root) = self.root.clone() else { return };
        if let Err(e) = draft.save(&root) {
            self.toast(format!("Не удалось сохранить настройки: {e}"), crate::fx::ToastKind::Error);
            return;
        }
        self.proj = draft.clone();
        ferrite_core::settings::apply(&root, &self.proj);
        // Проверка ошибок должна перезапуститься с новым SDK/уровнем языка.
        self.javac_missing = false;
        for t in &mut self.tabs {
            t.check_due = Some(0.0);
        }
        self.java_kinds.clear();
        self.status = "Настройки проекта применены".into();
    }

    // ---------------------------------------------------------------- меню шестерёнки

    /// Меню по кнопке ⚙ в тулбаре (как в IntelliJ).
    pub(super) fn gear_menu(&mut self, ui: &mut Ui, ctx: &egui::Context, resp: &Response) {
        let id = Id::new("gear-menu");
        if resp.clicked() {
            ui.memory_mut(|m| m.toggle_popup(id));
        }
        let has_project = self.root.is_some();
        egui::popup::popup_above_or_below_widget(ui, id, resp, egui::AboveOrBelow::Below, PopupCloseBehavior::CloseOnClick, |ui| {
            ui.set_min_width(300.0);
            if has_project && row(ui, Some("general_runAnything"), "Run Anything…", "Ctrl Ctrl") {
                self.open_run_anything();
            }
            if has_project {
                ui.separator();
                if row(ui, Some("general_projectStructure"), "Project Structure…", "Ctrl+Alt+Shift+S") {
                    self.open_project_structure();
                }
            }
            if row(ui, Some("general_settings"), "Settings…", "Ctrl+Alt+S") {
                self.settings_open = true;
            }
            if self.root.as_deref().is_some_and(ferrite_core::idea::has_idea) && row(ui, Some("general_download"), "Import IntelliJ IDEA Settings", "") {
                self.import_intellij(false);
            }
            ui.separator();
            if row(ui, None, "Theme…", "") {
                self.settings_page = 0;
                self.settings_open = true;
            }
            if row(ui, None, "Editor Font…", "") {
                self.settings_page = 1;
                self.settings_open = true;
            }
            ui.menu_button("      View Mode", |ui| {
                ui.set_min_width(220.0);
                let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                if row(ui, if full { Some("general_greenCheckmark") } else { None }, "Full Screen", "") {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
                    ui.close_menu();
                }
                let df = self.left.is_none() && !self.show_bottom;
                if row(ui, if df { Some("general_greenCheckmark") } else { None }, "Distraction Free Mode", "") {
                    if df {
                        self.left = Some(self.last_left);
                    } else {
                        self.left = None;
                        self.show_bottom = false;
                    }
                    ui.close_menu();
                }
            });
        });
    }

    // ---------------------------------------------------------------- Run Anything

    pub(super) fn run_anything_popup(&mut self, ctx: &egui::Context, th: &Theme) {
        let Some(ra) = self.run_any.as_mut() else { return };
        let mut close = ctx.input(|i| i.key_pressed(Key::Escape));
        let q = ra.query.trim().to_string();
        // Варианты: конфигурации запуска (классы с main) и недавние команды.
        let mut items: Vec<(RunChoice, String, String, &'static str)> = Vec::new();
        if q == "?" {
            for (cmd, what) in [
                ("java -version", "версия JDK проекта"),
                ("javac -version", "версия компилятора"),
                ("mvn clean package", "сборка Maven"),
                ("gradle build", "сборка Gradle"),
                ("git status", "состояние Git"),
            ] {
                items.push((RunChoice::Command(cmd.into()), cmd.into(), what.into(), "general_runAnything"));
            }
        } else {
            for m in &ra.mains {
                let short = m.rsplit('.').next().unwrap_or(m).to_string();
                if q.is_empty() || completion::matches(&short, &q).is_some() || m.to_lowercase().contains(&q.to_lowercase()) {
                    items.push((RunChoice::Main(m.clone()), short, m.clone(), "nodes_class"));
                }
            }
            for h in &self.cfg.run_history {
                if q.is_empty() || h.to_lowercase().contains(&q.to_lowercase()) {
                    items.push((RunChoice::Command(h.clone()), h.clone(), "недавняя команда".into(), "general_history"));
                }
            }
            items.truncate(30);
        }
        if !items.is_empty() {
            ctx.input_mut(|i| {
                if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                    ra.selected = (ra.selected + 1) % items.len();
                }
                if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                    ra.selected = (ra.selected + items.len() - 1) % items.len();
                }
            });
            ra.selected = ra.selected.min(items.len() - 1);
        }
        let enter = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        let mut chosen: Option<RunChoice> = None;
        if enter {
            // Как в IntelliJ: введённая команда выполняется как есть, если она не совпала с вариантом.
            let exact = items.get(ra.selected).filter(|it| q.is_empty() || it.1.eq_ignore_ascii_case(&q) || matches!(it.0, RunChoice::Main(_)));
            chosen = match exact {
                Some((RunChoice::Main(m), ..)) if !q.contains(' ') => Some(RunChoice::Main(m.clone())),
                Some((RunChoice::Command(c), ..)) if q.is_empty() || c.eq_ignore_ascii_case(&q) => Some(RunChoice::Command(c.clone())),
                _ if !q.is_empty() && q != "?" => Some(RunChoice::Command(q.clone())),
                _ => None,
            };
        }
        let screen = ctx.screen_rect();
        let width = 670.0_f32.min(screen.width() - 40.0);
        let appear = fx::ease_out(((ctx.input(|i| i.time) - ra.born) / 0.15) as f32);
        if appear < 1.0 {
            ctx.request_repaint();
        }
        let pos = egui::pos2(screen.center().x - width / 2.0, screen.top() + 90.0);
        let root_name = self.proj.display_name(self.root.as_deref().unwrap_or(Path::new("")));
        let area = egui::Area::new(Id::new("run-anything")).order(egui::Order::Foreground).fixed_pos(pos).show(ctx, |ui| {
            ui.multiply_opacity(appear);
            let bg_idx = ui.painter().add(egui::Shape::Noop);
            let fr = Frame::none().show(ui, |ui| {
                ui.set_width(width);
                // Заголовок: «Run Anything» и область поиска справа.
                ui.horizontal(|ui| {
                    ui.set_height(38.0);
                    ui.add_space(14.0);
                    ui.label(RichText::new("Run Anything").font(theme::semibold(13.0)).color(th.fg));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(14.0);
                        ui.label(RichText::new(&root_name).color(th.fg)).on_hover_text("Команды выполняются в папке проекта");
                    });
                });
                ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0_f32, th.popup_border));
                ui.horizontal(|ui| {
                    ui.set_height(36.0);
                    ui.add_space(14.0);
                    ui.add(icons::image("general_runAnything", 16.0));
                    ui.add_space(4.0);
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut ra.query)
                            .frame(false)
                            .hint_text("Run command or configuration")
                            .desired_width(width - 250.0)
                            .font(egui::FontId::proportional(13.0)),
                    );
                    if ra.focus {
                        r.request_focus();
                        ra.focus = false;
                    }
                    if r.changed() {
                        ra.selected = 0;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(14.0);
                        ui.label(RichText::new("Type \"?\" to see all commands").color(th.info_fg).size(12.0));
                    });
                });
                if !items.is_empty() {
                    ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0_f32, th.popup_border));
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical().max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for (i, (choice, name, detail, icon)) in items.iter().enumerate() {
                            let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 26.0), Sense::click());
                            let bg = rect.shrink2(egui::vec2(6.0, 1.0));
                            if i == ra.selected {
                                ui.painter().rect_filled(bg, 4.0_f32, th.sel_bg);
                            } else if resp.hovered() {
                                ui.painter().rect_filled(bg, 4.0_f32, th.list_hover_bg);
                            }
                            icons::paint(ui, icon, Rect::from_min_size(egui::pos2(rect.left() + 14.0, rect.top()), egui::vec2(16.0, rect.height())), 16.0);
                            let r = ui.painter().text(egui::pos2(rect.left() + 38.0, rect.center().y), Align2::LEFT_CENTER, name, egui::FontId::proportional(13.0), th.fg);
                            ui.painter().text(egui::pos2(r.right() + 10.0, rect.center().y), Align2::LEFT_CENTER, detail, egui::FontId::proportional(12.0), th.info_fg);
                            if resp.clicked() {
                                chosen = Some(match choice {
                                    RunChoice::Main(m) => RunChoice::Main(m.clone()),
                                    RunChoice::Command(c) => RunChoice::Command(c.clone()),
                                });
                            }
                        }
                    });
                    ui.add_space(4.0);
                }
            });
            ui.painter().set(bg_idx, egui::Shape::Vec(fx::popup_shapes(fr.response.rect, 10.0, th.popup_bg, th.popup_border, th.dark)));
        });
        if ctx.input(|i| i.pointer.any_pressed()) && !area.response.rect.contains(ctx.input(|i| i.pointer.interact_pos()).unwrap_or_default()) {
            close = true;
        }
        if let Some(c) = chosen {
            self.run_any = None;
            match c {
                RunChoice::Main(m) => {
                    self.last_main = Some(m);
                    self.launch(ctx, true);
                }
                RunChoice::Command(cmd) => self.run_command(ctx, &cmd),
            }
            return;
        }
        if close {
            self.run_any = None;
        }
    }

    /// Выполнить команду в папке проекта; вывод — в окне Run. `java`/`javac`/`jar` берутся из SDK проекта.
    fn run_command(&mut self, ctx: &egui::Context, cmd: &str) {
        let Some(root) = self.root.clone() else { return };
        if self.job.as_ref().is_some_and(|j| j.is_running()) {
            self.status = "Процесс уже запущен (Ctrl+F2 — остановить)".into();
            return;
        }
        self.cfg.run_history.retain(|h| h != cmd);
        self.cfg.run_history.insert(0, cmd.to_string());
        self.cfg.run_history.truncate(15);
        self.cfg.save();
        let (first, rest) = cmd.split_once(' ').unwrap_or((cmd, ""));
        let program_cmd = if matches!(first, "java" | "javac" | "jar" | "jshell" | "javap") {
            let tool = runner::jdk_tool(first);
            let tool = if tool.contains(' ') { format!("\"{tool}\"") } else { tool };
            if rest.is_empty() { tool } else { format!("{tool} {rest}") }
        } else {
            cmd.to_string()
        };
        let step = if cfg!(windows) {
            runner::Step { program: "cmd".into(), args: vec!["/C".into(), program_cmd], cwd: root }
        } else {
            runner::Step { program: "sh".into(), args: vec!["-c".into(), program_cmd], cwd: root }
        };
        self.console.clear();
        let (tx, rx) = channel();
        let c = ctx.clone();
        self.job = Some(runner::spawn(vec![step], tx, Arc::new(move || c.request_repaint())));
        self.run_rx = Some(rx);
        self.bottom = BottomTab::Run;
        self.show_bottom = true;
        self.status = format!("Выполняется: {cmd}");
    }

    // ---------------------------------------------------------------- Project Structure

    pub(super) fn project_structure(&mut self, ctx: &egui::Context, th: &Theme) {
        let Some(mut ps) = self.ps.take() else { return };
        let Some(root) = self.root.clone() else { return };
        let mut close = false;
        let mut apply = false;
        let size = egui::vec2(1015.0, 760.0).min(ctx.screen_rect().size() - egui::vec2(40.0, 40.0));
        let changed = ps.draft != ps.baseline;
        let problems = ps.draft.problems(&root);
        egui::Window::new("Project Structure")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .fixed_size(size)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .frame(Frame::window(&ctx.style()).inner_margin(Margin::same(0.0)).fill(th.popup_bg).rounding(10.0_f32))
            .show(ctx, |ui| {
                ui.set_min_size(size);
                ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                // Заголовок окна.
                ui.horizontal(|ui| {
                    ui.set_height(38.0);
                    ui.add_space(14.0);
                    ui.add(icons::image("general_projectStructure", 16.0));
                    ui.add_space(8.0);
                    ui.label(RichText::new("Project Structure").color(th.fg));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(6.0);
                        if icon_button(ui, "general_close", 30.0, 16.0, false, true, th).on_hover_text("Закрыть  Esc").clicked() {
                            close = true;
                        }
                    });
                });
                ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0_f32, th.popup_border));
                let body_h = size.y - 38.0 - 52.0;
                ui.horizontal_top(|ui| {
                    // Левая колонка: стрелки и разделы.
                    let left = egui::vec2(156.0, body_h);
                    ui.allocate_ui_with_layout(left, Layout::top_down(Align::Min), |ui| {
                        ui.set_min_size(left);
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.add_space(6.0);
                            let back = ps.hist_pos > 0;
                            let fwd = ps.hist_pos + 1 < ps.history.len();
                            if icon_button(ui, "vcs_arrowLeft", 26.0, 16.0, false, back, th).on_hover_text("Назад").clicked() && back {
                                ps.hist_pos -= 1;
                                ps.page = ps.history[ps.hist_pos];
                            }
                            if icon_button(ui, "vcs_arrowRight", 26.0, 16.0, false, fwd, th).on_hover_text("Вперёд").clicked() && fwd {
                                ps.hist_pos += 1;
                                ps.page = ps.history[ps.hist_pos];
                            }
                        });
                        ui.add_space(4.0);
                        let mut go: Option<u8> = None;
                        section_title(ui, "Project Settings", th);
                        for (p, name) in &PAGES[..5] {
                            if nav_item(ui, name, ps.page == *p, None, left.x, th).clicked() {
                                go = Some(*p);
                            }
                        }
                        section_title(ui, "Platform Settings", th);
                        for (p, name) in &PAGES[5..7] {
                            if nav_item(ui, name, ps.page == *p, None, left.x, th).clicked() {
                                go = Some(*p);
                            }
                        }
                        ui.add_space(6.0);
                        let y = ui.cursor().top();
                        ui.painter().hline(ui.max_rect().left() + 12.0..=ui.max_rect().right() - 12.0, y, Stroke::new(1.0_f32, th.popup_border));
                        ui.add_space(7.0);
                        let badge = (!problems.is_empty()).then_some(problems.len());
                        if nav_item(ui, "Problems", ps.page == 7, badge, left.x, th).clicked() {
                            go = Some(7);
                        }
                        if let Some(p) = go {
                            if p != ps.page {
                                ps.history.truncate(ps.hist_pos + 1);
                                ps.history.push(p);
                                ps.hist_pos = ps.history.len() - 1;
                                ps.page = p;
                            }
                        }
                    });
                    ui.painter().vline(ui.cursor().left(), ui.max_rect().y_range(), Stroke::new(1.0_f32, th.popup_border));
                    let right = egui::vec2(size.x - left.x, body_h);
                    ui.allocate_ui_with_layout(right, Layout::top_down(Align::Min), |ui| {
                        ui.set_min_size(right);
                        ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
                        match ps.page {
                            0 => self.ps_project_page(ui, &mut ps, &root, th),
                            1 => self.ps_modules_page(ui, &mut ps, &root, th),
                            2 => self.ps_libraries_page(ui, &mut ps, &root, th),
                            3 => empty_list_page(ui, "Facets", "No facets are configured", th),
                            4 => empty_list_page(ui, "Artifacts", "No artifacts are configured", th),
                            5 => self.ps_sdks_page(ui, &mut ps, th),
                            6 => empty_list_page(ui, "Global Libraries", "Select a library to view or edit its details here", th),
                            _ => problems_page(ui, &problems, th),
                        }
                    });
                });
                // Нижняя панель: справка слева, OK / Cancel / Apply справа.
                ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0_f32, th.popup_border));
                ui.horizontal(|ui| {
                    ui.set_height(52.0);
                    ui.add_space(12.0);
                    icon_button(ui, "general_questionMark", 28.0, 16.0, false, true, th).on_hover_text(
                        "Project — имя, SDK, уровень языка и папка .class для всего проекта.\nModules — какие папки исходники, тесты, ресурсы, исключены.\nLibraries — JAR из папки lib/.\nSDKs — установленные JDK.",
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add_space(8.0);
                        let ap = ui.add_enabled_ui(changed, |ui| secondary_button(ui, "Apply", th)).inner;
                        if ap.clicked() && changed {
                            apply = true;
                        }
                        if secondary_button(ui, "Cancel", th).clicked() {
                            close = true;
                        }
                        if primary_button(ui, "OK", th).clicked() {
                            apply = changed;
                            close = true;
                        }
                    });
                });
            });
        if ctx.input(|i| i.key_pressed(Key::Escape)) && !ctx.memory(|m| m.any_popup_open()) {
            close = true;
        }
        if apply {
            let mut draft = ps.draft.clone();
            // Имя, совпадающее с именем папки, не храним (как и пустое).
            if draft.name.trim().is_empty() || root.file_name().is_some_and(|n| n.to_string_lossy() == draft.name.trim()) {
                draft.name.clear();
            }
            self.apply_project_settings(&draft);
            ps.baseline = ps.draft.clone();
        }
        if !close {
            self.ps = Some(ps);
        }
    }

    /// Project: имя, SDK, уровень языка, папка вывода.
    fn ps_project_page(&mut self, ui: &mut Ui, ps: &mut PsState, root: &Path, th: &Theme) {
        page_frame(ui, |ui| {
            ui.label(RichText::new("Project").font(theme::semibold(13.0)).color(th.fg));
            ui.label(RichText::new("Default settings for all modules. Configure these parameters for each module on the module page as needed.").color(th.info_fg).size(12.0));
            ui.add_space(14.0);
            let label_w = 110.0;
            form_row(ui, "Name:", label_w, th, |ui| {
                ui.add(egui::TextEdit::singleline(&mut ps.draft.name).desired_width(300.0).margin(egui::vec2(8.0, 5.0)));
            });
            ui.add_space(4.0);
            form_row(ui, "SDK:", label_w, th, |ui| {
                self.sdk_combo(ui, ps, th, 470.0);
                ui.add_space(8.0);
                if secondary_button(ui, "Edit", th).clicked() {
                    ps.sdk_sel = ps.draft.sdk.clone().or_else(|| runner::default_jdk().map(|j| j.home));
                    ps.page = 5;
                }
            });
            ui.add_space(4.0);
            form_row(ui, "Language level:", label_w, th, |ui| {
                let sdk_major = ps.draft.jdk().or_else(runner::default_jdk).map(|j| j.major);
                let current = match ps.draft.level {
                    Some(l) => level_label(l),
                    None => match sdk_major {
                        Some(m) => format!("SDK default ({})", level_label(m)),
                        None => "SDK default".into(),
                    },
                };
                let bold = ps.draft.level.is_some();
                combo(ui, "ps-level", 562.0, th, |ui, rect| {
                    let font = if bold { theme::semibold(13.0) } else { egui::FontId::proportional(13.0) };
                    ui.painter().text(egui::pos2(rect.left() + 10.0, rect.center().y), Align2::LEFT_CENTER, &current, font, th.fg);
                }, |ui| {
                    if pick_row(ui, None, "SDK default", "", ps.draft.level.is_none(), th) {
                        ps.draft.level = None;
                    }
                    for (l, _) in LANGUAGE_LEVELS {
                        let too_new = sdk_major.is_some_and(|m| *l > m);
                        let label = level_label(*l);
                        if pick_row(ui, None, &label, if too_new { "новее SDK" } else { "" }, ps.draft.level == Some(*l), th) {
                            ps.draft.level = Some(*l);
                        }
                    }
                });
            });
            ui.add_space(4.0);
            form_row(ui, "Compiler output:", label_w, th, |ui| {
                let mut text = ps.draft.output_dir(root).display().to_string();
                let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(530.0).margin(egui::vec2(8.0, 5.0)));
                if r.changed() {
                    ps.draft.output = (!text.trim().is_empty()).then(|| PathBuf::from(text.trim()));
                }
                if icon_button(ui, "nodes_folder", 30.0, 16.0, false, true, th).on_hover_text("Выбрать папку").clicked() {
                    self.spawn_picker_mode(PickMode::Output);
                }
            });
            ui.horizontal(|ui| {
                ui.add_space(label_w);
                ui.label(RichText::new("Used for module subdirectories, Production and Test directories for the corresponding sources.").color(th.info_fg).size(12.0));
            });
        });
    }

    /// Выпадающий список SDK как в IntelliJ: настроенные, «Add JDK from disk…», найденные.
    fn sdk_combo(&mut self, ui: &mut Ui, ps: &mut PsState, th: &Theme, width: f32) {
        let configured = self.configured_jdks(ps.draft.sdk.as_deref());
        let detected: Vec<Jdk> = self.detected_jdks.clone().unwrap_or_default().into_iter().filter(|d| !configured.iter().any(|c| c.home == d.home)).collect();
        let current = ps.draft.jdk();
        let default = runner::default_jdk();
        let mut pick: Option<Option<PathBuf>> = None;
        let mut add_disk = false;
        combo(ui, "ps-sdk", width, th, |ui, rect| {
            let x = rect.left() + 8.0;
            icons::paint(ui, "nodes_jdk", Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(16.0, rect.height())), 16.0);
            let (name, desc) = match (&current, &ps.draft.sdk, &default) {
                (Some(j), _, _) => (j.short_name(), j.description()),
                (None, Some(p), _) => ("<не найден>".to_string(), p.display().to_string()),
                (None, None, Some(d)) => ("JAVA_HOME".to_string(), format!("{} {}", d.short_name(), d.description())),
                (None, None, None) => ("<No SDK>".to_string(), String::new()),
            };
            let r = ui.painter().text(egui::pos2(x + 22.0, rect.center().y), Align2::LEFT_CENTER, name, theme::semibold(13.0), th.fg);
            ui.painter().text(egui::pos2(r.right() + 6.0, rect.center().y), Align2::LEFT_CENTER, desc, egui::FontId::proportional(13.0), th.info_fg);
        }, |ui| {
            let dflt = default.as_ref().map(|d| format!("JAVA_HOME: {}", d.description())).unwrap_or_else(|| "JDK не найден".into());
            if pick_row(ui, Some("nodes_jdk"), "<No SDK>", &dflt, ps.draft.sdk.is_none(), th) {
                pick = Some(None);
            }
            for j in &configured {
                if pick_row(ui, Some("nodes_jdk"), &j.short_name(), &j.description(), ps.draft.sdk.as_deref() == Some(j.home.as_path()), th) {
                    pick = Some(Some(j.home.clone()));
                }
            }
            ui.separator();
            if pick_row(ui, Some("nodes_folder"), "Add JDK from disk…", "", false, th) {
                add_disk = true;
            }
            if !detected.is_empty() {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add_space(10.0);
                    ui.label(RichText::new("Detected SDKs").color(th.info_fg).size(12.0));
                });
                for j in &detected {
                    if pick_row(ui, Some("nodes_jdk"), &j.description(), &pretty_home(&j.home), false, th) {
                        pick = Some(Some(j.home.clone()));
                    }
                }
            }
        });
        if let Some(p) = pick {
            if let Some(h) = &p {
                if !self.cfg.jdks.contains(h) {
                    self.cfg.jdks.push(h.clone());
                    self.cfg.save();
                }
            }
            ps.draft.sdk = p;
        }
        if add_disk {
            self.spawn_picker_mode(PickMode::Jdk);
        }
    }

    /// Modules: один модуль = корень проекта; разметка папок Sources/Tests/Resources/Excluded.
    fn ps_modules_page(&mut self, ui: &mut Ui, ps: &mut PsState, root: &Path, th: &Theme) {
        let module = ps.draft.display_name(root);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            list_column(ui, th, &[("general_add", "Новый модуль — пока поддерживается один модуль на проект", false), ("general_remove", "Удалить модуль", false), ("general_copy", "Копировать", false)], |ui, w| {
                nav_item_icon(ui, "nodes_module", &module, true, w, th);
            });
            let w = ui.available_width();
            ui.allocate_ui_with_layout(egui::vec2(w, ui.available_height()), Layout::top_down(Align::Min), |ui| {
                page_frame(ui, |ui| {
                    form_row(ui, "Name:", 60.0, th, |ui| {
                        ui.add(egui::TextEdit::singleline(&mut ps.draft.name).desired_width(ui.available_width() - 10.0).margin(egui::vec2(8.0, 5.0)));
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        for (i, t) in ["Sources", "Paths", "Dependencies"].iter().enumerate() {
                            if segment(ui, t, ps.module_tab == i as u8, th).clicked() {
                                ps.module_tab = i as u8;
                            }
                        }
                    });
                    ui.add_space(8.0);
                    match ps.module_tab {
                        0 => self.ps_module_sources(ui, ps, root, th),
                        1 => {
                            ui.label(RichText::new("Compiler output").font(theme::semibold(13.0)).color(th.fg));
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.add(icons::image("general_greenCheckmark", 16.0));
                                ui.label(RichText::new("Inherit project compile output path").color(th.fg));
                            });
                            ui.label(RichText::new(ps.draft.output_dir(root).display().to_string()).color(th.info_fg));
                            ui.add_space(6.0);
                            ui.label(RichText::new("Папку вывода можно изменить на странице Project.").color(th.info_fg).size(12.0));
                        }
                        _ => {
                            let sdk = ps.draft.jdk().or_else(runner::default_jdk);
                            ui.label(RichText::new("Module dependencies").color(th.info_fg).size(12.0));
                            ui.add_space(4.0);
                            dep_row(ui, "nodes_folder", "<Module source>", "", th);
                            match &sdk {
                                Some(j) => dep_row(ui, "nodes_jdk", &format!("{} (Module SDK)", j.short_name()), &j.description(), th),
                                None => dep_row(ui, "nodes_jdk", "<No SDK>", "", th),
                            }
                            for jar in lib_jars(root) {
                                let name = jar.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                                dep_row(ui, "nodes_library", &name, "Compile", th);
                            }
                        }
                    }
                });
            });
        });
    }

    fn ps_module_sources(&mut self, ui: &mut Ui, ps: &mut PsState, root: &Path, th: &Theme) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Mark as:").color(th.fg));
            ui.add_space(8.0);
            let rel = ps.sel_dir.as_ref().and_then(|d| d.strip_prefix(root).ok()).map(Path::to_path_buf).filter(|r| !r.as_os_str().is_empty());
            for (mark, icon, text) in [
                (Mark::Sources, "nodes_sourceRoot", "Sources"),
                (Mark::Tests, "nodes_testRoot", "Tests"),
                (Mark::Resources, "nodes_resourcesRoot", "Resources"),
                (Mark::Excluded, "nodes_excludeRoot", "Excluded"),
            ] {
                let on = rel.as_ref().is_some_and(|r| ps.draft.mark_of(r) == Some(mark));
                let b = egui::Button::image_and_text(icons::image(icon, 16.0), RichText::new(text).color(if rel.is_some() { th.fg } else { th.disabled_fg }))
                    .frame(on)
                    .fill(if on { th.pressed_bg } else { Color32::TRANSPARENT });
                let r = ui.add_enabled(rel.is_some(), b).on_hover_text("Выберите папку в дереве; повторное нажатие снимает отметку");
                if r.clicked() {
                    if let Some(rel) = &rel {
                        ps.draft.toggle_mark(rel, mark);
                    }
                }
            }
        });
        ui.add_space(6.0);
        let h = ui.available_height() - 4.0;
        let w = ui.available_width();
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            let tree_w = (w * 0.58).max(280.0);
            ui.allocate_ui_with_layout(egui::vec2(tree_w, h), Layout::top_down(Align::Min), |ui| {
                ui.set_min_size(egui::vec2(tree_w, h));
                egui::ScrollArea::both().id_salt("ps-dir-tree").auto_shrink([false, false]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    dir_tree(ui, root, root, 0, ps, th);
                });
            });
            ui.painter().vline(ui.cursor().left(), ui.max_rect().y_range(), Stroke::new(1.0_f32, th.popup_border));
            ui.allocate_ui_with_layout(egui::vec2(w - tree_w, h), Layout::top_down(Align::Min), |ui| {
                Frame::none().inner_margin(Margin::symmetric(12.0, 4.0)).show(ui, |ui| {
                    ui.label(RichText::new(elide_path(&pretty_home(root), 34)).font(theme::semibold(12.5)).color(th.fg)).on_hover_text(root.display().to_string());
                    ui.add_space(8.0);
                    let auto = ps.draft.sources.is_empty();
                    let lists: [(&str, Color32, Mark); 4] = [
                        ("Source Folders", Color32::from_rgb(0x54, 0x8A, 0xF7), Mark::Sources),
                        ("Test Source Folders", Color32::from_rgb(0x5F, 0xB8, 0x65), Mark::Tests),
                        ("Resource Folders", Color32::from_rgb(0xC7, 0x9B, 0x4E), Mark::Resources),
                        ("Excluded Folders", Color32::from_rgb(0xE0, 0x7A, 0x5F), Mark::Excluded),
                    ];
                    for (title, color, mark) in lists {
                        let items: Vec<PathBuf> = match mark {
                            Mark::Sources => ps.draft.sources.clone(),
                            Mark::Tests => ps.draft.tests.clone(),
                            Mark::Resources => ps.draft.resources.clone(),
                            Mark::Excluded => ps.draft.excluded.clone(),
                        };
                        if items.is_empty() && !(mark == Mark::Sources && auto) {
                            continue;
                        }
                        ui.label(RichText::new(title).color(color));
                        if items.is_empty() {
                            let src = source_root(root);
                            let rel = src.strip_prefix(root).map(|r| r.display().to_string()).unwrap_or_default();
                            ui.label(RichText::new(format!("  {}  (определено автоматически)", if rel.is_empty() { ".".into() } else { rel })).color(th.info_fg));
                        }
                        for it in items {
                            ui.horizontal(|ui| {
                                ui.add_space(8.0);
                                ui.label(RichText::new(it.display().to_string()).color(color));
                                if icon_button(ui, "general_closeSmall", 20.0, 14.0, false, true, th).on_hover_text("Снять отметку").clicked() {
                                    ps.draft.toggle_mark(&it, mark);
                                }
                            });
                        }
                        ui.add_space(6.0);
                    }
                });
            });
        });
    }

    /// Libraries: JAR-файлы папки `lib/`.
    fn ps_libraries_page(&mut self, ui: &mut Ui, ps: &mut PsState, root: &Path, th: &Theme) {
        let jars = lib_jars(root);
        let mut add = false;
        let mut remove = false;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            let sel_exists = ps.lib_sel.as_ref().is_some_and(|s| jars.contains(s));
            let clicks = list_column(ui, th, &[("general_add", "Добавить JAR (копируется в lib/)", true), ("general_remove", "Удалить из lib/", sel_exists), ("general_copy", "Копировать", false)], |ui, w| {
                if jars.is_empty() {
                    ui.add_space(ui.available_height() / 2.0 - 20.0);
                    ui.vertical_centered(|ui| ui.label(RichText::new("Nothing to show").color(th.info_fg)));
                }
                for j in &jars {
                    let name = j.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    if nav_item_icon(ui, "nodes_library", &name, ps.lib_sel.as_ref() == Some(j), w, th).clicked() {
                        ps.lib_sel = Some(j.clone());
                        ps.lib_confirm_delete = false;
                    }
                }
            });
            add = clicks[0];
            remove = clicks[1];
            let w = ui.available_width();
            ui.allocate_ui_with_layout(egui::vec2(w, ui.available_height()), Layout::top_down(Align::Min), |ui| {
                match ps.lib_sel.clone().filter(|s| jars.contains(s)) {
                    None => centered_hint(ui, "Select a library to view or edit its details here", th),
                    Some(j) => page_frame(ui, |ui| {
                        let name = j.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        form_row(ui, "Name:", 60.0, th, |ui| {
                            ui.label(RichText::new(&name).color(th.fg));
                        });
                        ui.add_space(8.0);
                        ui.label(RichText::new("Classes").color(th.info_fg));
                        ui.horizontal(|ui| {
                            ui.add(icons::image("fileTypes_archive", 16.0));
                            ui.label(RichText::new(j.display().to_string()).color(th.fg));
                        });
                        if let Ok(m) = std::fs::metadata(&j) {
                            ui.label(RichText::new(format!("{:.1} КБ", m.len() as f64 / 1024.0)).color(th.info_fg).size(12.0));
                        }
                        if ps.lib_confirm_delete {
                            ui.add_space(12.0);
                            ui.label(RichText::new(format!("Удалить файл {} из папки lib/? Отменить нельзя.", name)).color(th.warning));
                            ui.horizontal(|ui| {
                                if primary_button(ui, "Удалить", th).clicked() {
                                    match std::fs::remove_file(&j) {
                                        Ok(()) => ps.lib_sel = None,
                                        Err(e) => self.status = format!("Не удалось удалить: {e}"),
                                    }
                                    ps.lib_confirm_delete = false;
                                }
                                ui.add_space(8.0);
                                if secondary_button(ui, "Отмена", th).clicked() {
                                    ps.lib_confirm_delete = false;
                                }
                            });
                        }
                    }),
                }
            });
        });
        if add {
            self.spawn_picker_mode(PickMode::Jar);
        }
        if remove {
            ps.lib_confirm_delete = true;
        }
    }

    /// SDKs: настроенные JDK, добавление с диска и из найденных.
    fn ps_sdks_page(&mut self, ui: &mut Ui, ps: &mut PsState, th: &Theme) {
        // В списке — все известные JDK: добавленные вручную, JDK проекта и найденные на диске.
        let mut configured = self.configured_jdks(ps.draft.sdk.as_deref());
        for d in self.detected_jdks.clone().unwrap_or_default() {
            if !configured.iter().any(|c| c.home == d.home) {
                configured.push(d);
            }
        }
        let detected: Vec<Jdk> = Vec::new();
        if ps.sdk_sel.is_none() {
            ps.sdk_sel = ps.draft.sdk.clone().or_else(|| runner::default_jdk().map(|j| j.home));
        }
        let mut add_disk = false;
        let mut add_detected: Option<PathBuf> = None;
        let mut remove = false;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            let sel_removable = ps.sdk_sel.as_ref().is_some_and(|s| self.cfg.jdks.contains(s));
            let clicks = list_column(ui, th, &[("general_add", "Добавить SDK", true), ("general_remove", "Убрать из списка", sel_removable), ("general_copy", "Копировать", false)], |ui, w| {
                if configured.is_empty() {
                    let _ = &detected;
                    ui.add_space(20.0);
                    ui.vertical_centered(|ui| ui.label(RichText::new("Nothing to show").color(th.info_fg)));
                }
                for j in &configured {
                    if nav_item_icon(ui, "nodes_jdk", &j.short_name(), ps.sdk_sel.as_deref() == Some(j.home.as_path()), w, th).clicked() {
                        ps.sdk_sel = Some(j.home.clone());
                    }
                }
            });
            if clicks[0] {
                ui.memory_mut(|m| m.toggle_popup(Id::new("ps-sdk-add")));
            }
            remove = clicks[1];
            let w = ui.available_width();
            ui.allocate_ui_with_layout(egui::vec2(w, ui.available_height()), Layout::top_down(Align::Min), |ui| {
                if ui.memory(|m| m.is_popup_open(Id::new("ps-sdk-add"))) {
                    page_frame(ui, |ui| {
                        ui.label(RichText::new("Добавить SDK").font(theme::semibold(13.0)).color(th.fg));
                        ui.add_space(6.0);
                        if pick_row(ui, Some("nodes_folder"), "Add JDK from disk…", "", false, th) {
                            add_disk = true;
                            ui.memory_mut(|m| m.close_popup());
                        }
                        if !detected.is_empty() {
                            ui.add_space(6.0);
                            ui.label(RichText::new("Detected SDKs").color(th.info_fg).size(12.0));
                            for j in &detected {
                                if pick_row(ui, Some("nodes_jdk"), &j.description(), &pretty_home(&j.home), false, th) {
                                    add_detected = Some(j.home.clone());
                                    ui.memory_mut(|m| m.close_popup());
                                }
                            }
                        }
                    });
                    return;
                }
                match ps.sdk_sel.as_deref().and_then(jdk::read_jdk) {
                    None => centered_hint(ui, "Select an SDK to view or edit its details here", th),
                    Some(j) => page_frame(ui, |ui| {
                        form_row(ui, "Name:", 120.0, th, |ui| {
                            ui.label(RichText::new(j.short_name()).font(theme::semibold(13.0)).color(th.fg));
                        });
                        form_row(ui, "JDK home path:", 120.0, th, |ui| {
                            ui.label(RichText::new(j.home.display().to_string()).color(th.fg));
                        });
                        form_row(ui, "Version:", 120.0, th, |ui| {
                            ui.label(RichText::new(j.description()).color(th.fg));
                        });
                        ui.add_space(10.0);
                        let is_project = ps.draft.sdk.as_deref() == Some(j.home.as_path());
                        if is_project {
                            ui.label(RichText::new("Это SDK проекта.").color(th.info_fg));
                        } else if secondary_button(ui, "Сделать SDK проекта", th).clicked() {
                            ps.draft.sdk = Some(j.home.clone());
                        }
                    }),
                }
            });
        });
        if add_disk {
            self.spawn_picker_mode(PickMode::Jdk);
        }
        if let Some(h) = add_detected {
            self.add_jdk(h);
            ps.sdk_sel = self.cfg.jdks.last().cloned();
        }
        if remove {
            if let Some(s) = ps.sdk_sel.take() {
                self.cfg.jdks.retain(|j| j != &s);
                self.cfg.save();
                if ps.draft.sdk.as_ref() == Some(&s) {
                    ps.draft.sdk = None;
                }
            }
        }
    }
}

// ---------------------------------------------------------------- виджеты окна

fn page_frame(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    Frame::none().inner_margin(Margin { left: 20.0, right: 20.0, top: 16.0, bottom: 8.0 }).show(ui, |ui| {
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
        add(ui);
    });
}

fn section_title(ui: &mut Ui, text: &str, th: &Theme) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        ui.label(RichText::new(text).font(theme::semibold(13.0)).color(th.fg));
    });
    ui.add_space(2.0);
}

/// Пункт левого списка разделов (отступ 40 px, синее выделение).
fn nav_item(ui: &mut Ui, text: &str, selected: bool, badge: Option<usize>, width: f32, th: &Theme) -> Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 24.0), Sense::click());
    let bg = Rect::from_min_max(egui::pos2(rect.left() + 10.0, rect.top() + 1.0), egui::pos2(rect.right() - 8.0, rect.bottom() - 1.0));
    if selected {
        ui.painter().rect_filled(bg, 4.0_f32, th.sel_bg);
    } else if resp.hovered() {
        ui.painter().rect_filled(bg, 4.0_f32, th.list_hover_bg);
    }
    ui.painter().text(egui::pos2(rect.left() + 40.0, rect.center().y), Align2::LEFT_CENTER, text, egui::FontId::proportional(13.0), th.fg);
    if let Some(n) = badge {
        let c = egui::pos2(bg.right() - 14.0, rect.center().y);
        ui.painter().circle_filled(c, 8.0, th.error);
        ui.painter().text(c, Align2::CENTER_CENTER, n.to_string(), egui::FontId::proportional(10.0), Color32::WHITE);
    }
    resp
}

fn nav_item_icon(ui: &mut Ui, icon: &str, text: &str, selected: bool, width: f32, th: &Theme) -> Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 26.0), Sense::click());
    let bg = rect.shrink2(egui::vec2(6.0, 1.0));
    if selected {
        ui.painter().rect_filled(bg, 4.0_f32, th.sel_bg);
    } else if resp.hovered() {
        ui.painter().rect_filled(bg, 4.0_f32, th.list_hover_bg);
    }
    icons::paint(ui, icon, Rect::from_min_size(egui::pos2(rect.left() + 10.0, rect.top()), egui::vec2(16.0, rect.height())), 16.0);
    ui.painter().text(egui::pos2(rect.left() + 32.0, rect.center().y), Align2::LEFT_CENTER, text, egui::FontId::proportional(13.0), th.fg);
    resp
}

/// Средняя колонка со списком и тулбаром «+ − копировать». Возвращает нажатия кнопок тулбара.
fn list_column(ui: &mut Ui, th: &Theme, tools: &[(&str, &str, bool)], body: impl FnOnce(&mut Ui, f32)) -> Vec<bool> {
    let w = 172.0;
    let h = ui.available_height();
    let mut clicks = vec![false; tools.len()];
    ui.allocate_ui_with_layout(egui::vec2(w, h), Layout::top_down(Align::Min), |ui| {
        ui.set_min_size(egui::vec2(w, h));
        ui.horizontal(|ui| {
            ui.set_height(28.0);
            ui.add_space(4.0);
            for (i, (icon, tip, enabled)) in tools.iter().enumerate() {
                if icon_button(ui, icon, 24.0, 16.0, false, *enabled, th).on_hover_text(*tip).clicked() && *enabled {
                    clicks[i] = true;
                }
            }
        });
        ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0_f32, th.popup_border));
        ui.add_space(4.0);
        egui::ScrollArea::vertical().id_salt(ui.next_auto_id()).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            body(ui, w);
        });
    });
    ui.painter().vline(ui.cursor().left(), ui.max_rect().y_range(), Stroke::new(1.0_f32, th.popup_border));
    clicks
}

fn centered_hint(ui: &mut Ui, text: &str, th: &Theme) {
    let r = ui.max_rect();
    ui.painter().text(r.center(), Align2::CENTER_CENTER, text, egui::FontId::proportional(13.0), th.fg);
}

fn empty_list_page(ui: &mut Ui, _title: &str, hint: &str, th: &Theme) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
        list_column(ui, th, &[("general_add", "Недоступно в Ferrite", false), ("general_remove", "Удалить", false), ("general_copy", "Копировать", false)], |ui, _| {
            ui.add_space(ui.available_height() / 2.0 - 20.0);
            ui.vertical_centered(|ui| ui.label(RichText::new("Nothing to show").color(th.info_fg)));
        });
        let w = ui.available_width();
        ui.allocate_ui_with_layout(egui::vec2(w, ui.available_height()), Layout::top_down(Align::Min), |ui| {
            centered_hint(ui, hint, th);
        });
    });
}

fn problems_page(ui: &mut Ui, problems: &[String], th: &Theme) {
    page_frame(ui, |ui| {
        if problems.is_empty() {
            ui.horizontal(|ui| {
                ui.add(icons::image("general_greenCheckmark", 16.0));
                ui.label(RichText::new("No problems found").color(th.fg));
            });
        }
        for p in problems {
            ui.horizontal(|ui| {
                ui.add(icons::image("status_error", 16.0));
                ui.label(RichText::new(p).color(th.fg));
            });
        }
    });
}

/// Строка формы: подпись фиксированной ширины + поле.
fn form_row(ui: &mut Ui, label: &str, label_w: f32, th: &Theme, field: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(30.0);
        let (r, _) = ui.allocate_exact_size(egui::vec2(label_w, 30.0), Sense::hover());
        ui.painter().text(egui::pos2(r.left(), r.center().y), Align2::LEFT_CENTER, label, egui::FontId::proportional(13.0), th.fg);
        field(ui);
    });
}

/// Поле-выпадашка в стиле IntelliJ ComboBox.
fn combo(ui: &mut Ui, id: &str, width: f32, th: &Theme, paint: impl FnOnce(&Ui, Rect), menu: impl FnOnce(&mut Ui)) {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 30.0), Sense::click());
    let pid = Id::new(id);
    let open = ui.memory(|m| m.is_popup_open(pid));
    ui.painter().rect_filled(rect, 6.0_f32, th.field_bg);
    let border = if open || resp.has_focus() { th.accent } else if resp.hovered() { th.info_fg } else { th.button_border };
    ui.painter().rect_stroke(rect.shrink(0.5), 6.0_f32, Stroke::new(1.0_f32, border));
    let clip = ui.painter().clip_rect();
    ui.set_clip_rect(rect.shrink2(egui::vec2(2.0, 0.0)).intersect(clip));
    paint(ui, Rect::from_min_max(rect.min, egui::pos2(rect.right() - 26.0, rect.bottom())));
    ui.set_clip_rect(clip);
    icons::image("general_chevronDown", 16.0).tint(th.fg).paint_at(ui, Rect::from_center_size(egui::pos2(rect.right() - 14.0, rect.center().y), Vec2::splat(16.0)));
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(pid));
    }
    egui::popup_below_widget(ui, pid, &resp, PopupCloseBehavior::CloseOnClick, |ui| {
        ui.set_min_width(width - 12.0);
        egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            menu(ui);
        });
    });
}

/// Пункт выпадающего списка: иконка, текст, серая подпись.
fn pick_row(ui: &mut Ui, icon: Option<&str>, text: &str, detail: &str, selected: bool, th: &Theme) -> bool {
    let w = ui.available_width().max(200.0);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 26.0), Sense::click());
    let bg = rect.shrink2(egui::vec2(2.0, 1.0));
    if resp.hovered() {
        ui.painter().rect_filled(bg, 4.0_f32, th.sel_bg);
    } else if selected {
        ui.painter().rect_filled(bg, 4.0_f32, th.list_hover_bg);
    }
    let mut x = rect.left() + 8.0;
    if let Some(i) = icon {
        icons::paint(ui, i, Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(16.0, rect.height())), 16.0);
        x += 22.0;
    }
    let r = ui.painter().text(egui::pos2(x, rect.center().y), Align2::LEFT_CENTER, text, egui::FontId::proportional(13.0), th.fg);
    if !detail.is_empty() {
        ui.painter().text(egui::pos2(r.right() + 6.0, rect.center().y), Align2::LEFT_CENTER, detail, egui::FontId::proportional(13.0), th.info_fg);
    }
    resp.clicked()
}

/// Вкладка-сегмент (Sources / Paths / Dependencies).
fn segment(ui: &mut Ui, text: &str, selected: bool, th: &Theme) -> Response {
    let font = egui::FontId::proportional(13.0);
    let tw = ui.fonts(|f| f.layout_no_wrap(text.to_string(), font.clone(), th.fg).size().x);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(tw + 20.0, 26.0), Sense::click());
    if selected {
        ui.painter().rect_filled(rect, 6.0_f32, th.pressed_bg);
        ui.painter().rect_stroke(rect.shrink(0.5), 6.0_f32, Stroke::new(1.0_f32, th.button_border));
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 6.0_f32, th.hover_bg);
    }
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, font, th.fg);
    resp
}

fn dep_row(ui: &mut Ui, icon: &str, text: &str, detail: &str, th: &Theme) {
    ui.horizontal(|ui| {
        ui.set_height(24.0);
        ui.add(icons::image(icon, 16.0));
        ui.label(RichText::new(text).color(th.fg));
        if !detail.is_empty() {
            ui.label(RichText::new(detail).color(th.info_fg));
        }
    });
}

/// Дерево папок модуля с иконками отметок (Sources/Tests/Resources/Excluded).
fn dir_tree(ui: &mut Ui, dir: &Path, root: &Path, depth: usize, ps: &mut PsState, th: &Theme) {
    let rel = dir.strip_prefix(root).unwrap_or(dir).to_path_buf();
    let is_root = rel.as_os_str().is_empty();
    let expanded = ps.expanded.contains(dir);
    let mut subdirs: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| rd.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect())
        .unwrap_or_default();
    subdirs.retain(|p| !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')));
    subdirs.sort();
    let w = ui.available_width().max(300.0);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 24.0), Sense::click());
    let selected = ps.sel_dir.as_deref() == Some(dir);
    if selected {
        ui.painter().rect_filled(rect.shrink2(egui::vec2(4.0, 0.0)), 4.0_f32, th.sel_bg);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect.shrink2(egui::vec2(4.0, 0.0)), 4.0_f32, th.list_hover_bg);
    }
    let x = rect.left() + 12.0 + depth as f32 * 18.0;
    if !subdirs.is_empty() {
        icons::paint(ui, if expanded { "general_chevronDown" } else { "general_chevronRight" }, Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(16.0, 24.0)), 16.0);
    }
    let (icon, color) = match ps.draft.mark_of(&rel) {
        Some(Mark::Sources) => ("nodes_sourceRoot", Color32::from_rgb(0x54, 0x8A, 0xF7)),
        Some(Mark::Tests) => ("nodes_testRoot", Color32::from_rgb(0x5F, 0xB8, 0x65)),
        Some(Mark::Resources) => ("nodes_resourcesRoot", Color32::from_rgb(0xC7, 0x9B, 0x4E)),
        Some(Mark::Excluded) => ("nodes_excludeRoot", Color32::from_rgb(0xE0, 0x7A, 0x5F)),
        None => ("nodes_folder", th.fg),
    };
    icons::paint(ui, icon, Rect::from_min_size(egui::pos2(x + 18.0, rect.top()), egui::vec2(16.0, 24.0)), 16.0);
    let name = if is_root { dir.display().to_string() } else { dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() };
    ui.painter().text(egui::pos2(x + 40.0, rect.center().y), Align2::LEFT_CENTER, name, egui::FontId::proportional(13.0), color);
    if resp.clicked() {
        ps.sel_dir = Some(dir.to_path_buf());
        if resp.interact_pointer_pos().is_some_and(|p| p.x < x + 18.0) {
            toggle(&mut ps.expanded, dir);
        }
    }
    if resp.double_clicked() {
        toggle(&mut ps.expanded, dir);
    }
    if expanded {
        for d in subdirs {
            dir_tree(ui, &d, root, depth + 1, ps, th);
        }
    }
}

fn toggle(set: &mut HashSet<PathBuf>, p: &Path) {
    if !set.remove(p) {
        set.insert(p.to_path_buf());
    }
}

fn lib_jars(root: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(root.join("lib"))
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("jar"))).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// `C:\Users\me\.jdks\corretto-17` → `~\.jdks\corretto-17`.
fn pretty_home(p: &Path) -> String {
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        if let Ok(rest) = p.strip_prefix(PathBuf::from(home)) {
            return format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display());
        }
    }
    p.display().to_string()
}

/// Длинный путь с многоточием в середине, как в IntelliJ: `C:\Users\me\…\demo`.
fn elide_path(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_string();
    }
    let tail: String = s.chars().skip(n - max / 2).collect();
    let head: String = s.chars().take(max / 2 - 1).collect();
    format!("{head}…{tail}")
}
