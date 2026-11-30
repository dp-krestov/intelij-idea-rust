//! Окно инструмента «AI Agent» (справа, как AI Assistant в IntelliJ) и его настройки.
//!
//! Агент работает в фоне (`ferrite_core::agent`), а каждый его вызов инструмента приходит сюда:
//! по умолчанию пользователь видит, что агент хочет прочитать, изменить или запустить, и
//! разрешает или отклоняет. Авто-разрешение включается отдельно для чтения, записи и команд.

use super::ui::{icon_button, primary_button, secondary_button};
use super::*;
use eframe::egui::{Align, Color32, Frame, Id, Layout, Margin, RichText, Sense, Stroke, Ui};
use ferrite_core::agent::{describe_call, is_ide_tool, tool_kind, AgentCmd, AgentConfig, AgentEvent, AgentSession, Provider, ToolKind, PRESETS};
use serde_json::Value;

use crate::icons;
use crate::theme::Theme;

pub(super) enum ToolState {
    Waiting,
    Running,
    Done(bool),
    Denied,
}

pub(super) enum ChatItem {
    User(String),
    Assistant(String),
    Tool { id: String, name: String, input: Value, state: ToolState, output: String, expanded: bool },
    Error(String),
}

#[derive(Default)]
pub(super) struct AgentPanel {
    session: Option<AgentSession>,
    /// Настройки, с которыми запущен текущий диалог (смена настроек начинает новый).
    started_with: Option<(AgentConfig, PathBuf)>,
    items: Vec<ChatItem>,
    input: String,
    busy: bool,
    focus_input: bool,
    show_key: bool,
    /// Вызов инструмента IDE (задача сборки / запуск), ждущий завершения процесса в окне Run: (id, время, когда процесс стал не запущен).
    pending_ide: Option<(String, Option<f64>)>,
}

impl FerriteApp {
    pub(super) fn toggle_agent(&mut self) {
        self.show_agent = !self.show_agent;
        if self.show_agent {
            self.show_notifications = false;
            self.show_build_tool = false;
            self.agent.focus_input = true;
        }
    }

    /// Настройки агента с учётом переменных окружения для автотестов (не сохраняются).
    fn agent_config(&self) -> AgentConfig {
        let mut c = self.cfg.agent.clone();
        if let Ok(u) = std::env::var("FERRITE_AGENT_URL") {
            c.base_url = u;
        }
        if let Ok(p) = std::env::var("FERRITE_AGENT_PROVIDER") {
            c.provider = if p == "openai" { Provider::OpenAi } else { Provider::Anthropic };
        }
        if let Ok(m) = std::env::var("FERRITE_AGENT_MODEL") {
            c.model = m;
        }
        if let Ok(k) = std::env::var("FERRITE_AGENT_KEY") {
            c.api_key = k;
        }
        c
    }

    pub(super) fn agent_send(&mut self, text: String) {
        let text = text.trim().to_string();
        if text.is_empty() || self.agent.busy {
            return;
        }
        let Some(root) = self.root.clone() else {
            self.agent.items.push(ChatItem::Error("Сначала откройте проект".into()));
            return;
        };
        let cfg = self.agent_config();
        let key = (cfg.clone(), root.clone());
        if self.agent.session.is_none() || self.agent.started_with.as_ref() != Some(&key) {
            let ctx = self.ctx.clone();
            self.agent.session = Some(AgentSession::start(cfg, root.clone(), Arc::new(move || ctx.request_repaint())));
            self.agent.started_with = Some(key);
        }
        // Контекст IDE: открытый файл, строка курсора и выделенный текст.
        let mut msg = text.clone();
        if let Some(t) = self.tabs.get_mut(self.active) {
            let rel = t.path.strip_prefix(&root).unwrap_or(&t.path).to_string_lossy().replace('\\', "/");
            let byte = ferrite_core::char_to_byte(&t.text, t.cursor);
            let line = t.ed.line_of(&t.text, byte) + 1;
            msg.push_str(&format!("\n\n[IDE context] Open file: {rel}, caret at line {line}."));
            let sel = t.ed.primary_sel().range();
            if let Some(s) = t.text.get(sel).filter(|s| !s.trim().is_empty()) {
                let s: String = s.chars().take(6000).collect();
                msg.push_str(&format!("\nSelected text:\n```\n{s}\n```"));
            }
        }
        self.agent.items.push(ChatItem::User(text));
        self.agent.busy = true;
        if let Some(s) = &self.agent.session {
            let _ = s.tx.send(AgentCmd::User(msg));
        }
    }

