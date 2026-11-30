//! Окно New Project (как в IntelliJ): слева — Java / Empty Project и генераторы (Minecraft),
//! справа — параметры. Проект создаётся в фоне (шаблоны модов скачиваются), затем открывается;
//! для Gradle/Maven по желанию сразу запускается сборка, которая докачает всё остальное.

use super::ui::{icon_button, primary_button, secondary_button};
use super::*;
use eframe::egui::{Align, Align2, Color32, Frame, Id, Layout, Margin, PopupCloseBehavior, Rect, RichText, Sense, Stroke, Ui, Vec2};
use ferrite_core::jdk::Jdk;
use ferrite_core::newproject::{self, JavaBuild, Kind, NewProject};
use std::sync::mpsc::Receiver;

use crate::icons;
use crate::theme::Theme;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Java,
    Empty,
    Minecraft,
}

enum CreateMsg {
    Log(String),
    Done(Result<PathBuf, String>),
}

pub(super) struct NewProjectDialog {
    section: Section,
    name: String,
    pub location: PathBuf,
    git: bool,
    build: JavaBuild,
    sample: bool,
    group: String,
    jdk: Option<PathBuf>,
    jdks: Vec<Jdk>,
    advanced: bool,
    /// Minecraft: мод или плагин и платформа.
    plugin: bool,
    loader: Kind,
    versions: HashMap<Kind, Result<Vec<String>, String>>,
    loading: Option<(Kind, Receiver<Result<Vec<String>, String>>)>,
    mc_version: String,
    mod_id: String,
    mod_id_edited: bool,
    auto_build: bool,
    creating: Option<Receiver<CreateMsg>>,
    log: Vec<String>,
    error: Option<String>,
    focus_name: bool,
}

impl NewProjectDialog {
    fn kind(&self) -> Kind {
        match self.section {
            Section::Java => Kind::Java,
            Section::Empty => Kind::Empty,
            Section::Minecraft => {
                if self.plugin {
                    Kind::Paper
                } else {
                    self.loader
                }
            }
        }
    }
}

/// Папка для проектов по умолчанию: рядом с последним открытым проектом, иначе ~/FerriteProjects.
fn default_location(recent: &[PathBuf]) -> PathBuf {
    if let Some(p) = recent.first().and_then(|p| p.parent()) {
        return p.to_path_buf();
    }
    std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_default().join("FerriteProjects")
}

fn unique_name(location: &Path, base: &str) -> String {
    if !location.join(base).exists() {
        return base.to_string();
    }
    (1..100).map(|i| format!("{base}{i}")).find(|n| !location.join(n).exists()).unwrap_or_else(|| base.to_string())
}

impl FerriteApp {
    pub(super) fn open_new_project(&mut self, minecraft: bool) {
        let location = default_location(&self.cfg.recent);
        let jdks = ferrite_core::jdk::detect();
        let jdk = runner::default_jdk().map(|j| j.home).or_else(|| jdks.first().map(|j| j.home.clone()));
        let name = unique_name(&location, if minecraft { "mymod" } else { "untitled" });
        self.new_project = Some(NewProjectDialog {
            section: if minecraft { Section::Minecraft } else { Section::Java },
            mod_id: newproject::sanitize_mod_id(&name),
            name,
            location,
            git: false,
            build: JavaBuild::Plain,
            sample: true,
            group: "com.example".into(),
            jdk,
            jdks,
            advanced: false,
            plugin: false,
            loader: Kind::Fabric,
            versions: HashMap::new(),
            loading: None,
            mc_version: String::new(),
            mod_id_edited: false,
            auto_build: true,
            creating: None,
            log: Vec::new(),
            error: None,
            focus_name: true,
        });
    }

