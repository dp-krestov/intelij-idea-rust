//! Окно инструмента Gradle / Maven (справа, как в IntelliJ): задачи сборки, моды Minecraft,
//! проверка версии Java, готовые JAR. И перенос настроек проекта из IntelliJ IDEA.

use super::ui::{icon_button, primary_button, secondary_button};
use super::*;
use eframe::egui::{Align, Align2, Frame, Margin, Rect, RichText, Sense, Ui};
use ferrite_core::buildtool::{self, BuildInfo, Task};

use crate::icons;
use crate::theme::Theme;

#[derive(Default)]
pub(super) struct BuildToolState {
    pub info: Option<BuildInfo>,
    /// Задачи, полученные из `gradle tasks --all` (кнопка «Обновить»).
    loaded: Option<Vec<Task>>,
    loading: Option<std::sync::mpsc::Receiver<Result<Vec<Task>, String>>>,
    collapsed: HashSet<String>,
    selected: Option<String>,
    filter: String,
    pub last_task: Option<String>,
}

impl FerriteApp {
    /// Пересчитать сведения о сборке (после открытия проекта или правки build.gradle/pom.xml).
    pub(super) fn refresh_build_info(&mut self) {
        self.build_tool.info = self.root.as_deref().map(buildtool::detect);
        self.build_tool.loaded = None;
    }