    fn agent_decide(&mut self, id: &str, allow: bool) {
        let mut write = false;
        let mut call: Option<(String, Value)> = None;
        for it in &mut self.agent.items {
            if let ChatItem::Tool { id: tid, name, input, state, .. } = it {
                if tid == id {
                    write = tool_kind(name) == ToolKind::Write;
                    *state = if allow { ToolState::Running } else { ToolState::Denied };
                    call = Some((name.clone(), input.clone()));
                }
            }
        }
        if allow && write {
            // Несохранённые правки в редакторе не должны потеряться: агент работает с файлами на диске.
            self.save_all();
        }
        if allow {
            if let Some((name, input)) = call.filter(|(n, _)| is_ide_tool(n)) {
                self.agent_exec_ide(id, &name, &input);
                return;
            }
        }
        if let Some(s) = &self.agent.session {
            let _ = s.tx.send(AgentCmd::Decide { id: id.to_string(), allow, note: String::new(), result: None });
        }
    }

    fn agent_reply(&self, id: &str, ok: bool, text: String) {
        if let Some(s) = &self.agent.session {
            let _ = s.tx.send(AgentCmd::Decide { id: id.to_string(), allow: true, note: String::new(), result: Some((ok, text)) });
        }
    }

    fn console_tail(&self, n: usize) -> String {
        let skip = self.console.len().saturating_sub(n);
        self.console.iter().skip(skip).map(|l| match &l.input {
            Some(inp) => format!("{}{inp}", l.text),
            None => l.text.clone(),
        }).collect::<Vec<_>>().join("\n")
    }

    /// Выполнить инструмент IDE, вызванный агентом (после разрешения пользователя).
    fn agent_exec_ide(&mut self, id: &str, name: &str, input: &Value) {
        let s = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
        let ctx = self.ctx.clone();
        let running = self.job.as_ref().is_some_and(|j| j.is_running());
        match name {
            "ide_project_info" => {
                if self.build_tool.info.is_none() {
                    self.refresh_build_info();
                }
                let mut t = String::new();
                if let Some(root) = &self.root {
                    t.push_str(&format!("Project: {}\nBuild system: {}\n", root.display(), self.build_sys.name()));
                }
                let sdk = self.proj.jdk().or_else(runner::default_jdk);
                t.push_str(&format!("Project JDK: {}\n", sdk.map(|j| format!("{} ({})", j.short_name(), j.description())).unwrap_or_else(|| "не найден".into())));
                if let Some(l) = self.proj.level {
                    t.push_str(&format!("Language level: {l}\n"));
                }
                if let Some(info) = &self.build_tool.info {
                    if let Some(l) = info.loader {
                        t.push_str(&format!("Minecraft: {} {}\n", l.name(), info.minecraft.clone().unwrap_or_default()));
                    }
                    if let Some(j) = info.java {
                        t.push_str(&format!("Build script requires Java {j}\n"));
                    }
                    if !info.tasks.is_empty() {
                        t.push_str(&format!("Tasks: {}\n", info.tasks.iter().map(|x| x.name.as_str()).collect::<Vec<_>>().join(", ")));
                    }
                }
                if let (Some(tab), Some(root)) = (self.tabs.get(self.active), &self.root) {
                    t.push_str(&format!("Open file: {}\n", tab.path.strip_prefix(root).unwrap_or(&tab.path).display()));
                }
                t.push_str(&format!("Run window: {}\n", if running { "process running" } else { "idle" }));
                self.agent_reply(id, true, t);
            }
            "ide_open_file" => {
                let Some(root) = self.root.clone() else { return self.agent_reply(id, false, "проект не открыт".into()) };
                let path = root.join(s("path").trim_start_matches(['/', '\\']));
                if !path.starts_with(&root) || !path.is_file() {
                    return self.agent_reply(id, false, format!("файл не найден: {}", s("path")));
                }
                let line = input.get("line").and_then(Value::as_u64).unwrap_or(1).max(1) as usize;
                self.open_at_line(&path, line - 1);
                self.agent_reply(id, true, format!("открыт в редакторе: {} (строка {line})", s("path")));
            }
            "ide_get_run_output" => {
                let n = input.get("lines").and_then(Value::as_u64).unwrap_or(100).clamp(5, 500) as usize;
                let out = if self.console.is_empty() { "(окно Run пусто)".to_string() } else { self.console_tail(n) };
                self.agent_reply(id, true, format!("{}{out}", if running { "[процесс ещё работает]\n" } else { "" }));
            }
            "ide_stop" => {
                if running {
                    self.stop();
                    self.agent_reply(id, true, "процесс остановлен".into());
                } else {
                    self.agent_reply(id, true, "ничего не запущено".into());
                }
            }
            "ide_run_build_task" | "ide_run_main" => {
                if running {
                    return self.agent_reply(id, false, "в окне Run уже работает процесс — дождитесь завершения или вызовите ide_stop".into());
                }
                if name == "ide_run_build_task" {
                    if self.build_sys == BuildSystem::Plain {
                        return self.agent_reply(id, false, "в проекте нет Gradle/Maven — используйте ide_run_main".into());
                    }
                    let task = s("task");
                    if task.is_empty() {
                        return self.agent_reply(id, false, "не указана задача".into());
                    }
                    self.run_build_task(&ctx, &task);
                } else {
                    let main = s("main_class");
                    if !main.is_empty() {
                        self.last_main = Some(main);
                    }
                    self.launch(&ctx, true);
                }
                if self.job.as_ref().is_some_and(|j| j.is_running()) {
                    self.agent.pending_ide = Some((id.to_string(), None));
                } else {
                    let why = self.status.clone();
                    self.agent_reply(id, false, format!("не удалось запустить: {why}"));
                }
            }
            _ => self.agent_reply(id, false, format!("неизвестный инструмент IDE: {name}")),
        }
    }