    pub(super) fn new_project_window(&mut self, ctx: &egui::Context, th: &Theme) {
        let Some(mut d) = self.new_project.take() else { return };
        // Фоновая загрузка списка версий Minecraft для выбранной платформы.
        if d.section == Section::Minecraft {
            let kind = d.kind();
            if let Some((k, rx)) = &d.loading {
                if let Ok(r) = rx.try_recv() {
                    let k = *k;
                    d.versions.insert(k, r);
                    d.loading = None;
                }
            } else if !d.versions.contains_key(&kind) {
                let (tx, rx) = channel();
                let c = ctx.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(newproject::mc_versions(kind));
                    c.request_repaint();
                });
                d.loading = Some((kind, rx));
            }
            if let Some(Ok(v)) = d.versions.get(&kind) {
                if !v.contains(&d.mc_version) {
                    d.mc_version = v.first().cloned().unwrap_or_default();
                }
            }
        }
        // Ход создания проекта.
        let mut finished: Option<PathBuf> = None;
        if let Some(rx) = &d.creating {
            while let Ok(m) = rx.try_recv() {
                match m {
                    CreateMsg::Log(l) => d.log.push(l),
                    CreateMsg::Done(Ok(dir)) => finished = Some(dir),
                    CreateMsg::Done(Err(e)) => {
                        d.error = Some(e);
                        d.creating = None;
                        break;
                    }
                }
            }
        }
        if let Some(dir) = finished {
            self.finish_new_project(&d, dir, ctx);
            return;
        }

        let mut close = false;
        let mut create = false;
        let size = egui::vec2(800.0, 600.0).min(ctx.screen_rect().size() - egui::vec2(40.0, 40.0));
        egui::Window::new("New Project")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .fixed_size(size)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .frame(Frame::window(&ctx.style()).inner_margin(Margin::same(0.0)).fill(th.popup_bg).rounding(10.0_f32))
            .show(ctx, |ui| {
                ui.set_min_size(size);
                ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                ui.horizontal(|ui| {
                    ui.set_height(38.0);
                    ui.add_space(14.0);
                    ui.label(RichText::new("New Project").color(th.fg));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(6.0);
                        if icon_button(ui, "general_close", 30.0, 16.0, false, true, th).clicked() {
                            close = true;
                        }
                    });
                });
                ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0_f32, th.popup_border));
                let body_h = size.y - 38.0 - 52.0;
                ui.horizontal_top(|ui| {
                    let left = egui::vec2(230.0, body_h);
                    ui.allocate_ui_with_layout(left, Layout::top_down(Align::Min), |ui| {
                        ui.set_min_size(left);
                        ui.add_space(10.0);
                        group_title(ui, "New Project", th);
                        for (s, icon, label) in [(Section::Java, "fileTypes_java", "Java"), (Section::Empty, "nodes_folder", "Empty Project")] {
                            if section_item(ui, icon, label, d.section == s, left.x, th).clicked() && d.creating.is_none() {
                                d.section = s;
                            }
                        }
                        ui.add_space(8.0);
                        group_title(ui, "Generators", th);
                        if section_item(ui, "nodes_minecraft", "Minecraft", d.section == Section::Minecraft, left.x, th).clicked() && d.creating.is_none() {
                            d.section = Section::Minecraft;
                            if d.name.starts_with("untitled") {
                                d.name = unique_name(&d.location, "mymod");
                                if !d.mod_id_edited {
                                    d.mod_id = newproject::sanitize_mod_id(&d.name);
                                }
                            }
                        }
                    });
                    ui.painter().vline(ui.cursor().left(), ui.max_rect().y_range(), Stroke::new(1.0_f32, th.popup_border));
                    let right = egui::vec2(size.x - left.x, body_h);
                    ui.allocate_ui_with_layout(right, Layout::top_down(Align::Min), |ui| {
                        ui.set_min_size(right);
                        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                            Frame::none().inner_margin(Margin { left: 22.0, right: 22.0, top: 18.0, bottom: 10.0 }).show(ui, |ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(8.0, 10.0);
                                if d.creating.is_some() || (!d.log.is_empty() && d.error.is_some()) {
                                    self.np_progress(ui, &d, th);
                                } else {
                                    self.np_form(ui, &mut d, th);
                                }
                            });
                        });
                    });
                });
                ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0_f32, th.popup_border));
                ui.horizontal(|ui| {
                    ui.set_height(52.0);
                    ui.add_space(12.0);
                    icon_button(ui, "general_questionMark", 28.0, 16.0, false, true, th).on_hover_text(
                        "Java — обычный проект (без системы сборки, Maven или Gradle).\nMinecraft — мод (Fabric, NeoForge, Forge) или плагин Paper из официального шаблона:\nшаблон скачивается сразу, Minecraft и библиотеки — при первой сборке.",
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add_space(8.0);
                        if secondary_button(ui, "Cancel", th).clicked() {
                            close = true;
                        }
                        let busy = d.creating.is_some();
                        let ready = !d.name.trim().is_empty() && (d.section != Section::Minecraft || !d.mc_version.is_empty());
                        if ui.add_enabled_ui(!busy && ready, |ui| primary_button(ui, if busy { "Creating…" } else { "Create" }, th)).inner.clicked() && !busy && ready {
                            create = true;
                        }
                    });
                });
            });
        if ctx.input(|i| i.key_pressed(Key::Escape)) && !ctx.memory(|m| m.any_popup_open()) && d.creating.is_none() {
            close = true;
        }
        if create {
            self.np_start(&mut d, ctx);
        }
        if !close {
            self.new_project = Some(d);
        }
    }

    fn np_form(&mut self, ui: &mut Ui, d: &mut NewProjectDialog, th: &Theme) {
        let lw = 110.0;
        if let Some(e) = &d.error {
            ui.horizontal_wrapped(|ui| {
                ui.add(icons::image("status_error", 16.0));
                ui.label(RichText::new(e).color(th.error));
            });
        }
        np_row(ui, "Name:", lw, th, |ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(280.0).margin(egui::vec2(8.0, 5.0)));
            if d.focus_name {
                r.request_focus();
                d.focus_name = false;
            }
            if r.changed() && !d.mod_id_edited {
                d.mod_id = newproject::sanitize_mod_id(&d.name);
            }
        });
        let mut pick_location = false;
        np_row(ui, "Location:", lw, th, |ui| {
            let mut loc = d.location.display().to_string();
            if ui.add(egui::TextEdit::singleline(&mut loc).desired_width(360.0).margin(egui::vec2(8.0, 5.0))).changed() {
                d.location = PathBuf::from(loc);
            }
            if icon_button(ui, "nodes_folder", 30.0, 16.0, false, true, th).on_hover_text("Выбрать папку").clicked() {
                pick_location = true;
            }
        });
        if pick_location {
            self.spawn_picker_mode(PickMode::NpLocation);
        }
        hint_row(ui, lw, &format!("Project will be created in: {}", d.location.join(d.name.trim()).display()), th);
        np_row(ui, "", lw, th, |ui| {
            ui.checkbox(&mut d.git, "Create Git repository");
        });
        match d.section {
            Section::Empty => {}
            Section::Java => {
                np_row(ui, "Build system:", lw, th, |ui| {
                    for (b, label) in [(JavaBuild::Plain, "Ferrite"), (JavaBuild::Maven, "Maven"), (JavaBuild::Gradle, "Gradle")] {
                        if segment(ui, label, d.build == b, th).clicked() {
                            d.build = b;
                        }
                    }
                });
                np_row(ui, "JDK:", lw, th, |ui| jdk_combo(ui, d, th, None));
                np_row(ui, "", lw, th, |ui| {
                    ui.checkbox(&mut d.sample, "Add sample code");
                });
                if d.build != JavaBuild::Plain {
                    advanced(ui, d, lw, th);
                }
            }
            Section::Minecraft => {
                np_row(ui, "Type:", lw, th, |ui| {
                    if segment(ui, "Mod", !d.plugin, th).clicked() {
                        d.plugin = false;
                    }
                    if segment(ui, "Plugin", d.plugin, th).clicked() {
                        d.plugin = true;
                    }
                });
                np_row(ui, "Platform:", lw, th, |ui| {
                    if d.plugin {
                        segment(ui, "Paper", true, th);
                    } else {
                        for k in [Kind::Fabric, Kind::NeoForge, Kind::Forge] {
                            if segment(ui, k.name(), d.loader == k, th).clicked() {
                                d.loader = k;
                            }
                        }
                    }
                });
                let kind = d.kind();
                np_row(ui, "Minecraft:", lw, th, |ui| match d.versions.get(&kind) {
                    None => {
                        ui.add(egui::Spinner::new().size(14.0));
                        ui.label(RichText::new("Загружаю список версий…").color(th.info_fg));
                    }
                    Some(Err(e)) => {
                        ui.label(RichText::new(format!("Нет связи: {e}")).color(th.error));
                    }
                    Some(Ok(list)) => {
                        let list = list.clone();
                        egui::ComboBox::from_id_salt("np-mc").width(200.0).selected_text(d.mc_version.clone()).height(360.0).show_ui(ui, |ui| {
                            for v in &list {
                                ui.selectable_value(&mut d.mc_version, v.clone(), v);
                            }
                        });
                    }
                });
                if matches!(d.versions.get(&kind), Some(Err(_))) {
                    np_row(ui, "", lw, th, |ui| {
                        if ui.small_button("Повторить").clicked() {
                            d.versions.remove(&kind);
                        }
                    });
                }
                np_row(ui, if d.plugin { "Plugin ID:" } else { "Mod ID:" }, lw, th, |ui| {
                    if ui.add(egui::TextEdit::singleline(&mut d.mod_id).desired_width(220.0).margin(egui::vec2(8.0, 5.0))).changed() {
                        d.mod_id_edited = true;
                    }
                });
                np_row(ui, "Group:", lw, th, |ui| {
                    ui.add(egui::TextEdit::singleline(&mut d.group).desired_width(220.0).margin(egui::vec2(8.0, 5.0)));
                });
                let tmp = NewProject { kind, build: JavaBuild::Gradle, name: d.name.clone(), location: d.location.clone(), group: d.group.clone(), mod_id: d.mod_id.clone(), mc_version: d.mc_version.clone(), git: false, sample: true, java: 21 };
                hint_row(ui, lw, &format!("Пакет: {}   Класс: {}", tmp.package(), newproject::pascal(&d.name)), th);
                let need = (!d.mc_version.is_empty()).then(|| newproject::java_for_mc(&d.mc_version));
                // Нужный JDK выбирается сам, если пользователь не выбрал другой подходящий.
                if let Some(n) = need {
                    let cur = d.jdk.as_deref().and_then(ferrite_core::jdk::read_jdk).map(|j| j.major);
                    if cur != Some(n) {
                        if let Some(j) = d.jdks.iter().find(|j| j.major == n) {
                            d.jdk = Some(j.home.clone());
                        }
                    }
                }
                np_row(ui, "JDK:", lw, th, |ui| jdk_combo(ui, d, th, need));
                if let Some(n) = need {
                    let have = d.jdks.iter().any(|j| j.major == n);
                    let text = if have { format!("Minecraft {} требует Java {n}", d.mc_version) } else { format!("Minecraft {} требует Java {n} — такой JDK не найден. Установите JDK {n} (Gradle может скачать его сам через toolchain).", d.mc_version) };
                    hint_row(ui, lw, &text, th);
                }
                np_row(ui, "", lw, th, |ui| {
                    ui.checkbox(&mut d.auto_build, "Сразу собрать (Gradle скачает Minecraft и библиотеки)");
                });
            }
        }
    }

    fn np_progress(&self, ui: &mut Ui, d: &NewProjectDialog, th: &Theme) {
        ui.label(RichText::new(format!("Создаю «{}»", d.name.trim())).font(theme::semibold(14.0)).color(th.fg));
        for l in &d.log {
            ui.label(RichText::new(l).color(th.info_fg));
        }
        if d.creating.is_some() {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(14.0));
                ui.label(RichText::new("Подождите…").color(th.info_fg));
            });
        }
        if let Some(e) = &d.error {
            ui.label(RichText::new(e).color(th.error));
        }
    }

    fn np_start(&mut self, d: &mut NewProjectDialog, ctx: &egui::Context) {
        let jdk_major = d.jdk.as_deref().and_then(ferrite_core::jdk::read_jdk).map(|j| j.major).unwrap_or(21);
        let p = NewProject {
            kind: d.kind(),
            build: d.build,
            name: d.name.trim().to_string(),
            location: d.location.clone(),
            group: d.group.clone(),
            mod_id: if d.mod_id.trim().is_empty() { d.name.clone() } else { d.mod_id.clone() },
            mc_version: d.mc_version.clone(),
            git: d.git,
            sample: d.sample,
            java: jdk_major,
        };
        let (tx, rx) = channel();
        let c = ctx.clone();
        std::thread::spawn(move || {
            let t2 = tx.clone();
            let c2 = c.clone();
            let r = newproject::create(&p, &mut |l| {
                let _ = t2.send(CreateMsg::Log(l));
                c2.request_repaint();
            });
            let _ = tx.send(CreateMsg::Done(r));
            c.request_repaint();
        });
        d.log.clear();
        d.error = None;
        d.creating = Some(rx);
    }

    /// Проект создан: открыть, назначить JDK, открыть главный файл, при желании — собрать.
    fn finish_new_project(&mut self, d: &NewProjectDialog, dir: PathBuf, ctx: &egui::Context) {
        self.open_project(dir.clone());
        if let Some(jdk) = d.jdk.clone() {
            let mut s = self.proj.clone();
            s.sdk = Some(jdk.clone());
            if !self.cfg.jdks.contains(&jdk) {
                self.cfg.jdks.push(jdk);
                self.cfg.save();
            }
            if let Some(root) = self.root.clone() {
                if s.save(&root).is_ok() {
                    self.proj = s;
                    ferrite_core::settings::apply(&root, &self.proj);
                }
            }
        }
        // Открыть главный класс.
        let mut main: Option<PathBuf> = None;
        walk_files(&dir, &["java"], &mut |p| {
            let ok = std::fs::read_to_string(p).is_ok_and(|s| s.contains("void main") || s.contains("ModInitializer") || s.contains("@Mod(") || s.contains("extends JavaPlugin"));
            if ok {
                main = Some(p.to_path_buf());
            }
            main.is_none()
        });
        if let Some(m) = main {
            self.open_file(&m);
        }
        self.toast(format!("Проект «{}» создан", d.name.trim()), crate::fx::ToastKind::Success);
        if d.section == Section::Minecraft && d.auto_build && self.build_sys != BuildSystem::Plain {
            self.show_build_tool = true;
            self.run_build_task(ctx, "build");
        }
    }
}