    pub(super) fn build_tool_name(&self) -> Option<&'static str> {
        match self.build_sys {
            BuildSystem::Gradle => Some("Gradle"),
            BuildSystem::Maven => Some("Maven"),
            BuildSystem::Plain => None,
        }
    }

    pub(super) fn toggle_build_tool(&mut self) {
        self.show_build_tool = !self.show_build_tool;
        if self.show_build_tool {
            self.show_agent = false;
            self.show_notifications = false;
            if self.build_tool.info.is_none() {
                self.refresh_build_info();
            }
        }
    }

    /// Запустить задачу Gradle/Maven в окне Run (с JDK проекта в JAVA_HOME).
    pub(super) fn run_build_task(&mut self, ctx: &egui::Context, task: &str) {
        let Some(root) = self.root.clone() else { return };
        if self.job.as_ref().is_some_and(|j| j.is_running()) {
            self.status = "Процесс уже запущен (Ctrl+F2 — остановить)".into();
            return;
        }
        let Some(step) = buildtool::task_step(&root, self.build_sys, task) else { return };
        self.save_all();
        self.console.clear();
        let (tx, rx) = channel();
        let c = ctx.clone();
        self.job = Some(runner::spawn(vec![step], tx, Arc::new(move || c.request_repaint())));
        self.run_rx = Some(rx);
        self.bottom = BottomTab::Run;
        self.show_bottom = true;
        self.build_tool.last_task = Some(task.to_string());
        self.status = format!("{}: {task}", self.build_tool_name().unwrap_or("Build"));
    }

    /// Задача для кнопки ▶ в Gradle-проекте мода: runClient вместо `gradle run`.
    pub(super) fn mod_run_task(&self) -> Option<String> {
        let info = self.build_tool.info.as_ref()?;
        info.loader?;
        info.tasks.iter().find(|t| t.name.ends_with("runClient") || t.name == "runServer").map(|t| t.name.clone())
    }

    fn start_loading_tasks(&mut self) {
        let Some(root) = self.root.clone() else { return };
        let Some(step) = buildtool::task_step(&root, BuildSystem::Gradle, "tasks --all") else { return };
        let (tx, rx) = channel();
        let ctx = self.ctx.clone();
        let jdk = runner::options().jdk_home;
        std::thread::spawn(move || {
            let mut cmd = std::process::Command::new(&step.program);
            cmd.args(&step.args).current_dir(&step.cwd).stdin(std::process::Stdio::null());
            if let Some(h) = jdk {
                cmd.env("JAVA_HOME", h);
            }
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            let r = match cmd.output() {
                Ok(o) if o.status.success() => Ok(buildtool::parse_gradle_tasks(&String::from_utf8_lossy(&o.stdout))),
                Ok(o) => Err(String::from_utf8_lossy(&o.stderr).lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("ошибка Gradle").to_string()),
                Err(e) => Err(format!("не удалось запустить Gradle: {e}")),
            };
            let _ = tx.send(r);
            ctx.request_repaint();
        });
        self.build_tool.loading = Some(rx);
    }

    /// Подобрать установленный JDK нужной версии и сделать его SDK проекта.
    fn pick_jdk_for(&mut self, major: u32) {
        let jdks = ferrite_core::jdk::detect();
        let best = jdks.iter().find(|j| j.major == major).or_else(|| jdks.iter().filter(|j| j.major > major).min_by_key(|j| j.major));
        match best.cloned() {
            Some(j) => {
                let mut s = self.proj.clone();
                s.sdk = Some(j.home.clone());
                if !self.cfg.jdks.contains(&j.home) {
                    self.cfg.jdks.push(j.home.clone());
                    self.cfg.save();
                }
                self.apply_settings_from_tool(&s);
                self.toast(format!("SDK проекта: {} ({})", j.short_name(), j.description()), crate::fx::ToastKind::Success);
            }
            None => self.toast(format!("JDK {major} не найден — установите его или добавьте в Project Structure → SDKs"), crate::fx::ToastKind::Error),
        }
    }

    fn apply_settings_from_tool(&mut self, s: &ferrite_core::settings::ProjectSettings) {
        let Some(root) = self.root.clone() else { return };
        if s.save(&root).is_ok() {
            self.proj = s.clone();
            ferrite_core::settings::apply(&root, &self.proj);
            for t in &mut self.tabs {
                t.check_due = Some(0.0);
            }
        }
    }

    /// Перенести настройки из `.idea` (SDK, уровень языка, папки, библиотеки). `quiet` — без сообщения, если переносить нечего.
    pub(super) fn import_intellij(&mut self, quiet: bool) {
        let Some(root) = self.root.clone() else { return };
        let jdks = ferrite_core::jdk::detect();
        match ferrite_core::idea::import(&root, &jdks) {
            Some(r) => {
                let mut s = r.settings;
                // Имя совпадает с папкой — не храним.
                if root.file_name().is_some_and(|n| n.to_string_lossy() == s.name) {
                    s.name.clear();
                }
                self.apply_settings_from_tool(&s);
                self.java_kinds.clear();
                let text = if r.notes.is_empty() { "настроек для переноса нет".to_string() } else { r.notes.join(", ") };
                self.notifications.push(format!("Импорт из IntelliJ IDEA: {text}"));
                self.toast(format!("Перенесено из IntelliJ IDEA: {text}"), crate::fx::ToastKind::Success);
            }
            None if !quiet => self.toast("В проекте нет папки .idea — это не проект IntelliJ IDEA".into(), crate::fx::ToastKind::Info),
            None => {}
        }
    }

    // ---------------------------------------------------------------- окно

    pub(super) fn build_tool_panel(&mut self, ctx: &egui::Context, th: &Theme) {
        if let Some(rx) = &self.build_tool.loading {
            if let Ok(r) = rx.try_recv() {
                self.build_tool.loading = None;
                match r {
                    Ok(t) if !t.is_empty() => self.build_tool.loaded = Some(t),
                    Ok(_) => self.toast("Gradle не вернул список задач".into(), crate::fx::ToastKind::Error),
                    Err(e) => self.toast(format!("Задачи Gradle: {e}"), crate::fx::ToastKind::Error),
                }
            }
        }
        let Some(name) = self.build_tool_name() else { return };
        egui::SidePanel::right("build-right")
            .resizable(true)
            .default_width(320.0)
            .min_width(240.0)
            .max_width((ctx.screen_rect().width() * 0.45).max(260.0))
            .show_separator_line(false)
            .frame(Frame::none().fill(th.main_bg).inner_margin(Margin::same(th.island_gap / 2.0)))
            .show_animated(ctx, self.show_build_tool, |ui| {
                Frame::none().fill(th.island_bg).rounding(th.island_radius).show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    let mut hide = false;
                    let mut refresh = false;
                    super::ui::tool_header(ui, name, th, |ui| {
                        if icon_button(ui, "general_hide", 28.0, 16.0, false, true, th).on_hover_text("Hide").clicked() {
                            hide = true;
                        }
                        if icon_button(ui, "general_refresh", 28.0, 16.0, false, true, th).on_hover_text("Обновить (перечитать скрипт сборки и список задач)").clicked() {
                            refresh = true;
                        }
                    });
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                        Frame::none().inner_margin(Margin::symmetric(10.0, 4.0)).show(ui, |ui| {
                            self.build_tool_body(ui, ctx, th);
                        });
                    });
                    if hide {
                        self.show_build_tool = false;
                    }
                    if refresh {
                        self.refresh_build_info();
                        if self.build_sys == BuildSystem::Gradle {
                            self.start_loading_tasks();
                        }
                    }
                });
            });
    }

    fn build_tool_body(&mut self, ui: &mut Ui, ctx: &egui::Context, th: &Theme) {
        let Some(info) = self.build_tool.info.clone() else {
            ui.label(RichText::new("Нет сведений о сборке").color(th.info_fg));
            return;
        };
        let width = ui.available_width();
        // Сведения: мод Minecraft, версия Java, обёртка.
        let sdk = self.proj.jdk().or_else(runner::default_jdk);
        let mut pick: Option<u32> = None;
        Frame::none().fill(th.field_bg).rounding(8.0).inner_margin(Margin::same(8.0)).show(ui, |ui| {
            ui.set_width(width - 18.0);
            if let Some(l) = info.loader {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Мод Minecraft:").color(th.info_fg));
                    ui.label(RichText::new(l.name()).font(theme::semibold(13.0)).color(th.fg));
                    if let Some(mc) = &info.minecraft {
                        ui.label(RichText::new(mc).color(th.fg));
                    }
                });
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Java:").color(th.info_fg));
                match info.java {
                    Some(v) => ui.label(RichText::new(format!("нужна {v}")).color(th.fg)),
                    None => ui.label(RichText::new("не указана в скрипте").color(th.fg)),
                };
                ui.label(RichText::new("·").color(th.info_fg));
                match &sdk {
                    Some(j) => ui.label(RichText::new(format!("SDK {} ({})", j.short_name(), j.version)).color(th.fg)),
                    None => ui.label(RichText::new("JDK не найден").color(th.error)),
                };
            });
            if let (Some(need), Some(j)) = (info.java, &sdk) {
                if j.major < need {
                    ui.label(RichText::new(format!("SDK проекта старше нужной версии Java {need} — сборка не пройдёт.")).color(th.warning));
                    if primary_button(ui, &format!("Использовать JDK {need}"), th).clicked() {
                        pick = Some(need);
                    }
                } else if j.major > need && info.loader.is_some() {
                    ui.label(RichText::new(format!("Для модов лучше точная версия: Java {need}.")).color(th.info_fg).size(12.0));
                    if secondary_button(ui, &format!("Использовать JDK {need}"), th).clicked() {
                        pick = Some(need);
                    }
                }
            }
            if !info.wrapper {
                let (tool, file) = if self.build_sys == BuildSystem::Gradle { ("gradle", "gradlew") } else { ("mvn", "mvnw") };
                ui.label(RichText::new(format!("В проекте нет {file} — нужен установленный {tool} в PATH.")).color(th.warning).size(12.0));
            }
        });
        if let Some(v) = pick {
            self.pick_jdk_for(v);
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add(icons::image("general_search", 16.0));
            ui.add(egui::TextEdit::singleline(&mut self.build_tool.filter).hint_text("Фильтр задач").desired_width(width - 60.0));
        });
        if self.build_tool.loading.is_some() {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(14.0));
                ui.label(RichText::new("Gradle загружает список задач…").color(th.info_fg));
            });
        }
        ui.add_space(4.0);
        // Задачи по группам (из скрипта или полный список Gradle после «Обновить»).
        let tasks = self.build_tool.loaded.clone().unwrap_or_else(|| info.tasks.clone());
        let filter = self.build_tool.filter.to_lowercase();
        let mut groups: Vec<String> = Vec::new();
        for t in &tasks {
            if !groups.contains(&t.group) {
                groups.push(t.group.clone());
            }
        }
        // Группа модов — первой, как самая нужная.
        groups.sort_by_key(|g| (g != "minecraft" && g != "fabric" && g != "forge" && g != "neoforge", g != "build" && g != "lifecycle"));
        let mut run: Option<String> = None;
        ui.spacing_mut().item_spacing.y = 0.0;
        for g in groups {
            let items: Vec<&Task> = tasks.iter().filter(|t| t.group == g && (filter.is_empty() || t.name.to_lowercase().contains(&filter) || t.description.to_lowercase().contains(&filter))).collect();
            if items.is_empty() {
                continue;
            }
            let collapsed = self.build_tool.collapsed.contains(&g) && filter.is_empty();
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(width - 4.0, 24.0), Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(rect, 4.0_f32, th.list_hover_bg);
            }
            icons::paint(ui, if collapsed { "general_chevronRight" } else { "general_chevronDown" }, Rect::from_min_size(rect.min, egui::vec2(16.0, 24.0)), 16.0);
            icons::paint(ui, "nodes_folder", Rect::from_min_size(egui::pos2(rect.left() + 18.0, rect.top()), egui::vec2(16.0, 24.0)), 16.0);
            ui.painter().text(egui::pos2(rect.left() + 40.0, rect.center().y), Align2::LEFT_CENTER, &g, egui::FontId::proportional(13.0), th.fg);
            if resp.clicked() {
                if collapsed {
                    self.build_tool.collapsed.remove(&g);
                } else {
                    self.build_tool.collapsed.insert(g.clone());
                }
            }
            if collapsed {
                continue;
            }
            for t in items {
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(width - 4.0, 24.0), Sense::click());
                let selected = self.build_tool.selected.as_deref() == Some(t.name.as_str());
                if selected {
                    ui.painter().rect_filled(rect, 4.0_f32, th.sel_bg);
                } else if resp.hovered() {
                    ui.painter().rect_filled(rect, 4.0_f32, th.list_hover_bg);
                }
                let icon = if t.group == "minecraft" && t.name.contains("run") { "run_run" } else { "build_build" };
                icons::paint(ui, icon, Rect::from_min_size(egui::pos2(rect.left() + 36.0, rect.top()), egui::vec2(16.0, 24.0)), 14.0);
                let r = ui.painter().text(egui::pos2(rect.left() + 58.0, rect.center().y), Align2::LEFT_CENTER, &t.name, egui::FontId::proportional(13.0), th.fg);
                if !t.description.is_empty() && r.right() + 12.0 < rect.right() {
                    let clip = ui.painter().with_clip_rect(Rect::from_min_max(egui::pos2(r.right() + 8.0, rect.top()), rect.max));
                    clip.text(egui::pos2(r.right() + 10.0, rect.center().y), Align2::LEFT_CENTER, &t.description, egui::FontId::proportional(12.0), th.info_fg);
                }
                let resp = resp.on_hover_text(format!("{}\nДвойной щелчок — запустить", if t.description.is_empty() { &t.name } else { &t.description }));
                if resp.clicked() {
                    self.build_tool.selected = Some(t.name.clone());
                }
                if resp.double_clicked() {
                    run = Some(t.name.clone());
                }
            }
        }
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.add_space(6.0);
        if let Some(sel) = self.build_tool.selected.clone() {
            if primary_button(ui, &format!("Запустить {sel}"), th).clicked() {
                run = Some(sel);
            }
        }
        if self.build_sys == BuildSystem::Gradle && self.build_tool.loaded.is_none() && self.build_tool.loading.is_none() {
            ui.add_space(4.0);
            if ui.add(egui::Button::new(RichText::new("Загрузить все задачи Gradle").color(th.link).size(12.0)).frame(false)).clicked() {
                self.start_loading_tasks();
            }
        }
        // Готовые JAR после сборки.
        if let Some(root) = self.root.clone() {
            let jars = buildtool::output_jars(&root, self.build_sys);
            if !jars.is_empty() {
                ui.add_space(10.0);
                ui.label(RichText::new("Готовые JAR").font(theme::semibold(13.0)).color(th.fg));
                for j in jars.iter().take(6) {
                    ui.horizontal(|ui| {
                        ui.add(icons::image("fileTypes_archive", 16.0));
                        let name = j.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        if ui.add(egui::Button::new(RichText::new(name).color(th.link)).frame(false)).on_hover_text("Показать в проводнике").clicked() {
                            reveal_in_explorer(j);
                        }
                    });
                }
            }
        }
        if let Some(t) = run {
            self.run_build_task(ctx, &t);
        }
        let _ = Align::Min;
    }
}

/// Показать файл в проводнике ОС (выделенным).
fn reveal_in_explorer(p: &Path) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer").arg(format!("/select,{}", p.display())).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg("-R").arg(p).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(dir) = p.parent() {
            let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
        }
    }
}