    /// Задача/программа, запущенная агентом, завершилась — отдать агенту итог и конец вывода.
    fn agent_check_pending_ide(&mut self) {
        let Some((id, since)) = self.agent.pending_ide.clone() else { return };
        if self.job.as_ref().is_some_and(|j| j.is_running()) {
            return;
        }
        let now = self.ctx.input(|i| i.time);
        let finished_line = self.console.iter().rev().take(5).find(|l| l.text.starts_with("Процесс завершён")).map(|l| l.text.clone());
        // Ждём строку о завершении (её добавляет обработка событий процесса), но не дольше 2 с.
        if finished_line.is_none() {
            match since {
                None => {
                    self.agent.pending_ide = Some((id, Some(now)));
                    self.ctx.request_repaint_after(std::time::Duration::from_millis(200));
                    return;
                }
                Some(t) if now - t < 2.0 => {
                    self.ctx.request_repaint_after(std::time::Duration::from_millis(200));
                    return;
                }
                _ => {}
            }
        }
        self.agent.pending_ide = None;
        let ok = finished_line.as_deref().is_some_and(|l| l.contains("успешно"));
        let text = format!("{}\n\n{}", if ok { "Завершено успешно." } else { "Завершено с ошибкой." }, self.console_tail(150));
        self.agent_reply(&id, ok, text);
    }

    fn agent_new_chat(&mut self) {
        if let Some(s) = self.agent.session.take() {
            s.stop();
        }
        self.agent.started_with = None;
        self.agent.pending_ide = None;
        self.agent.items.clear();
        self.agent.busy = false;
        self.agent.focus_input = true;
    }