fn group_title(ui: &mut Ui, text: &str, th: &Theme) {
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        ui.label(RichText::new(text).color(th.info_fg));
    });
    ui.add_space(4.0);
}

fn section_item(ui: &mut Ui, icon: &str, text: &str, selected: bool, width: f32, th: &Theme) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 26.0), Sense::click());
    let bg = Rect::from_min_max(egui::pos2(rect.left() + 6.0, rect.top() + 1.0), egui::pos2(rect.right() - 6.0, rect.bottom() - 1.0));
    if selected {
        ui.painter().rect_filled(bg, 4.0_f32, th.sel_bg);
    } else if resp.hovered() {
        ui.painter().rect_filled(bg, 4.0_f32, th.list_hover_bg);
    }
    icons::paint(ui, icon, Rect::from_min_size(egui::pos2(rect.left() + 12.0, rect.top()), egui::vec2(16.0, 26.0)), 16.0);
    ui.painter().text(egui::pos2(rect.left() + 36.0, rect.center().y), Align2::LEFT_CENTER, text, egui::FontId::proportional(13.0), th.fg);
    resp
}

fn np_row(ui: &mut Ui, label: &str, lw: f32, th: &Theme, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (r, _) = ui.allocate_exact_size(egui::vec2(lw, 28.0), Sense::hover());
        ui.painter().text(egui::pos2(r.left(), r.center().y), Align2::LEFT_CENTER, label, egui::FontId::proportional(13.0), th.fg);
        add(ui);
    });
}