    /// События агента → чат; авто-разрешение по настройкам.
    pub(super) fn agent_pump(&mut self) {
        self.agent_check_pending_ide();
        let Some(s) = &self.agent.session else { return };
        let events: Vec<AgentEvent> = s.rx.try_iter().collect();
        for e in events {
            match e {
                AgentEvent::Text(t) => match self.agent.items.last_mut() {
                    Some(ChatItem::Assistant(a)) => a.push_str(&t),
                    _ => self.agent.items.push(ChatItem::Assistant(t)),
                },
                AgentEvent::ToolCall { id, name, input } => {
                    // FERRITE_AGENT_AUTO=read — только для автотестов снимками.
                    let test_auto = std::env::var("FERRITE_AGENT_AUTO").unwrap_or_default();
                    let test_auto_read = test_auto == "read" || test_auto == "all";
                    let test_auto_all = test_auto == "all";
                    let auto = match tool_kind(&name) {
                        ToolKind::Read => self.cfg.agent_auto_read || test_auto_read,
                        ToolKind::Write => self.cfg.agent_auto_write || test_auto_all,
                        ToolKind::Run => self.cfg.agent_auto_run || test_auto_all,
                    };
                    self.agent.items.push(ChatItem::Tool { id: id.clone(), name, input, state: ToolState::Waiting, output: String::new(), expanded: false });
                    if auto {
                        self.agent_decide(&id, true);
                    } else {
                        self.toast("Агент ждёт разрешения".into(), crate::fx::ToastKind::Info);
                    }
                }
                AgentEvent::ToolResult { id, ok, output } => {
                    let mut changed: Option<String> = None;
                    for it in &mut self.agent.items {
                        if let ChatItem::Tool { id: tid, name, input, state, output: out, .. } = it {
                            if *tid == id {
                                if !matches!(state, ToolState::Denied) {
                                    *state = ToolState::Done(ok);
                                }
                                *out = output.clone();
                                if ok && tool_kind(name) == ToolKind::Write {
                                    changed = input.get("path").and_then(Value::as_str).map(str::to_string);
                                }
                            }
                        }
                    }
                    if let Some(rel) = changed {
                        self.reload_after_agent(&rel);
                    }
                }
                AgentEvent::Done => self.agent.busy = false,
                AgentEvent::Error(e) => {
                    self.agent.items.push(ChatItem::Error(e));
                    self.agent.busy = false;
                }
            }
        }
    }

    /// Агент изменил файл: перечитать вкладку (если открыта) и дерево проекта.
    fn reload_after_agent(&mut self, rel: &str) {
        let Some(root) = self.root.clone() else { return };
        let path = root.join(rel.trim_start_matches(['/', '\\']));
        if let Some(i) = self.tabs.iter().position(|t| same_path(&t.path, &path)) {
            if !self.tabs[i].dirty {
                if let Ok(mut fresh) = crate::editor::Tab::open(self.tabs[i].path.clone()) {
                    let cur = self.tabs[i].cursor.min(fresh.text.chars().count());
                    fresh.jump_to_char(cur);
                    fresh.check_due = Some(0.0);
                    self.tabs[i] = fresh;
                }
            }
        }
        if let Some(t) = self.tree.as_mut() {
            t.invalidate();
            t.ensure_loaded();
        }
        self.java_kinds.clear();
        self.main_classes = None;
    }

    // ---------------------------------------------------------------- окно