fn hint_row(ui: &mut Ui, lw: f32, text: &str, th: &Theme) {
    ui.horizontal(|ui| {
        ui.add_space(lw + 6.0);
        ui.add(egui::Label::new(RichText::new(text).color(th.info_fg).size(12.0)).wrap());
    });
}

fn segment(ui: &mut Ui, text: &str, selected: bool, th: &Theme) -> egui::Response {
    let font = egui::FontId::proportional(13.0);
    let tw = ui.fonts(|f| f.layout_no_wrap(text.to_string(), font.clone(), th.fg).size().x);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(tw + 28.0, 28.0), Sense::click());
    if selected {
        ui.painter().rect_filled(rect, 6.0_f32, th.pressed_bg);
        ui.painter().rect_stroke(rect.shrink(0.5), 6.0_f32, Stroke::new(1.0_f32, th.button_border));
    } else {
        ui.painter().rect_stroke(rect.shrink(0.5), 6.0_f32, Stroke::new(1.0_f32, th.popup_border));
        if resp.hovered() {
            ui.painter().rect_filled(rect, 6.0_f32, th.hover_bg);
        }
    }
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, font, th.fg);
    resp
}

fn jdk_combo(ui: &mut Ui, d: &mut NewProjectDialog, th: &Theme, need: Option<u32>) {
    let cur = d.jdk.as_deref().and_then(ferrite_core::jdk::read_jdk);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(380.0, 30.0), Sense::click());
    let pid = Id::new("np-jdk");
    ui.painter().rect_filled(rect, 6.0_f32, th.field_bg);
    ui.painter().rect_stroke(rect.shrink(0.5), 6.0_f32, Stroke::new(1.0_f32, if resp.hovered() { th.info_fg } else { th.button_border }));
    icons::paint(ui, "nodes_jdk", Rect::from_min_size(egui::pos2(rect.left() + 8.0, rect.top()), egui::vec2(16.0, 30.0)), 16.0);
    match &cur {
        Some(j) => {
            let r = ui.painter().text(egui::pos2(rect.left() + 30.0, rect.center().y), Align2::LEFT_CENTER, j.short_name(), theme::semibold(13.0), th.fg);
            ui.painter().text(egui::pos2(r.right() + 6.0, rect.center().y), Align2::LEFT_CENTER, j.description(), egui::FontId::proportional(13.0), th.info_fg);
            if need.is_some_and(|n| n != j.major) {
                ui.painter().text(egui::pos2(rect.right() - 30.0, rect.center().y), Align2::RIGHT_CENTER, "!", theme::semibold(13.0), th.warning);
            }
        }
        None => {
            ui.painter().text(egui::pos2(rect.left() + 30.0, rect.center().y), Align2::LEFT_CENTER, "<No SDK>", egui::FontId::proportional(13.0), th.info_fg);
        }
    }
    icons::image("general_chevronDown", 16.0).tint(th.fg).paint_at(ui, Rect::from_center_size(egui::pos2(rect.right() - 14.0, rect.center().y), Vec2::splat(16.0)));
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(pid));
    }
    let jdks = d.jdks.clone();
    egui::popup_below_widget(ui, pid, &resp, PopupCloseBehavior::CloseOnClick, |ui| {
        ui.set_min_width(368.0);
        for j in &jdks {
            let label = RichText::new(format!("{}   {}", j.short_name(), j.description())).color(if need.is_some_and(|n| n == j.major) { th.run_green } else { th.fg });
            if ui.selectable_label(d.jdk.as_deref() == Some(j.home.as_path()), label).clicked() {
                d.jdk = Some(j.home.clone());
            }
        }
        if jdks.is_empty() {
            ui.label(RichText::new("JDK не найдены").color(th.info_fg));
        }
    });
    let _ = Color32::TRANSPARENT;
}

fn advanced(ui: &mut Ui, d: &mut NewProjectDialog, lw: f32, th: &Theme) {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), Sense::click());
    icons::paint(ui, if d.advanced { "general_chevronDown" } else { "general_chevronRight" }, Rect::from_min_size(rect.min, egui::vec2(16.0, 24.0)), 16.0);
    let r = ui.painter().text(egui::pos2(rect.left() + 20.0, rect.center().y), Align2::LEFT_CENTER, "Advanced Settings", egui::FontId::proportional(13.0), th.fg);
    ui.painter().hline(r.right() + 8.0..=rect.right(), rect.center().y, Stroke::new(1.0_f32, th.popup_border));
    if resp.clicked() {
        d.advanced = !d.advanced;
    }
    if d.advanced {
        np_row(ui, "GroupId:", lw, th, |ui| {
            ui.add(egui::TextEdit::singleline(&mut d.group).desired_width(240.0).margin(egui::vec2(8.0, 5.0)));
        });
    }
}