    pub(super) fn agent_panel(&mut self, ctx: &egui::Context, th: &Theme) {
        self.agent_pump();
        egui::SidePanel::right("agent-right")
            .resizable(true)
            .default_width(420.0)
            .min_width(300.0)
            .max_width((ctx.screen_rect().width() * 0.55).max(320.0))
            .show_separator_line(false)
            .frame(Frame::none().fill(th.main_bg).inner_margin(Margin::same(th.island_gap / 2.0)))
            .show_animated(ctx, self.show_agent, |ui| {
                Frame::none().fill(th.island_bg).rounding(th.island_radius).show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    let mut hide = false;
                    let mut new_chat = false;
                    let mut settings = false;
                    super::ui::tool_header(ui, "AI Agent", th, |ui| {
                        if icon_button(ui, "general_hide", 28.0, 16.0, false, true, th).on_hover_text("Hide").clicked() {
                            hide = true;
                        }
                        if icon_button(ui, "general_settings", 28.0, 16.0, false, true, th).on_hover_text("Настройки агента (API, модель, разрешения)").clicked() {
                            settings = true;
                        }
                        if icon_button(ui, "general_add", 28.0, 16.0, false, true, th).on_hover_text("Новый чат").clicked() {
                            new_chat = true;
                        }
                    });
                    let footer_h = 118.0;
                    let body_h = (ui.available_height() - footer_h).max(80.0);
                    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), body_h), Layout::top_down(Align::Min), |ui| {
                        ui.set_min_height(body_h);
                        egui::ScrollArea::vertical().auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
                            Frame::none().inner_margin(Margin::symmetric(12.0, 6.0)).show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 8.0;
                                self.agent_messages(ui, th);
                            });
                        });
                    });
                    self.agent_footer(ui, th);
                    if hide {
                        self.show_agent = false;
                    }
                    if new_chat {
                        self.agent_new_chat();
                    }
                    if settings {
                        self.settings_page = 3;
                        self.settings_open = true;
                    }
                });
            });
    }

    fn agent_messages(&mut self, ui: &mut Ui, th: &Theme) {
        if self.agent.items.is_empty() {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| {
                ui.add(icons::image("toolwindows_agent", 20.0));
                ui.add_space(6.0);
                ui.label(RichText::new("AI Agent").font(theme::semibold(15.0)).color(th.fg));
                ui.add_space(4.0);
                ui.label(RichText::new("Спросите о коде или попросите что-то изменить.\nАгент читает, правит файлы и запускает команды\nтолько с вашего разрешения.").color(th.info_fg));
                ui.add_space(10.0);
                let c = self.agent_config();
                let no_key = c.api_key.trim().is_empty()
                    && std::env::var(if c.provider == Provider::Anthropic { "ANTHROPIC_API_KEY" } else { "OPENAI_API_KEY" }).is_err()
                    && !c.base_url.contains("localhost")
                    && !c.base_url.contains("127.0.0.1");
                if no_key {
                    ui.label(RichText::new("API ещё не настроен").color(th.warning));
                    ui.add_space(4.0);
                    if primary_button(ui, "Настроить API", th).clicked() {
                        self.settings_page = 3;
                        self.settings_open = true;
                    }
                } else {
                    ui.label(RichText::new(format!("{} · {}", c.provider.name(), if c.model.is_empty() { "модель не выбрана" } else { &c.model })).color(th.info_fg).size(12.0));
                }
            });
            return;
        }
        let mut decide: Option<(String, bool)> = None;
        let mut always: Option<ToolKind> = None;
        let width = ui.available_width();
        for it in &mut self.agent.items {
            match it {
                ChatItem::User(t) => {
                    Frame::none().fill(th.field_bg).rounding(8.0).inner_margin(Margin::symmetric(10.0, 8.0)).show(ui, |ui| {
                        ui.set_width(width - 26.0);
                        ui.label(RichText::new(t.as_str()).color(th.fg));
                    });
                }
                ChatItem::Assistant(t) => markdown(ui, t, th, width),
                ChatItem::Error(e) => {
                    ui.horizontal_wrapped(|ui| {
                        ui.add(icons::image("status_error", 16.0));
                        ui.label(RichText::new(e.as_str()).color(th.error));
                    });
                }
                ChatItem::Tool { id, name, input, state, output, expanded } => {
                    let kind = tool_kind(name);
                    let border = if matches!(state, ToolState::Waiting) { th.accent } else { th.popup_border };
                    Frame::none().stroke(Stroke::new(1.0_f32, border)).rounding(8.0).inner_margin(Margin::symmetric(10.0, 8.0)).show(ui, |ui| {
                        ui.set_width(width - 26.0);
                        let head = ui.horizontal(|ui| {
                            let icon = match kind {
                                ToolKind::Read => "general_search",
                                ToolKind::Write => "general_edit",
                                ToolKind::Run => "run_run",
                            };
                            ui.add(icons::image(icon, 16.0));
                            ui.label(RichText::new(describe_call(name, input)).color(th.fg));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let (txt, col) = match state {
                                    ToolState::Waiting => ("ждёт разрешения", th.accent),
                                    ToolState::Running => ("выполняется…", th.info_fg),
                                    ToolState::Done(true) => ("готово", th.run_green),
                                    ToolState::Done(false) => ("ошибка", th.error),
                                    ToolState::Denied => ("отклонено", th.warning),
                                };
                                ui.label(RichText::new(txt).color(col).size(12.0));
                            });
                        });
                        if matches!(state, ToolState::Waiting) {
                            tool_preview(ui, name, input, th, width - 40.0);
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                if primary_button(ui, "Разрешить", th).clicked() {
                                    decide = Some((id.clone(), true));
                                }
                                if secondary_button(ui, "Отклонить", th).clicked() {
                                    decide = Some((id.clone(), false));
                                }
                                let label = match kind {
                                    ToolKind::Read => "Всегда разрешать чтение",
                                    ToolKind::Write => "Всегда разрешать правки",
                                    ToolKind::Run => "Всегда разрешать команды",
                                };
                                if ui.add(egui::Button::new(RichText::new(label).color(th.link).size(12.0)).frame(false)).clicked() {
                                    always = Some(kind);
                                    decide = Some((id.clone(), true));
                                }
                            });
                        } else if !output.is_empty() {
                            let r = head.response.interact(Sense::click());
                            if r.clicked() {
                                *expanded = !*expanded;
                            }
                            if *expanded || matches!(state, ToolState::Done(false)) || kind == ToolKind::Run {
                                let shown: String = output.lines().take(if *expanded { 400 } else { 12 }).collect::<Vec<_>>().join("\n");
                                Frame::none().fill(th.editor_bg).rounding(6.0).inner_margin(Margin::same(6.0)).show(ui, |ui| {
                                    ui.set_width(width - 40.0);
                                    ui.label(RichText::new(shown).font(egui::FontId::monospace(11.5)).color(th.info_fg));
                                });
                            } else {
                                ui.label(RichText::new("показать результат").color(th.link).size(11.5)).on_hover_cursor(egui::CursorIcon::PointingHand);
                            }
                        }
                    });
                }
            }
        }
        if self.agent.busy && !self.agent.items.iter().any(|i| matches!(i, ChatItem::Tool { state: ToolState::Waiting, .. })) {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(14.0));
                ui.label(RichText::new("Агент работает…").color(th.info_fg));
            });
        }
        if let Some(k) = always {
            match k {
                ToolKind::Read => self.cfg.agent_auto_read = true,
                ToolKind::Write => self.cfg.agent_auto_write = true,
                ToolKind::Run => self.cfg.agent_auto_run = true,
            }
            self.cfg.save();
        }
        if let Some((id, allow)) = decide {
            self.agent_decide(&id, allow);
        }
    }

    fn agent_footer(&mut self, ui: &mut Ui, th: &Theme) {
        ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0_f32, th.popup_border));
        Frame::none().inner_margin(Margin::symmetric(10.0, 8.0)).show(ui, |ui| {
            let input_id = Id::new("agent-input");
            let had_focus = ui.memory(|m| m.has_focus(input_id));
            // Enter — отправить, Shift+Enter — новая строка (Enter перехватываем до поля ввода).
            let send_now = had_focus && !self.agent.busy && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter));
            Frame::none().fill(th.field_bg).rounding(8.0).stroke(Stroke::new(1.0_f32, if had_focus { th.accent } else { th.button_border })).inner_margin(Margin::same(6.0)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let r = ui.add(
                        egui::TextEdit::multiline(&mut self.agent.input)
                            .id(input_id)
                            .frame(false)
                            .desired_rows(3)
                            // Ширина без внутренних отступов поля (8), промежутка и кнопки — иначе панель растёт.
                            .desired_width(ui.available_width() - 48.0)
                            .hint_text("Спросите агента или попросите изменить код…"),
                    );
                    if self.agent.focus_input {
                        r.request_focus();
                        self.agent.focus_input = false;
                    }
                    // Фиксированная колонка под кнопку: with_layout занял бы всю ширину и раздувал бы панель.
                    ui.allocate_ui_with_layout(egui::vec2(28.0, 56.0), Layout::bottom_up(Align::Center), |ui| {
                        if self.agent.busy {
                            if icon_button(ui, "run_stop", 28.0, 16.0, false, true, th).on_hover_text("Остановить агента").clicked() {
                                if let Some(s) = &self.agent.session {
                                    s.stop();
                                }
                                self.agent.pending_ide = None;
                                for it in &mut self.agent.items {
                                    if let ChatItem::Tool { state: st @ ToolState::Waiting, .. } = it {
                                        *st = ToolState::Denied;
                                    }
                                }
                            }
                        } else if icon_button(ui, "vcs_arrowRight", 28.0, 16.0, false, !self.agent.input.trim().is_empty(), th).on_hover_text("Отправить  Enter").clicked() || send_now {
                            let t = std::mem::take(&mut self.agent.input);
                            self.agent_send(t);
                        }
                    });
                });
            });
            ui.add_space(4.0);
            let c = &self.cfg;
            let ask: Vec<&str> = [(!c.agent_auto_read, "чтение"), (!c.agent_auto_write, "правки"), (!c.agent_auto_run, "команды")].iter().filter(|x| x.0).map(|x| x.1).collect();
            let mode = if ask.is_empty() { "без подтверждений".to_string() } else { format!("спрашивать: {}", ask.join(", ")) };
            let model = self.agent_config().model;
            ui.label(RichText::new(format!("{} · {mode}", if model.is_empty() { "модель не выбрана".into() } else { model })).color(th.info_fg).size(11.5));
        });
    }

    // ---------------------------------------------------------------- настройки

    pub(super) fn agent_settings_rows(&mut self, ui: &mut Ui, th: &Theme) {
        let mut changed = false;
        let a = &mut self.cfg.agent;
        ui.label(RichText::new("Готовые варианты").color(th.info_fg).size(12.0));
        ui.horizontal_wrapped(|ui| {
            for (name, prov, url, model) in PRESETS {
                let on = a.provider == *prov && a.base_url == *url;
                if ui.selectable_label(on, *name).clicked() {
                    a.provider = *prov;
                    a.base_url = url.to_string();
                    if !model.is_empty() || a.provider == Provider::OpenAi {
                        a.model = model.to_string();
                    }
                    changed = true;
                }
            }
        });
        ui.add_space(10.0);
        let row = |ui: &mut Ui, label: &str, add: &mut dyn FnMut(&mut Ui)| {
            ui.horizontal(|ui| {
                ui.add_sized(egui::vec2(120.0, 26.0), egui::Label::new(RichText::new(label).color(th.fg)));
                add(ui);
            });
        };
        row(ui, "Протокол:", &mut |ui| {
            changed |= ui.radio_value(&mut a.provider, Provider::Anthropic, "Anthropic Messages").changed();
            changed |= ui.radio_value(&mut a.provider, Provider::OpenAi, "OpenAI-compatible").changed();
        });
        row(ui, "Адрес API:", &mut |ui| {
            changed |= ui.add(egui::TextEdit::singleline(&mut a.base_url).desired_width(360.0)).changed();
        });
        let show = &mut self.agent.show_key;
        row(ui, "Ключ API:", &mut |ui| {
            changed |= ui.add(egui::TextEdit::singleline(&mut a.api_key).password(!*show).desired_width(320.0).hint_text("или переменная окружения")).changed();
            if ui.small_button(if *show { "скрыть" } else { "показать" }).clicked() {
                *show = !*show;
            }
        });
        row(ui, "Модель:", &mut |ui| {
            let hint = if a.provider == Provider::Anthropic { "claude-opus-5-5" } else { "например gpt-…, llama3, qwen…" };
            changed |= ui.add(egui::TextEdit::singleline(&mut a.model).desired_width(360.0).hint_text(hint)).changed();
        });
        if a.provider == Provider::Anthropic {
            row(ui, "Усилие (effort):", &mut |ui| {
                for e in ["low", "medium", "high", "xhigh", "max"] {
                    changed |= ui.radio_value(&mut a.effort, e.to_string(), e).changed();
                }
            });
        }
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Ключ хранится в %APPDATA%\\ferrite-ide\\config.txt. Можно оставить поле пустым и задать ANTHROPIC_API_KEY или OPENAI_API_KEY.\nOpenAI-compatible подходит для OpenAI, OpenRouter, DeepSeek, Ollama, LM Studio и других.",
            )
            .color(th.info_fg)
            .size(12.0),
        );
        ui.add_space(14.0);
        ui.label(RichText::new("Разрешения").font(theme::semibold(13.0)).color(th.fg));
        ui.label(RichText::new("По умолчанию агент спрашивает перед каждым действием.").color(th.info_fg).size(12.0));
        changed |= ui.checkbox(&mut self.cfg.agent_auto_read, "Читать файлы и искать по проекту без вопроса").changed();
        changed |= ui.checkbox(&mut self.cfg.agent_auto_write, "Изменять и создавать файлы без вопроса").changed();
        let r = ui.checkbox(&mut self.cfg.agent_auto_run, "Выполнять команды без вопроса");
        changed |= r.changed();
        if self.cfg.agent_auto_run {
            ui.label(RichText::new("Осторожно: агент сможет запускать любые команды в папке проекта.").color(th.warning).size(12.0));
        }
        ui.add_space(12.0);
        if secondary_button(ui, "Проверить в чате", th).clicked() {
            self.settings_open = false;
            self.show_agent = true;
            self.agent_new_chat();
            self.agent_send("Привет! Ответь одним коротким предложением, что ты готов помочь.".into());
        }
        if changed {
            self.cfg.save();
        }
    }
}

/// Простая разметка ответа: блоки ``` — моноширинным шрифтом на фоне редактора, остальное — текст.
fn markdown(ui: &mut Ui, text: &str, th: &Theme, width: f32) {
    let mut in_code = false;
    let mut buf = String::new();
    let flush = |ui: &mut Ui, buf: &mut String, code: bool| {
        let t = buf.trim_end_matches('\n').to_string();
        buf.clear();
        if t.trim().is_empty() {
            return;
        }
        if code {
            Frame::none().fill(th.editor_bg).rounding(6.0).inner_margin(Margin::same(8.0)).show(ui, |ui| {
                ui.set_width(width - 40.0);
                ui.label(RichText::new(t).font(egui::FontId::monospace(12.0)).color(th.text));
            });
        } else {
            ui.label(RichText::new(t.replace("**", "")).color(th.fg));
        }
    };
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with("```") {
            flush(ui, &mut buf, in_code);
            in_code = !in_code;
            continue;
        }
        buf.push_str(line);
    }
    flush(ui, &mut buf, in_code);
}

/// Что именно сделает инструмент: diff правки, начало нового файла, текст команды.
fn tool_preview(ui: &mut Ui, name: &str, input: &Value, th: &Theme, width: f32) {
    let s = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    // Цвета удалённых/добавленных строк как в diff IntelliJ (тёмная тема).
    let (red, green) = if th.dark { (Color32::from_rgb(0x45, 0x2A, 0x2B), Color32::from_rgb(0x29, 0x3D, 0x2E)) } else { (Color32::from_rgb(0xFF, 0xE1, 0xDE), Color32::from_rgb(0xDF, 0xF5, 0xE0)) };
    let lines = |ui: &mut Ui, text: &str, bg: Color32, sign: &str| {
        let n = text.lines().count();
        let shown: Vec<String> = text.lines().take(40).map(|l| format!("{sign} {l}")).collect();
        Frame::none().fill(bg).rounding(4.0).inner_margin(Margin::symmetric(6.0, 3.0)).show(ui, |ui| {
            ui.set_width(width);
            ui.label(RichText::new(shown.join("\n")).font(egui::FontId::monospace(11.5)).color(th.text));
            if n > 40 {
                ui.label(RichText::new(format!("… ещё {} строк", n - 40)).color(th.info_fg).size(11.0));
            }
        });
    };
    match name {
        "edit_file" => {
            lines(ui, &s("old_string"), red, "-");
            lines(ui, &s("new_string"), green, "+");
        }
        "write_file" => lines(ui, &s("content"), green, "+"),
        "run_command" => {
            Frame::none().fill(th.editor_bg).rounding(4.0).inner_margin(Margin::same(6.0)).show(ui, |ui| {
                ui.set_width(width);
                ui.label(RichText::new(format!("> {}", s("command"))).font(egui::FontId::monospace(12.0)).color(th.text));
            });
        }
        _ => {}
    }
}
