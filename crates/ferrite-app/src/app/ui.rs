//! Интерфейс в раскладке IntelliJ IDEA New UI («Islands», 2025.3):
//! объединённый с тулбаром заголовок окна, полосы инструментов слева/справа,
//! скруглённые «острова» для окон инструментов и редактора, строка состояния с навигацией.
//! Цвета и размеры берутся из настоящей темы IntelliJ (см. `ijtheme.rs`).

use super::*;
use eframe::egui::{
    Align, Align2, Color32, CursorIcon, Frame, Id, Layout, Margin, PointerButton, PopupCloseBehavior, Rect, Response,
    RichText, Sense, Stroke, Ui, Vec2, ViewportCommand,
};
use ferrite_core::check::Severity;
use ferrite_core::completion;

use crate::fx;
use crate::icons;
use crate::theme::Theme;
use crate::tree::{TreeAction, TreeState};

const TOOLBAR_H: f32 = 40.0;
const STATUS_H: f32 = 30.0;
const STRIPE_W: f32 = 40.0;

/// Команды для Search Everywhere → вкладка Actions.
#[derive(Clone, Copy)]
enum Action {
    Run,
    Build,
    Stop,
    OpenFolder,
    FindInFiles,
    Settings,
    ToggleTheme,
    Problems,
    SaveAll,
}

const ACTIONS: &[(&str, &str, &str, Action)] = &[
    ("Run", "Shift+F10", "run_run", Action::Run),
    ("Build Project", "Ctrl+F9", "build_build", Action::Build),
    ("Stop", "Ctrl+F2", "run_stop", Action::Stop),
    ("Open…", "Ctrl+O", "nodes_folder", Action::OpenFolder),
    ("Find in Files…", "Ctrl+Shift+F", "general_search", Action::FindInFiles),
    ("Settings…", "Ctrl+Alt+S", "general_settings", Action::Settings),
    ("Switch Theme (Dark/Light)", "", "general_settings", Action::ToggleTheme),
    ("Problems", "Alt+6", "toolwindows_problems", Action::Problems),
    ("Save All", "Ctrl+S", "general_settings", Action::SaveAll),
];

impl eframe::App for FerriteApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.pump_events();
        // Для проверки снимками: FERRITE_OPEN=structure[:страница] | run-anything — открыть окно при старте.
        static OPENED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if self.root.is_some() && !OPENED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            if let Ok(v) = std::env::var("FERRITE_OPEN") {
                let (what, page) = v.split_once(':').unwrap_or((v.as_str(), "0"));
                match what {
                    "structure" => {
                        self.open_project_structure();
                        if let Some(ps) = self.ps.as_mut() {
                            ps.page = page.parse().unwrap_or(0);
                        }
                    }
                    "run-anything" => self.open_run_anything(),
                    "agent" => {
                        self.show_agent = true;
                        if !page.is_empty() && page != "0" {
                            self.agent_send(page.to_string());
                        }
                    }
                    "build" => self.toggle_build_tool(),
                    "newproject" => self.open_new_project(page == "mc"),
                    "run" => self.launch(ctx, true),
                    "gear" => ctx.memory_mut(|m| m.open_popup(Id::new("gear-menu"))),
                    _ => {}
                }
            }
        }
        self.shortcuts(ctx);
        if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::ALT, Key::S))) {
            self.settings_open = true;
        }
        self.schedule_check(ctx);
        // Какая область активна (по последнему клику) — для подсветки кнопок полосы, как в IntelliJ.
        if let Some(p) = ctx.input(|i| i.pointer.primary_pressed().then(|| i.pointer.interact_pos()).flatten()) {
            self.focus_area = if self.left.is_some() && self.left_rect.contains(p) {
                1
            } else if self.show_bottom && self.bottom_rect.contains(p) {
                2
            } else if p.y > 40.0 && p.x > 40.0 {
                0
            } else {
                self.focus_area
            };
        }

        // Автосохранение при потере фокуса окна и при закрытии — как в IntelliJ.
        let focused = ctx.input(|i| i.focused);
        if self.was_focused && !focused {
            self.save_all();
        }
        self.was_focused = focused;
        if ctx.input(|i| i.viewport().close_requested()) {
            self.save_all();
            self.stop();
        }
        // Журнал уведомлений (панель Notifications).
        if self.status != self.last_status {
            if !self.status.is_empty() {
                self.notifications.push(self.status.clone());
                if self.notifications.len() > 200 {
                    self.notifications.remove(0);
                }
            }
            self.last_status = self.status.clone();
        }

        let th = theme::current();
        self.title_bar(ctx, &th);
        self.status_bar(ctx, &th);
        if self.root.is_none() {
            self.welcome(ctx, &th);
        } else {
            self.stripes(ctx, &th);
            self.notifications_panel(ctx, &th);
            self.agent_panel(ctx, &th);
            self.build_tool_panel(ctx, &th);
            self.bottom_tool(ctx, &th);
            self.left_tool(ctx, &th);
            self.editor_island(ctx, &th);
        }
        self.search_popup(ctx, &th);
        self.settings_window(ctx, &th);
        self.project_structure(ctx, &th);
        self.new_project_window(ctx, &th);
        self.run_anything_popup(ctx, &th);
        self.dialogs(ctx, &th);
        self.toasts_overlay(ctx, &th);
        self.splash(ctx, &th);
        resize_handles(ctx);
    }
}

// ---------------------------------------------------------------------------
// Общие элементы
// ---------------------------------------------------------------------------

fn outer(th: &Theme) -> Frame {
    let g = th.island_gap / 2.0;
    Frame::none().fill(th.main_bg).inner_margin(Margin::same(g))
}

fn island(th: &Theme, fill: Color32) -> Frame {
    // Как в IntelliJ Islands: плоские скруглённые "острова" без тени.
    Frame::none().fill(fill).rounding(th.island_radius)
}

/// Плоская кнопка-иконка (ActionButton IntelliJ): подсветка при наведении/нажатии.
pub(super) fn icon_button(ui: &mut Ui, icon: &str, size: f32, icon_px: f32, selected: bool, enabled: bool, th: &Theme) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), if enabled { Sense::click() } else { Sense::hover() });
    let ctx = ui.ctx().clone();
    let r = rect.shrink(2.0);
    // Выбранное состояние: сплошная синяя подложка (ToolWindow.Button.selectedBackground), как в IntelliJ.
    let sel_t = ctx.animate_bool_with_time(resp.id.with("sel"), selected, 0.12);
    if sel_t > 0.0 {
        ui.painter().rect_filled(r, 7.0_f32, th.stripe_sel_bg.gamma_multiply(sel_t));
    }
    let hov = fx::hover_t(&ctx, resp.id, enabled && resp.hovered() && !selected);
    if hov > 0.0 {
        let c = if resp.is_pointer_button_down_on() { th.pressed_bg } else { th.hover_bg };
        ui.painter().rect_filled(r, 7.0_f32, c.gamma_multiply(hov));
    }
    let px = icon_px;
    let mut img = icons::image(icon, icon_px);
    if !enabled {
        img = img.tint(Color32::from_white_alpha(70));
    } else if sel_t > 0.5 {
        img = img.tint(th.stripe_sel_fg);
    }
    img.paint_at(ui, Rect::from_center_size(rect.center(), Vec2::splat(px)));
    resp
}

/// Кнопка на полосе окон инструментов (30×30 в полосе 40 px), как в IntelliJ:
/// выбранная и активная — синяя (акцент), выбранная, но неактивная — серая.
fn stripe_button(ui: &mut Ui, icon: &str, selected: bool, active: bool, th: &Theme) -> Response {
    if selected && active {
        return icon_button(ui, icon, 36.0, 20.0, true, true, th);
    }
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
    let r = rect.shrink(3.0);
    if selected {
        ui.painter().rect_filled(r, 7.0_f32, th.hover_bg);
    } else {
        let hov = fx::hover_t(ui.ctx(), resp.id, resp.hovered());
        if hov > 0.0 {
            ui.painter().rect_filled(r, 7.0_f32, th.hover_bg.gamma_multiply(hov));
        }
    }
    icons::image(icon, 20.0).paint_at(ui, Rect::from_center_size(rect.center(), Vec2::splat(20.0)));
    resp
}

/// Кнопка-выпадашка тулбара: [иконка] текст [▾].
fn dropdown_widget(ui: &mut Ui, icon: Option<&str>, prefix: Option<(String, Color32)>, text: &str, th: &Theme) -> Response {
    let font = egui::FontId::proportional(13.0);
    let tw = ui.fonts(|f| f.layout_no_wrap(text.to_string(), font.clone(), th.fg).size().x);
    let lead = if icon.is_some() || prefix.is_some() { 26.0 } else { 0.0 };
    let w = 10.0 + lead + tw + 6.0 + 16.0 + 6.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 30.0), Sense::click());
    let hov = fx::hover_t(ui.ctx(), resp.id, resp.hovered());
    if hov > 0.0 {
        let c = if resp.is_pointer_button_down_on() { th.pressed_bg } else { th.hover_bg };
        ui.painter().rect_filled(rect, 7.0_f32, c.gamma_multiply(hov));
    }
    let mut x = rect.left() + 10.0;
    if let Some((initials, color)) = prefix {
        let r = Rect::from_min_size(egui::pos2(x, rect.center().y - 10.0), Vec2::splat(20.0));
        let (a, b) = gradient_pair(color);
        fx::gradient_rect(ui.painter(), r, 5.0, a, b, 45.0);
        ui.painter().text(r.center(), Align2::CENTER_CENTER, initials, theme::semibold(10.0), Color32::WHITE);
        x += 26.0;
    } else if let Some(i) = icon {
        icons::paint(ui, i, Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(16.0, rect.height())), 16.0);
        x += 26.0;
    }
    ui.painter().text(egui::pos2(x, rect.center().y), Align2::LEFT_CENTER, text, font, th.fg);
    // Шеврон светлый, как текст (в IntelliJ он не приглушён).
    icons::image("general_chevronDown", 16.0).tint(th.fg).paint_at(ui, Rect::from_center_size(egui::pos2(rect.right() - 14.0, rect.center().y), Vec2::splat(16.0)));
    resp
}

/// Цвет "аватара" проекта по имени (как цветные квадраты проектов в IntelliJ).
fn project_color(name: &str) -> Color32 {
    const C: [(u8, u8, u8); 8] = [
        (0x36, 0x7D, 0xE0),
        (0xC8, 0x5A, 0x3A),
        (0x8E, 0x5B, 0xD8),
        (0x2E, 0x9E, 0x86),
        (0xC2, 0x8A, 0x1F),
        (0xD0, 0x4B, 0x7E),
        (0x4F, 0x9A, 0x3C),
        (0x5B, 0x6B, 0xD6),
    ];
    let h = name.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    let (r, g, b) = C[(h % 8) as usize];
    Color32::from_rgb(r, g, b)
}

/// Пара цветов для градиента: исходный и сдвинутый по оттенку, чуть светлее.
fn gradient_pair(c: Color32) -> (Color32, Color32) {
    let mut h = egui::ecolor::Hsva::from(c);
    h.h = (h.h + 0.09).fract();
    h.v = (h.v * 1.12).min(1.0);
    (c, Color32::from(h))
}

/// Буква-аватар проекта: как в IntelliJ — первая буква имени.
fn initials(name: &str) -> String {
    name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into())
}

/// Логотип Ferrite (собственный, не JetBrains): скруглённый квадрат "Fe".
fn logo(ui: &mut Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter();
    // Градиент "раскалённого металла": оранжевый → малиновый.
    fx::gradient_rect(p, rect, size * 0.24, Color32::from_rgb(0xF2, 0x8C, 0x28), Color32::from_rgb(0xD9, 0x3A, 0x6B), 50.0);
    p.rect_filled(
        Rect::from_min_max(egui::pos2(rect.left() + size * 0.18, rect.bottom() - size * 0.24), egui::pos2(rect.left() + size * 0.55, rect.bottom() - size * 0.16)),
        1.0,
        Color32::WHITE,
    );
    p.text(egui::pos2(rect.left() + size * 0.16, rect.top() + size * 0.10), Align2::LEFT_TOP, "Fe", theme::semibold(size * 0.48), Color32::WHITE);
}

/// Главная кнопка (Button.default): сплошной акцент, скругление 8, высота 28, как в IntelliJ.
pub(super) fn primary_button(ui: &mut Ui, text: &str, th: &Theme) -> Response {
    let font = egui::FontId::proportional(13.0);
    let tw = ui.fonts(|f| f.layout_no_wrap(text.to_string(), font.clone(), th.fg).size().x);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2((tw + 28.0).max(72.0), 28.0), Sense::click());
    let mut c = th.stripe_sel_bg;
    if resp.is_pointer_button_down_on() {
        c = fx::lerp(c, Color32::BLACK, 0.12);
    } else if resp.hovered() {
        c = fx::lerp(c, Color32::WHITE, 0.08);
    }
    ui.painter().rect_filled(rect, 8.0_f32, c);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, font, Color32::WHITE);
    resp
}

/// Обычная кнопка (Button): прозрачная, рамка control-border, скругление 8, 72×28.
pub(super) fn secondary_button(ui: &mut Ui, text: &str, th: &Theme) -> Response {
    let font = egui::FontId::proportional(13.0);
    let tw = ui.fonts(|f| f.layout_no_wrap(text.to_string(), font.clone(), th.fg).size().x);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2((tw + 28.0).max(72.0), 28.0), Sense::click());
    if resp.is_pointer_button_down_on() {
        ui.painter().rect_filled(rect, 8.0_f32, th.pressed_bg);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 8.0_f32, th.hover_bg);
    }
    ui.painter().rect_stroke(rect.shrink(0.5), 8.0_f32, Stroke::new(1.0_f32, th.button_border));
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, font, th.fg);
    resp
}

/// Заголовок окна инструмента (высота 36): название слева, кнопки справа.
/// Заголовок окна инструмента (36 px): "Название ˅" обычным шрифтом; кнопки действий — только при наведении
/// или когда окно активно (как в IntelliJ New UI).
pub(super) fn tool_header(ui: &mut Ui, title: &str, th: &Theme, right: impl FnOnce(&mut Ui)) {
    let show_actions = ui.ui_contains_pointer();
    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 36.0), Layout::left_to_right(Align::Center), |ui| {
        ui.add_space(12.0);
        ui.label(RichText::new(title).font(theme::semibold(13.0)).color(th.fg));
        let (r, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
        icons::image("general_chevronDown", 12.0).tint(th.fg).paint_at(ui, Rect::from_center_size(r.center(), Vec2::splat(12.0)));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(6.0);
            if show_actions {
                right(ui);
            }
        });
    });
}

/// Кнопки окна Windows, нарисованные вручную (окно без системной рамки, как в IntelliJ).
fn window_buttons(ui: &mut Ui, ctx: &egui::Context, th: &Theme, maximized: bool) {
    let size = egui::vec2(46.0, TOOLBAR_H);
    let fg = th.fg;
    // Справа налево: закрыть, развернуть, свернуть.
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, 0.0_f32, Color32::from_rgb(0xC4, 0x2B, 0x1C));
    }
    let c = r.center();
    let s = 5.0;
    let col = if resp.hovered() { Color32::WHITE } else { fg };
    ui.painter().line_segment([c + egui::vec2(-s, -s), c + egui::vec2(s, s)], Stroke::new(1.0_f32, col));
    ui.painter().line_segment([c + egui::vec2(-s, s), c + egui::vec2(s, -s)], Stroke::new(1.0_f32, col));
    if resp.clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, 0.0_f32, th.hover_bg);
    }
    let c = r.center();
    if maximized {
        ui.painter().rect_stroke(Rect::from_center_size(c + egui::vec2(-1.5, 1.5), Vec2::splat(8.0)), 1.0_f32, Stroke::new(1.0_f32, fg));
        ui.painter().line_segment([c + egui::vec2(-3.5, -4.5), c + egui::vec2(5.5, -4.5)], Stroke::new(1.0_f32, fg));
        ui.painter().line_segment([c + egui::vec2(5.5, -4.5), c + egui::vec2(5.5, 3.5)], Stroke::new(1.0_f32, fg));
    } else {
        ui.painter().rect_stroke(Rect::from_center_size(c, Vec2::splat(10.0)), 1.0_f32, Stroke::new(1.0_f32, fg));
    }
    if resp.clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    }
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, 0.0_f32, th.hover_bg);
    }
    let c = r.center();
    ui.painter().line_segment([c + egui::vec2(-5.0, 0.0), c + egui::vec2(5.0, 0.0)], Stroke::new(1.0_f32, fg));
    if resp.clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
    }
}

/// Края окна без рамки: курсор изменения размера и начало ресайза.
fn resize_handles(ctx: &egui::Context) {
    if ctx.input(|i| i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false)) {
        return;
    }
    let Some(p) = ctx.input(|i| i.pointer.hover_pos()) else { return };
    let r = ctx.screen_rect();
    let m = 5.0;
    let (l, rt, t, b) = (p.x - r.left() < m, r.right() - p.x < m, p.y - r.top() < m, r.bottom() - p.y < m);
    use egui::viewport::ResizeDirection as D;
    let dir = match (l, rt, t, b) {
        (true, _, true, _) => Some((D::NorthWest, CursorIcon::ResizeNorthWest)),
        (_, true, true, _) => Some((D::NorthEast, CursorIcon::ResizeNorthEast)),
        (true, _, _, true) => Some((D::SouthWest, CursorIcon::ResizeSouthWest)),
        (_, true, _, true) => Some((D::SouthEast, CursorIcon::ResizeSouthEast)),
        (true, ..) => Some((D::West, CursorIcon::ResizeWest)),
        (_, true, ..) => Some((D::East, CursorIcon::ResizeEast)),
        (_, _, true, _) => Some((D::North, CursorIcon::ResizeNorth)),
        (_, _, _, true) => Some((D::South, CursorIcon::ResizeSouth)),
        _ => None,
    };
    if let Some((d, cur)) = dir {
        ctx.set_cursor_icon(cur);
        // Только для окна в фокусе: клик, "активирующий" окно, не должен начинать ресайз.
        if ctx.input(|i| i.focused && i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(d));
        }
    }
}

// ---------------------------------------------------------------------------
// Окно
// ---------------------------------------------------------------------------

impl FerriteApp {
    pub(super) fn toggle_left(&mut self, t: LeftTool) {
        self.left = if self.left == Some(t) { None } else { Some(t) };
        if self.left.is_some() {
            self.focus_area = 1;
        }
    }

    fn toggle_bottom(&mut self, t: BottomTab) {
        if self.show_bottom && self.bottom == t {
            self.show_bottom = false;
        } else {
            self.bottom = t;
            self.show_bottom = true;
            self.focus_area = 2;
        }
    }

    pub(super) fn open_search(&mut self) {
        let mut files = Vec::new();
        if let Some(root) = &self.root {
            walk_files(root, &[], &mut |p| {
                files.push(p.to_path_buf());
                files.len() < 50_000
            });
        }
        self.search = Some(SearchEverywhere { query: String::new(), files, selected: 0, focus: true, born: self.ctx.input(|i| i.time) });
    }

    fn run_action(&mut self, ctx: &egui::Context, a: Action) {
        match a {
            Action::Run => self.launch(ctx, true),
            Action::Build => self.launch(ctx, false),
            Action::Stop => self.stop(),
            Action::OpenFolder => self.pick_project(),
            Action::FindInFiles => {
                self.bottom = BottomTab::Find;
                self.show_bottom = true;
                self.find.focus = true;
            }
            Action::Settings => self.settings_open = true,
            Action::ToggleTheme => {
                self.cfg.dark = !self.cfg.dark;
                theme::apply(ctx, self.cfg.dark, self.cfg.font_size);
                self.cfg.save();
            }
            Action::Problems => self.toggle_bottom(BottomTab::Problems),
            Action::SaveAll => self.save_all(),
        }
    }

    fn title_bar(&mut self, ctx: &egui::Context, th: &Theme) {
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        egui::TopBottomPanel::top("titlebar")
            .exact_height(TOOLBAR_H)
            .show_separator_line(false)
            .frame(Frame::none().fill(th.toolbar_bg))
            .show(ctx, |ui| {
                // Перетаскивание окна за пустое место тулбара (кнопки поверх имеют приоритет).
                let drag = ui.interact(ui.max_rect(), Id::new("title-drag"), Sense::click_and_drag());
                if drag.drag_started_by(PointerButton::Primary) {
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                }
                if drag.double_clicked() {
                    ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
                }
                let bar = ui.max_rect();
                // "Проектный" градиент тулбара (MainToolbarGradient в теме Islands): мягкое свечение
                // цвета проекта слева + отблеск акцента справа.
                {
                    let painter = ui.painter_at(bar);
                    let name = self.root.as_ref().and_then(|r| r.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Ferrite".into());
                    let k = if th.dark { 0.55 } else { 0.35 };
                    fx::radial_glow(&painter, egui::pos2(bar.left() + 140.0, bar.top()), egui::vec2(420.0, 110.0), project_color(&name).gamma_multiply(k));
                    fx::radial_glow(&painter, egui::pos2(bar.right() - 360.0, bar.bottom()), egui::vec2(360.0, 70.0), th.accent2.gamma_multiply(k * 0.35));
                }
                // Индикатор фоновой работы: бегущая градиентная полоска по нижнему краю тулбара.
                let running = self.job.as_ref().is_some_and(|j| j.is_running());
                if running || self.check_running {
                    let line = Rect::from_min_max(egui::pos2(bar.left(), bar.bottom() - 2.0), bar.max);
                    fx::progress_line(ui.painter(), line, if running { th.run_green } else { th.accent }, ctx.input(|i| i.time));
                    ctx.request_repaint();
                }
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    ui.add_space(12.0);
                    logo(ui, 18.0);
                    ui.add_space(6.0);
                    if icon_button(ui, "general_menu", 36.0, 20.0, self.menu_open, true, th).on_hover_text("Главное меню").clicked() {
                        self.menu_open = !self.menu_open;
                    }
                    if self.menu_open {
                        self.main_menu(ui, ctx, th);
                    }
                    ui.add_space(4.0);
                    if self.root.is_some() {
                        self.project_widget(ui, th);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        window_buttons(ui, ctx, th, maximized);
                        ui.add_space(8.0);
                        let gear_open = ui.memory(|m| m.is_popup_open(Id::new("gear-menu")));
                        let gear = icon_button(ui, "general_settings", 40.0, 20.0, gear_open, true, th).on_hover_text("IDE and Project Settings");
                        self.gear_menu(ui, ctx, &gear);
                        if icon_button(ui, "general_search", 40.0, 20.0, false, true, th).on_hover_text("Search Everywhere  Double Shift").clicked() {
                            self.open_search();
                        }
                        if self.root.is_some() {
                            ui.add_space(12.0);
                            let running = self.job.as_ref().is_some_and(|j| j.is_running());
                            // Как в IntelliJ: [Current File ˅] [▶] [■ только во время запуска] [⋮].
                            let more = icon_button(ui, "general_moreVertical", 34.0, 20.0, false, true, th).on_hover_text("Ещё действия");
                            let more_id = Id::new("run-more-popup");
                            if more.clicked() {
                                ui.memory_mut(|m| m.toggle_popup(more_id));
                            }
                            egui::popup_below_widget(ui, more_id, &more, PopupCloseBehavior::CloseOnClick, |ui| {
                                ui.set_min_width(240.0);
                                if row(ui, Some("build_build"), "Собрать проект", "Ctrl+F9") {
                                    self.launch(ctx, false);
                                }
                                if row(ui, Some("run_run"), "Запустить", "Shift+F10") {
                                    self.launch(ctx, true);
                                }
                                if row(ui, Some("run_stop"), "Остановить", "Ctrl+F2") {
                                    self.stop();
                                }
                            });
                            if running && icon_button(ui, "run_stop", 34.0, 20.0, false, true, th).on_hover_text("Stop  Ctrl+F2").clicked() {
                                self.stop();
                            }
                            let run_icon = if running { "run_rerun" } else { "run_run" };
                            if running {
                                // Пульсирующее зелёное свечение под кнопкой запуска, пока программа работает.
                                let t = ctx.input(|i| i.time) as f32;
                                let pulse = 0.5 + 0.5 * (t * 3.0).sin();
                                let c = ui.cursor().right_center() - egui::vec2(17.0, 0.0);
                                fx::radial_glow(ui.painter(), c, egui::vec2(22.0, 18.0), th.run_green.gamma_multiply(0.25 + 0.25 * pulse));
                            }
                            if icon_button(ui, run_icon, 34.0, 20.0, false, true, th).on_hover_text(if running { "Rerun" } else { "Run  Shift+F10" }).clicked() {
                                if running {
                                    self.stop();
                                }
                                self.launch(ctx, true);
                            }
                            self.run_config_widget(ui, th);
                        }
                    });
                });
            });
    }

    /// Главное меню: в New UI на Windows разворачивается прямо в тулбаре по кнопке ☰.
    fn main_menu(&mut self, ui: &mut Ui, ctx: &egui::Context, th: &Theme) {
        let mut close = false;
        egui::menu::bar(ui, |ui| {
            ui.menu_button("Файл", |ui| {
                ui.set_min_width(260.0);
                if row(ui, Some("general_add"), "Новый проект…", "") {
                    self.open_new_project(false);
                    close = true;
                }
                if row(ui, Some("nodes_minecraft"), "Новый мод Minecraft…", "") {
                    self.open_new_project(true);
                    close = true;
                }
                if row(ui, Some("nodes_folder"), "Открыть…", "Ctrl+O") {
                    self.pick_project();
                    close = true;
                }
                if row(ui, Some("fileTypes_java"), "Открыть файл…", "") {
                    self.pick_file();
                    close = true;
                }
                ui.menu_button("Недавние проекты", |ui| {
                    for p in self.cfg.recent.clone() {
                        if row(ui, None, &crate::tree::pretty_path(&p), "") {
                            self.open_project(p);
                            close = true;
                        }
                    }
                });
                ui.separator();
                if row(ui, None, "Сохранить всё", "Ctrl+Shift+S") {
                    self.save_all();
                    close = true;
                }
                if row(ui, None, "Закрыть вкладку", "Ctrl+F4") {
                    self.close_tab(self.active);
                    close = true;
                }
                if row(ui, Some("general_settings"), "Настройки…", "Ctrl+Alt+S") {
                    self.settings_open = true;
                    close = true;
                }
                ui.separator();
                if row(ui, None, "Выход", "") {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            });
            ui.menu_button("Вид", |ui| {
                ui.set_min_width(260.0);
                ui.menu_button("Окна инструментов", |ui| {
                    if row(ui, Some("toolwindows_project"), "Project", "Alt+1") {
                        self.toggle_left(LeftTool::Project);
                        close = true;
                    }
                    if row(ui, Some("toolwindows_structure"), "Structure", "Alt+7") {
                        self.toggle_left(LeftTool::Structure);
                        close = true;
                    }
                    if row(ui, Some("toolwindows_run"), "Run", "Alt+4") {
                        self.toggle_bottom(BottomTab::Run);
                        close = true;
                    }
                    if row(ui, Some("toolwindows_problems"), "Problems", "Alt+6") {
                        self.toggle_bottom(BottomTab::Problems);
                        close = true;
                    }
                    if row(ui, Some("toolwindows_find"), "Find", "") {
                        self.toggle_bottom(BottomTab::Find);
                        close = true;
                    }
                });
                if row(ui, None, if th.dark { "Светлая тема" } else { "Тёмная тема" }, "") {
                    self.run_action(ctx, Action::ToggleTheme);
                    close = true;
                }
            });
            ui.menu_button("Навигация", |ui| {
                ui.set_min_width(280.0);
                if row(ui, Some("general_search"), "Search Everywhere", "Double Shift") {
                    self.open_search();
                    close = true;
                }
                if row(ui, None, "Перейти к определению", "Ctrl+B") {
                    self.goto_definition();
                    close = true;
                }
                if row(ui, Some("status_error"), "Следующая ошибка", "F2") {
                    if let Some(t) = self.tabs.get_mut(self.active) {
                        t.goto_problem(true);
                    }
                    close = true;
                }
                if row(ui, Some("toolwindows_find"), "Найти в файлах…", "Ctrl+Shift+F") {
                    self.run_action(ctx, Action::FindInFiles);
                    close = true;
                }
            });
            ui.menu_button("Сборка", |ui| {
                ui.set_min_width(240.0);
                if row(ui, Some("build_build"), "Собрать проект", "Ctrl+F9") {
                    self.launch(ctx, false);
                    close = true;
                }
            });
            ui.menu_button("Запуск", |ui| {
                ui.set_min_width(240.0);
                if row(ui, Some("run_run"), "Run", "Shift+F10") {
                    self.launch(ctx, true);
                    close = true;
                }
                if row(ui, Some("run_stop"), "Stop", "Ctrl+F2") {
                    self.stop();
                    close = true;
                }
            });
        });
        if close {
            self.menu_open = false;
            ui.close_menu();
        }
    }

    fn project_widget(&mut self, ui: &mut Ui, th: &Theme) {
        let Some(root) = self.root.clone() else { return };
        let name = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let resp = dropdown_widget(ui, None, Some((initials(&name), project_color(&name))), &name, th);
        let id = Id::new("project-popup");
        if resp.clicked() {
            ui.memory_mut(|m| m.toggle_popup(id));
        }
        egui::popup_below_widget(ui, id, &resp, PopupCloseBehavior::CloseOnClick, |ui| {
            ui.set_min_width(320.0);
            ui.label(RichText::new("Недавние проекты").color(th.info_fg).small());
            for p in self.cfg.recent.clone() {
                let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if project_row(ui, &n, &crate::tree::pretty_path(&p), th).clicked() {
                    self.open_project(p);
                }
            }
            ui.separator();
            if row(ui, Some("nodes_folder"), "Открыть…", "Ctrl+O") {
                self.pick_project();
            }
            if row(ui, None, "Закрыть проект", "") {
                self.save_all();
                self.tabs.clear();
                self.root = None;
                self.tree = None;
            }
        });
    }

    fn run_config_widget(&mut self, ui: &mut Ui, th: &Theme) {
        let label = self
            .last_main
            .as_deref()
            .map(|m| m.rsplit('.').next().unwrap_or(m).to_string())
            .unwrap_or_else(|| "Current File".into());
        // "Current File" — без иконки, как в IntelliJ; у выбранной конфигурации — иконка класса.
        let icon = self.last_main.is_some().then_some("nodes_class");
        let resp = dropdown_widget(ui, icon, None, &label, th);
        let id = Id::new("runconfig-popup");
        if resp.clicked() {
            if self.main_classes.is_none() {
                self.main_classes = Some(self.scan_main_classes());
            }
            ui.memory_mut(|m| m.toggle_popup(id));
        }
        egui::popup_below_widget(ui, id, &resp, PopupCloseBehavior::CloseOnClick, |ui| {
            ui.set_min_width(260.0);
            ui.label(RichText::new("Конфигурации запуска").color(th.info_fg).small());
            if row(ui, Some("fileTypes_java"), "Current File", "") {
                self.last_main = None;
            }
            for m in self.main_classes.clone().unwrap_or_default() {
                if row(ui, Some("nodes_class"), &m, "") {
                    self.last_main = Some(m);
                }
            }
        });
    }

    pub(super) fn scan_main_classes(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(root) = &self.root {
            walk_files(&self.proj.sources.first().map(|p| root.join(p)).unwrap_or_else(|| source_root(root)), &["java"], &mut |p| {
                if let Ok(src) = std::fs::read_to_string(p) {
                    if src.contains("void main") {
                        let o = outline(&src);
                        if o.has_main {
                            if let Some(f) = o.main_type_fqn() {
                                out.push(f);
                            }
                        }
                    }
                }
                out.len() < 200
            });
        }
        out.sort();
        out
    }

    fn status_bar(&mut self, ctx: &egui::Context, th: &Theme) {
        let now = ctx.input(|i| i.time);
        if now - self.mem.0 > 2.0 {
            self.mem = (now, crate::sysinfo::rss_bytes().map(|b| format!("{:.0} MB", b as f64 / 1048576.0)).unwrap_or_default());
            ctx.request_repaint_after(std::time::Duration::from_secs(2));
        }
        egui::TopBottomPanel::bottom("statusbar")
            .exact_height(STATUS_H)
            .show_separator_line(false)
            .frame(Frame::none().fill(th.status_bg).inner_margin(Margin::symmetric(8.0, 0.0)))
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    self.nav_bar(ui, th);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        status_widget(ui, &self.mem.1, th).on_hover_text("Память процесса Ferrite");
                        if let Some(t) = self.tabs.get(self.active) {
                            status_widget(ui, "4 spaces", th);
                            status_widget(ui, "UTF-8", th);
                            status_widget(ui, "LF", th);
                            status_widget(ui, &format!("{}:{}", t.line_col.0, t.line_col.1), th);
                        }
                        let running = self.job.as_ref().is_some_and(|j| j.is_running());
                        if running || self.check_running {
                            ui.add_space(8.0);
                            ui.label(RichText::new(if running { "Выполняется…" } else { "Анализ…" }).color(th.status_widget_fg));
                            ui.add(egui::Spinner::new().size(12.0).color(th.status_widget_fg));
                        }
                    });
                });
            });
    }

    /// Навигационная строка: проект › каталоги › файл › класс › метод (как в New UI).
    fn nav_bar(&mut self, ui: &mut Ui, th: &Theme) {
        let Some(root) = self.root.clone() else {
            ui.label(RichText::new(&self.status).color(th.status_widget_fg));
            return;
        };
        let mut segs: Vec<(Option<&'static str>, String)> = Vec::new();
        segs.push((Some("nodes_module8x8"), root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
        let mut jump: Option<usize> = None;
        let mut symbols: Vec<(String, usize, &'static str)> = Vec::new();
        if let Some(t) = self.tabs.get(self.active) {
            if let Ok(rel) = t.path.strip_prefix(&root) {
                let comps: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
                for (i, c) in comps.iter().enumerate() {
                    if i + 1 == comps.len() {
                        let name = c.trim_end_matches(".java").to_string();
                        segs.push((Some(if t.is_java { "nodes_class" } else { icons::for_file(c) }), name));
                    } else {
                        segs.push((None, c.clone()));
                    }
                }
            }
            // Символы, внутри которых стоит курсор.
            let cur = ferrite_core::char_to_byte(&t.text, t.cursor);
            let mut last_type: Option<&ferrite_core::outline::Symbol> = None;
            let mut last_method: Option<&ferrite_core::outline::Symbol> = None;
            for s in &t.outline.symbols {
                if s.offset > cur {
                    break;
                }
                if s.kind.is_type() {
                    last_type = Some(s);
                    last_method = None;
                } else if matches!(s.kind, SymbolKind::Method | SymbolKind::Constructor) {
                    last_method = Some(s);
                }
            }
            if let Some(ty) = last_type {
                if !segs.last().is_some_and(|l| l.1 == ty.name) {
                    symbols.push((ty.name.clone(), ty.offset, "nodes_class"));
                }
            }
            if let Some(m) = last_method {
                symbols.push((m.name.clone(), m.offset, "nodes_method"));
            }
        }
        let n = segs.len() + symbols.len();
        let mut i = 0;
        for (icon, text) in segs {
            nav_segment(ui, icon, &text, th);
            i += 1;
            if i < n {
                let (cr, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), Sense::hover());
                icons::image("general_chevronRight", 12.0).tint(th.status_widget_fg).paint_at(ui, cr);
            }
        }
        for (name, off, icon) in symbols {
            if nav_segment(ui, Some(icon), &name, th).clicked() {
                jump = Some(off);
            }
            i += 1;
            if i < n {
                let (cr, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), Sense::hover());
                icons::image("general_chevronRight", 12.0).tint(th.status_widget_fg).paint_at(ui, cr);
            }
        }
        if let Some(off) = jump {
            if let Some(t) = self.tabs.get_mut(self.active) {
                let ch = byte_to_char(&t.text, off);
                t.jump_to_char(ch);
            }
        }
    }

    // ---------- полосы инструментов ----------

    fn stripes(&mut self, ctx: &egui::Context, th: &Theme) {
        let errors = self.tabs.get(self.active).map(|t| t.problem_counts().0).unwrap_or(0);
        egui::SidePanel::left("stripe-left")
            .exact_width(STRIPE_W)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::none().fill(th.stripe_bg))
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add_space(4.0);
                    if stripe_button(ui, "toolwindows_project", self.left == Some(LeftTool::Project), self.focus_area == 1, th).on_hover_text("Project  Alt+1").clicked() {
                        self.toggle_left(LeftTool::Project);
                    }
                    // Короткий разделитель между группами кнопок, как в IntelliJ.
                    let (sr, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 9.0), Sense::hover());
                    ui.painter().hline(sr.center().x - 8.0..=sr.center().x + 8.0, sr.center().y, Stroke::new(1.0_f32, th.pressed_bg));
                    if stripe_button(ui, "toolwindows_structure", self.left == Some(LeftTool::Structure), self.focus_area == 1, th).on_hover_text("Structure  Alt+7").clicked() {
                        self.toggle_left(LeftTool::Structure);
                    }
                });
                ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add_space(6.0);
                    let sel = |t: BottomTab, s: &Self| s.show_bottom && s.bottom == t;
                    if stripe_button(ui, "toolwindows_find", sel(BottomTab::Find, self), self.focus_area == 2, th).on_hover_text("Find").clicked() {
                        self.toggle_bottom(BottomTab::Find);
                    }
                    let r = stripe_button(ui, "toolwindows_problems", sel(BottomTab::Problems, self), self.focus_area == 2, th);
                    if errors > 0 {
                        // "Дышащая" точка ошибок: пульсирует 4 с после изменения числа ошибок,
                        // потом застывает — чтобы в простое не тратить CPU.
                        let now = ctx.input(|i| i.time);
                        if self.err_pulse.0 != errors {
                            self.err_pulse = (errors, now);
                        }
                        let age = (now - self.err_pulse.1) as f32;
                        let k = if age < 4.0 { 0.5 + 0.5 * (age * 4.4).cos() } else { 0.6 };
                        let c = r.rect.right_top() + egui::vec2(-9.0, 9.0);
                        fx::radial_glow(ui.painter(), c, Vec2::splat(7.0 + 2.0 * k), th.error_stripe.gamma_multiply(0.35 * k));
                        ui.painter().circle_filled(c, 3.5, th.error_stripe);
                        if age < 4.0 {
                            ctx.request_repaint_after(std::time::Duration::from_millis(33));
                        }
                    }
                    if r.on_hover_text("Problems  Alt+6").clicked() {
                        self.toggle_bottom(BottomTab::Problems);
                    }
                    if stripe_button(ui, "toolwindows_run", sel(BottomTab::Run, self), self.focus_area == 2, th).on_hover_text("Run  Alt+4").clicked() {
                        self.toggle_bottom(BottomTab::Run);
                    }
                    ui.add_space(4.0);
                    ui.painter().hline(ui.max_rect().x_range().shrink(10.0), ui.cursor().bottom() - 2.0, Stroke::new(1.0_f32, th.separator));
                });
            });
        egui::SidePanel::right("stripe-right")
            .exact_width(STRIPE_W)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::none().fill(th.stripe_bg))
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(4.0);
                    if let Some(name) = self.build_tool_name() {
                        let icon = if name == "Gradle" { "toolwindows_gradle" } else { "toolwindows_maven" };
                        if stripe_button(ui, icon, self.show_build_tool, false, th).on_hover_text(name).clicked() {
                            self.toggle_build_tool();
                        }
                    }
                    if stripe_button(ui, "toolwindows_agent", self.show_agent, false, th).on_hover_text("AI Agent").clicked() {
                        self.toggle_agent();
                    }
                    if stripe_button(ui, "toolwindows_notifications", self.show_notifications, false, th).on_hover_text("Notifications").clicked() {
                        self.show_notifications = !self.show_notifications;
                        if self.show_notifications {
                            self.show_agent = false;
                            self.show_build_tool = false;
                        }
                    }
                });
            });
    }

    fn notifications_panel(&mut self, ctx: &egui::Context, th: &Theme) {
        let open = self.show_notifications;
        egui::SidePanel::right("tool-right")
            .resizable(true)
            .default_width(300.0)
            .min_width(200.0)
            .show_separator_line(false)
            .frame(outer(th))
            .show_animated(ctx, open, |ui| {
                island(th, th.island_bg).show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    let mut hide = false;
                    let mut clear = false;
                    tool_header(ui, "Notifications", th, |ui| {
                        if icon_button(ui, "general_hide", 28.0, 16.0, false, true, th).on_hover_text("Hide").clicked() {
                            hide = true;
                        }
                        if icon_button(ui, "general_delete", 28.0, 16.0, false, true, th).on_hover_text("Clear All").clicked() {
                            clear = true;
                        }
                    });
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                        if self.notifications.is_empty() {
                            ui.add_space(20.0);
                            ui.vertical_centered(|ui| ui.label(RichText::new("Нет уведомлений").color(th.info_fg)));
                        }
                        for n in self.notifications.iter().rev() {
                            ui.horizontal_wrapped(|ui| {
                                ui.add_space(12.0);
                                ui.add(icons::image("status_info", 16.0));
                                ui.label(RichText::new(n).color(th.fg));
                            });
                            ui.add_space(6.0);
                        }
                    });
                    if hide {
                        self.show_notifications = false;
                    }
                    if clear {
                        self.notifications.clear();
                    }
                });
            });
    }

    // ---------- левое окно инструментов ----------

    fn left_tool(&mut self, ctx: &egui::Context, th: &Theme) {
        if let Some(t) = self.left {
            self.last_left = t;
        }
        let tool = self.last_left;
        egui::SidePanel::left("tool-left")
            .resizable(true)
            .default_width(280.0)
            .min_width(160.0)
            .show_separator_line(false)
            .frame(outer(th))
            .show_animated(ctx, self.left.is_some(), |ui| {
                self.left_rect = ui.max_rect();
                island(th, th.island_bg).show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    match tool {
                        LeftTool::Project => self.project_view(ui, th),
                        LeftTool::Structure => self.structure_view(ui, th),
                    }
                });
            });
    }

    fn project_view(&mut self, ui: &mut Ui, th: &Theme) {
        let mut hide = false;
        let mut collapse = false;
        let mut locate = false;
        tool_header(ui, "Project", th, |ui| {
            if icon_button(ui, "general_hide", 28.0, 16.0, false, true, th).on_hover_text("Hide  Shift+Esc").clicked() {
                hide = true;
            }
            if icon_button(ui, "general_collapseAll", 28.0, 16.0, false, true, th).on_hover_text("Collapse All").clicked() {
                collapse = true;
            }
            if icon_button(ui, "general_locate", 28.0, 16.0, false, true, th).on_hover_text("Select Opened File").clicked() {
                locate = true;
            }
        });
        if hide {
            self.left = None;
            return;
        }
        let root_path = self.root.clone().unwrap_or_default();
        if collapse {
            self.expanded.clear();
            self.expanded.insert(root_path.clone());
        }
        let active = self.tabs.get(self.active).map(|t| t.path.clone());
        if locate {
            if let Some(a) = &active {
                for anc in a.ancestors().skip(1).take_while(|p| p.starts_with(&root_path)) {
                    self.expanded.insert(anc.to_path_buf());
                }
                self.tree_selected = Some(a.clone());
            }
        }
        let src_root = self.proj.sources.first().map(|p| root_path.join(p)).unwrap_or_else(|| source_root(&root_path));
        let focused = ui.ui_contains_pointer();
        let Some(tree) = self.tree.as_mut() else { return };
        let mut st = TreeState {
            expanded: &mut self.expanded,
            selected: &mut self.tree_selected,
            active_file: active.as_deref(),
            kinds: &mut self.java_kinds,
            source_root: &src_root,
            root: &root_path,
            proj: &self.proj,
            focused,
            actions: Vec::new(),
        };
        crate::tree::show(ui, tree, &mut st, th);
        let actions = std::mem::take(&mut st.actions);
        for a in actions {
            match a {
                TreeAction::Open(p) => {
                    self.open_file(&p);
                }
                TreeAction::NewClass(dir) => self.dialog = Some(Dialog::NewClass { dir, name: String::new() }),
                TreeAction::NewFile(dir) => self.dialog = Some(Dialog::NewFile { dir, name: String::new() }),
                TreeAction::NewFolder(dir) => self.dialog = Some(Dialog::NewFolder { dir, name: String::new() }),
                TreeAction::Refresh(dir) => {
                    self.refresh_dir(&dir);
                    self.java_kinds.clear();
                }
                TreeAction::Delete(path) => self.dialog = Some(Dialog::Delete { path }),
            }
        }
    }

    fn structure_view(&mut self, ui: &mut Ui, th: &Theme) {
        let mut hide = false;
        tool_header(ui, "Structure", th, |ui| {
            if icon_button(ui, "general_hide", 28.0, 16.0, false, true, th).on_hover_text("Hide").clicked() {
                hide = true;
            }
        });
        if hide {
            self.left = None;
            return;
        }
        let Some(tab) = self.tabs.get_mut(self.active) else {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| ui.label(RichText::new("Нет открытого файла").color(th.info_fg)));
            return;
        };
        let mut jump = None;
        let cur = ferrite_core::char_to_byte(&tab.text, tab.cursor);
        let current = tab.outline.symbols.iter().rposition(|s| s.offset <= cur);
        egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, s) in tab.outline.symbols.iter().enumerate() {
                let icon = match s.kind {
                    SymbolKind::Class => "nodes_class",
                    SymbolKind::Interface => "nodes_interface",
                    SymbolKind::Enum => "nodes_enum",
                    SymbolKind::Record => "nodes_record",
                    SymbolKind::Annotation => "nodes_annotation",
                    SymbolKind::Method => "nodes_method",
                    SymbolKind::Constructor => "nodes_constructor",
                    SymbolKind::Field => "nodes_field",
                };
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), th.tree_row_h), Sense::click());
                let bg = Rect::from_min_max(rect.min + egui::vec2(4.0, 0.0), rect.max - egui::vec2(4.0, 0.0));
                if Some(i) == current {
                    ui.painter().rect_filled(bg, 4.0_f32, th.sel_inactive_bg);
                } else if resp.hovered() {
                    ui.painter().rect_filled(bg, 4.0_f32, th.list_hover_bg);
                }
                let x = rect.left() + 12.0 + s.depth as f32 * 18.0;
                icons::paint(ui, icon, Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(16.0, rect.height())), 16.0);
                let label = if matches!(s.kind, SymbolKind::Method | SymbolKind::Constructor) { format!("{}()", s.name) } else { s.name.clone() };
                ui.painter().text(egui::pos2(x + 22.0, rect.center().y), Align2::LEFT_CENTER, label, egui::FontId::proportional(13.0), th.fg);
                if resp.clicked() {
                    jump = Some(s.offset);
                }
            }
        });
        if let Some(off) = jump {
            let ch = byte_to_char(&tab.text, off);
            tab.jump_to_char(ch);
        }
    }

    // ---------- нижнее окно инструментов ----------

    fn bottom_tool(&mut self, ctx: &egui::Context, th: &Theme) {
        let open = self.show_bottom;
        egui::TopBottomPanel::bottom("tool-bottom")
            .resizable(true)
            .default_height(260.0)
            .min_height(110.0)
            .show_separator_line(false)
            .frame(outer(th))
            .show_animated(ctx, open, |ui| {
                self.bottom_rect = ui.max_rect();
                island(th, th.island_bg).show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    match self.bottom {
                        BottomTab::Run => self.run_view(ui, ctx, th),
                        BottomTab::Problems => self.problems_view(ui, th),
                        BottomTab::Find => self.find_view(ui, ctx, th),
                    }
                });
            });
    }

    fn run_view(&mut self, ui: &mut Ui, ctx: &egui::Context, th: &Theme) {
        let mut hide = false;
        let title = self.last_main.as_deref().map(|m| m.rsplit('.').next().unwrap_or(m).to_string()).unwrap_or_else(|| "Run".into());
        tool_header(ui, "Run", th, |ui| {
            if icon_button(ui, "general_hide", 28.0, 16.0, false, true, th).on_hover_text("Hide").clicked() {
                hide = true;
            }
            ui.add_space(8.0);
            ui.label(RichText::new(&title).color(th.info_fg));
        });
        if hide {
            self.show_bottom = false;
            return;
        }
        let running = self.job.as_ref().is_some_and(|j| j.is_running());
        let mut open: Option<(PathBuf, usize)> = None;
        ui.horizontal_top(|ui| {
            // Вертикальная панель действий слева, как в Run-окне IntelliJ.
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add_space(2.0);
                if icon_button(ui, "run_rerun", 30.0, 16.0, false, true, th).on_hover_text("Rerun  Ctrl+F5").clicked() {
                    if running {
                        self.stop();
                    }
                    self.launch(ctx, true);
                }
                if icon_button(ui, "run_stop", 34.0, 20.0, false, running, th).on_hover_text("Stop  Ctrl+F2").clicked() {
                    self.stop();
                }
                if icon_button(ui, "general_delete", 30.0, 16.0, false, true, th).on_hover_text("Clear All").clicked() {
                    self.console.clear();
                }
            });
            ui.vertical(|ui| {
                let mono = egui::TextStyle::Monospace;
                let row_h = ui.text_style_height(&mono) + 2.0;
                let root = self.root.clone().unwrap_or_default();
                // Ввод прямо в консоли, как в IntelliJ: пока программа работает, последняя строка —
                // приглашение программы (если она напечатала его без перевода строки) и поле ввода.
                let input_id = Id::new("console-stdin");
                let open_prompt = running && self.console_open && !self.console.is_empty();
                let rows = self.console.len() + usize::from(running && !open_prompt);
                // Фокус в поле ввода: при старте программы и по щелчку в консоли.
                if running && !self.console_had_job {
                    ui.memory_mut(|m| m.request_focus(input_id));
                }
                self.console_had_job = running;
                let mut send: Option<String> = None;
                let area = egui::ScrollArea::both().auto_shrink([false, false]).stick_to_bottom(true).show_rows(ui, row_h, rows, |ui, range| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for i in range {
                        let is_input_row = running && i + 1 == rows;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.set_min_height(row_h);
                            if let Some(l) = self.console.get(i) {
                                let color = match l.kind {
                                    LineKind::Info => th.info_fg,
                                    LineKind::Out => th.text,
                                    LineKind::Err => th.console_err,
                                };
                                let rt = RichText::new(&l.text).text_style(mono.clone()).color(color);
                                if let Some(loc) = &l.loc {
                                    let r = ui.add(egui::Label::new(rt.color(th.link).underline()).sense(Sense::click()).wrap_mode(egui::TextWrapMode::Extend));
                                    if r.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                        let p = if loc.path.is_absolute() { loc.path.clone() } else { root.join(&loc.path) };
                                        open = Some((p, loc.line.saturating_sub(1)));
                                    }
                                } else if !l.text.is_empty() {
                                    ui.add(egui::Label::new(rt).wrap_mode(egui::TextWrapMode::Extend));
                                }
                                if let Some(inp) = &l.input {
                                    ui.add(egui::Label::new(RichText::new(inp).text_style(mono.clone()).color(th.run_green)).wrap_mode(egui::TextWrapMode::Extend));
                                }
                            }
                            if is_input_row {
                                let r = ui.add(
                                    egui::TextEdit::singleline(&mut self.stdin_line)
                                        .id(input_id)
                                        .frame(false)
                                        .margin(egui::vec2(0.0, 0.0))
                                        .font(mono.clone())
                                        .text_color(th.run_green)
                                        .desired_width(ui.available_width().max(200.0)),
                                );
                                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                    send = Some(std::mem::take(&mut self.stdin_line));
                                    r.request_focus();
                                }
                            }
                        });
                    }
                });
                // Щелчок в любом месте консоли — фокус в поле ввода.
                if running && ui.input(|i| i.pointer.primary_clicked()) && area.inner_rect.contains(ui.input(|i| i.pointer.interact_pos()).unwrap_or_default()) && open.is_none() {
                    ui.memory_mut(|m| m.request_focus(input_id));
                }
                if let Some(line) = send {
                    self.send_console_input(line);
                }
            });
        });
        if let Some((p, l)) = open {
            self.open_at_line(&p, l);
        }
    }

    fn problems_view(&mut self, ui: &mut Ui, th: &Theme) {
        let mut hide = false;
        let problems = self.active_problems();
        let title = self.tabs.get(self.active).map(|t| t.title.clone()).unwrap_or_default();
        tool_header(ui, "Problems", th, |ui| {
            if icon_button(ui, "general_hide", 28.0, 16.0, false, true, th).on_hover_text("Hide").clicked() {
                hide = true;
            }
            ui.add_space(8.0);
            ui.label(RichText::new(format!("File  {}", problems.len())).color(th.info_fg));
        });
        if hide {
            self.show_bottom = false;
            return;
        }
        let mut jump = None;
        let checking = self.check_running || self.tabs.get(self.active).is_some_and(|t| t.check_due.is_some() && t.is_java);
        egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if problems.is_empty() {
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.add_space(16.0);
                    ui.label(RichText::new(if checking { "Анализ…" } else { "Ошибок не найдено" }).color(th.info_fg));
                });
                return;
            }
            // Строка файла, как узел в дереве Problems.
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                ui.add(icons::image("general_chevronDown", 16.0));
                ui.add(icons::image("fileTypes_java", 16.0));
                ui.label(RichText::new(&title).color(th.fg));
                ui.label(RichText::new(format!("{} problems", problems.len())).color(th.info_fg));
            });
            for (line, col, d) in &problems {
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), th.tree_row_h), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(Rect::from_min_max(rect.min + egui::vec2(4.0, 0.0), rect.max - egui::vec2(4.0, 0.0)), 4.0_f32, th.list_hover_bg);
                }
                let x = rect.left() + 48.0;
                icons::paint(ui, if d.severity == Severity::Error { "status_error" } else { "status_warning" }, Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(16.0, rect.height())), 16.0);
                let first = d.message.lines().next().unwrap_or("");
                let r = ui.painter().text(egui::pos2(x + 24.0, rect.center().y), Align2::LEFT_CENTER, first, egui::FontId::proportional(13.0), th.fg);
                ui.painter().text(egui::pos2(r.right() + 8.0, rect.center().y), Align2::LEFT_CENTER, format!(":{line}:{col}"), egui::FontId::proportional(13.0), th.info_fg);
                let resp = if d.message.contains('\n') { resp.on_hover_text(&d.message) } else { resp };
                if resp.clicked() {
                    jump = Some(d.start);
                }
            }
        });
        if let Some(b) = jump {
            if let Some(t) = self.tabs.get_mut(self.active) {
                let ch = byte_to_char(&t.text, b);
                t.jump_to_char(ch);
            }
        }
    }

    fn find_view(&mut self, ui: &mut Ui, ctx: &egui::Context, th: &Theme) {
        let mut hide = false;
        let status = self.find.status.clone();
        tool_header(ui, "Find", th, |ui| {
            if icon_button(ui, "general_hide", 28.0, 16.0, false, true, th).on_hover_text("Hide").clicked() {
                hide = true;
            }
            ui.add_space(8.0);
            ui.label(RichText::new(status).color(th.info_fg));
        });
        if hide {
            self.show_bottom = false;
            return;
        }
        let mut go = false;
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.add(icons::image("general_search", 16.0));
            let r = ui.add(egui::TextEdit::singleline(&mut self.find.query).hint_text("Найти в файлах…").desired_width(360.0));
            if self.find.focus {
                r.request_focus();
                self.find.focus = false;
            }
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                go = true;
            }
            ui.toggle_value(&mut self.find.case, "Cc").on_hover_text("Учитывать регистр");
            if secondary_button(ui, "Найти", th).clicked() {
                go = true;
            }
        });
        if go {
            self.start_find(ctx);
        }
        let root = self.root.clone().unwrap_or_default();
        let mut open = None;
        egui::ScrollArea::both().auto_shrink([false, false]).show_rows(ui, th.tree_row_h, self.find.hits.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for h in &self.find.hits[range] {
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width().max(600.0), th.tree_row_h), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(rect.shrink2(egui::vec2(4.0, 0.0)), 4.0_f32, th.list_hover_bg);
                }
                let r = ui.painter().text(egui::pos2(rect.left() + 16.0, rect.center().y), Align2::LEFT_CENTER, &h.text, egui::FontId::monospace(12.5), th.text);
                let rel = h.path.strip_prefix(&root).unwrap_or(&h.path);
                ui.painter().text(egui::pos2(r.right() + 16.0, rect.center().y), Align2::LEFT_CENTER, format!("{} {}", rel.display(), h.line + 1), egui::FontId::proportional(12.0), th.info_fg);
                if resp.double_clicked() || resp.clicked() {
                    open = Some((h.path.clone(), h.line));
                }
            }
        });
        if let Some((p, l)) = open {
            self.open_at_line(&p, l);
        }
    }

    // ---------- редактор ----------

    fn editor_island(&mut self, ctx: &egui::Context, th: &Theme) {
        egui::CentralPanel::default().frame(outer(th)).show(ctx, |ui| {
            island(th, th.editor_bg).show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                if self.tabs.is_empty() {
                    empty_editor_hints(ui, th);
                    return;
                }
                self.tabs_row(ui, th);
                if self.tabs.is_empty() {
                    return;
                }
                let font = self.font();
                let active = self.active.min(self.tabs.len() - 1);
                self.active = active;
                let editor_rect = ui.available_rect_before_wrap();
                self.tabs[active].ui(ui, &font, th.dark);
                self.inspection_widget(ui, editor_rect, th);
                if std::mem::take(&mut self.tabs[active].goto_request) {
                    self.goto_definition();
                }
                if let Some(fqn) = self.tabs[active].run_request.take() {
                    self.last_main = Some(fqn);
                    self.launch(ctx, true);
                }
            });
        });
    }

    fn tabs_row(&mut self, ui: &mut Ui, th: &Theme) {
        let mut close = None;
        let mut close_others = false;
        let mut close_all = false;
        let focused_editor = ui.memory(|m| m.focused()) == self.tabs.get(self.active).map(|t| t.id);
        ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 38.0), Layout::right_to_left(Align::Center), |ui| {
            // Меню вкладок справа (⋮), как в IntelliJ.
            ui.add_space(6.0);
            let more = icon_button(ui, "general_moreVertical", 28.0, 16.0, false, true, th).on_hover_text("Действия с вкладками");
            let more_id = Id::new("tabs-more-popup");
            if more.clicked() {
                ui.memory_mut(|m| m.toggle_popup(more_id));
            }
            egui::popup_below_widget(ui, more_id, &more, PopupCloseBehavior::CloseOnClick, |ui| {
                ui.set_min_width(220.0);
                if row(ui, None, "Закрыть", "Ctrl+F4") {
                    close = Some(self.active);
                }
                if row(ui, None, "Закрыть другие вкладки", "") {
                    close_others = true;
                }
                if row(ui, None, "Закрыть все вкладки", "") {
                    close_all = true;
                }
            });
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            egui::ScrollArea::horizontal().id_salt("tabs").scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    ui.add_space(6.0);
                    let font = egui::FontId::proportional(13.0);
                    // Сначала размеры всех вкладок — чтобы нарисовать "переезжающую" пилюлю выделения под ними.
                    let metas: Vec<(&'static str, String, f32)> = self
                        .tabs
                        .iter()
                        .map(|t| {
                            let icon = if t.is_java {
                                match t.outline.symbols.iter().find(|s| s.kind.is_type() && s.depth == 0).map(|s| s.kind) {
                                    Some(SymbolKind::Interface) => "nodes_interface",
                                    Some(SymbolKind::Enum) => "nodes_enum",
                                    Some(SymbolKind::Record) => "nodes_record",
                                    Some(_) => "nodes_class",
                                    None => "fileTypes_java",
                                }
                            } else {
                                icons::for_file(&t.title)
                            };
                            // Во вкладках IntelliJ показывает полное имя файла (Main.java).
                            let name = t.title.clone();
                            let tw = ui.fonts(|f| f.layout_no_wrap(name.clone(), font.clone(), th.fg).size().x);
                            (icon, name, 10.0 + 16.0 + 6.0 + tw + 6.0 + 18.0 + 6.0)
                        })
                        .collect();
                    let x0 = ui.cursor().left();
                    let cy = ui.max_rect().center().y;
                    let sel = self.active.min(metas.len().saturating_sub(1));
                    let target_x = x0 + metas[..sel].iter().map(|m| m.2 + 2.0).sum::<f32>();
                    let px = fx::smooth(ui.ctx(), Id::new("tab-pill-x"), target_x, 0.2);
                    let pw = fx::smooth(ui.ctx(), Id::new("tab-pill-w"), metas.get(sel).map(|m| m.2).unwrap_or(0.0), 0.2);
                    if pw > 1.0 {
                        let pill = Rect::from_min_size(egui::pos2(px, cy - 13.0), egui::vec2(pw, 26.0));
                        let (bg, border) = if focused_editor { (th.tab_sel_bg, th.tab_sel_border) } else { (th.tab_sel_inactive_bg, th.tab_sel_inactive_border) };
                        ui.painter().rect_filled(pill, 7.0_f32, bg);
                        ui.painter().rect_stroke(pill, 7.0_f32, Stroke::new(1.0_f32, border));
                    }
                    for (i, t) in self.tabs.iter().enumerate() {
                        let (icon, name, w) = (metas[i].0, metas[i].1.clone(), metas[i].2);
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 26.0), Sense::click());
                        let selected = i == self.active;
                        let hov = fx::hover_t(ui.ctx(), resp.id, resp.hovered() && !selected);
                        if hov > 0.0 {
                            ui.painter().rect_filled(rect, 7.0_f32, th.tab_hover_bg.gamma_multiply(hov));
                        }
                        icons::paint(ui, icon, Rect::from_min_size(egui::pos2(rect.left() + 10.0, rect.top()), egui::vec2(16.0, rect.height())), 16.0);
                        let tx = rect.left() + 32.0;
                        let has_err = t.is_java && t.problem_counts().0 > 0;
                        let r = ui.painter().text(egui::pos2(tx, rect.center().y), Align2::LEFT_CENTER, &name, font.clone(), th.fg);
                        if has_err {
                            // Волнистое подчёркивание имени файла с ошибками.
                            let mut pts = Vec::new();
                            let mut x = r.left();
                            let mut up = true;
                            while x <= r.right() {
                                pts.push(egui::pos2(x, r.bottom() + if up { 0.5 } else { 2.5 }));
                                x += 2.5;
                                up = !up;
                            }
                            ui.painter().add(egui::Shape::line(pts, Stroke::new(1.0_f32, th.error)));
                        }
                        let cr = Rect::from_center_size(egui::pos2(rect.right() - 15.0, rect.center().y), Vec2::splat(18.0));
                        let close_resp = ui.interact(cr, Id::new(("tab-close", i)), Sense::click());
                        if selected || resp.hovered() || close_resp.hovered() {
                            if close_resp.hovered() {
                                ui.painter().rect_filled(cr, 4.0_f32, th.hover_bg);
                            }
                            icons::paint(ui, "general_closeSmall", cr, 16.0);
                        }
                        let resp = resp.on_hover_text(t.path.display().to_string());
                        if close_resp.clicked() || resp.middle_clicked() {
                            close = Some(i);
                        } else if resp.clicked() {
                            self.active = i;
                        }
                    }
                });
            });
            });
        });
        // Линия под рядом вкладок.
        let y = ui.cursor().top();
        ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0_f32, th.main_bg));
        if close_all {
            self.save_all();
            self.tabs.clear();
            self.active = 0;
            return;
        }
        if close_others {
            self.save_all();
            if self.active < self.tabs.len() {
                let keep = self.tabs.remove(self.active);
                self.tabs = vec![keep];
                self.active = 0;
            }
            return;
        }
        if let Some(i) = close {
            self.close_tab(i);
        }
    }

    /// Виджет инспекций в правом верхнем углу редактора: ● 3 ▲ 1 ˄ ˅ или зелёная галочка.
    fn inspection_widget(&mut self, ui: &mut Ui, editor: Rect, th: &Theme) {
        let Some(t) = self.tabs.get(self.active) else { return };
        if !t.is_java {
            return;
        }
        let (e, w) = t.problem_counts();
        let checking = self.check_running || t.check_due.is_some();
        let font = egui::FontId::proportional(12.0);
        let mut items: Vec<(&str, String)> = Vec::new();
        if e > 0 {
            items.push(("status_error", e.to_string()));
        }
        if w > 0 {
            items.push(("status_warning", w.to_string()));
        }
        let width = if items.is_empty() { 28.0 } else { items.len() as f32 * 38.0 + 46.0 };
        let rect = Rect::from_min_size(egui::pos2(editor.right() - width - 18.0, editor.top() + 6.0), egui::vec2(width, 24.0));
        let resp = ui.interact(rect, Id::new("inspection-widget"), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(rect, 6.0_f32, th.hover_bg);
        }
        if items.is_empty() {
            if checking {
                egui::Spinner::new().size(12.0).color(th.info_fg).paint_at(ui, Rect::from_center_size(rect.center(), Vec2::splat(12.0)));
            } else {
                icons::paint(ui, "general_greenCheckmark", rect, 16.0);
            }
            resp.on_hover_text("Ошибок не найдено");
            return;
        }
        let mut x = rect.left() + 6.0;
        for (icon, n) in &items {
            icons::paint(ui, icon, Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(16.0, rect.height())), 14.0);
            let r = ui.painter().text(egui::pos2(x + 18.0, rect.center().y), Align2::LEFT_CENTER, n, font.clone(), th.fg);
            x = r.right() + 8.0;
        }
        icons::paint(ui, "general_chevronUp", Rect::from_min_size(egui::pos2(rect.right() - 40.0, rect.top()), egui::vec2(18.0, rect.height())), 14.0);
        icons::paint(ui, "general_chevronDown", Rect::from_min_size(egui::pos2(rect.right() - 22.0, rect.top()), egui::vec2(18.0, rect.height())), 14.0);
        let up = resp.interact_pointer_pos().is_some_and(|p| p.x > rect.right() - 42.0 && p.x < rect.right() - 22.0);
        if resp.on_hover_text("Ошибки: F2 — следующая, Shift+F2 — предыдущая").clicked() {
            if let Some(t) = self.tabs.get_mut(self.active) {
                if let Some(m) = t.goto_problem(!up) {
                    self.status = m;
                }
            }
        }
    }

    // ---------- приветственный экран ----------

    fn welcome(&mut self, ctx: &egui::Context, th: &Theme) {
        egui::SidePanel::left("welcome-nav")
            .exact_width(230.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::none().fill(th.main_bg).inner_margin(Margin::same(16.0)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    logo(ui, 32.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Ferrite IDE").font(theme::semibold(15.0)).color(th.fg));
                        ui.label(RichText::new(env!("CARGO_PKG_VERSION")).color(th.info_fg).small());
                    });
                });
                ui.add_space(20.0);
                for (i, (icon, name)) in [("nodes_folder", "Projects"), ("general_settings", "Customize")].into_iter().enumerate() {
                    let sel = self.welcome_page == i;
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0), Sense::click());
                    if sel {
                        ui.painter().rect_filled(rect, 6.0_f32, th.sel_bg);
                    } else if resp.hovered() {
                        ui.painter().rect_filled(rect, 6.0_f32, th.list_hover_bg);
                    }
                    icons::paint(ui, icon, Rect::from_min_size(egui::pos2(rect.left() + 8.0, rect.top()), egui::vec2(16.0, rect.height())), 16.0);
                    ui.painter().text(egui::pos2(rect.left() + 32.0, rect.center().y), Align2::LEFT_CENTER, name, egui::FontId::proportional(13.0), th.fg);
                    if resp.clicked() {
                        self.welcome_page = i;
                    }
                }
            });
        egui::CentralPanel::default().frame(Frame::none().fill(th.island_bg).inner_margin(Margin::same(24.0))).show(ctx, |ui| {
            // Фон: медленно "плавающие" градиентные свечения акцента (анимация ~30 к/с только на этом экране).
            {
                let r = ui.max_rect().expand(24.0);
                let t = ctx.input(|i| i.time) as f32;
                let painter = ui.painter_at(r);
                let k = if th.dark { 0.30 } else { 0.18 };
                let p1 = egui::pos2(r.right() - 160.0 + 40.0 * (t * 0.35).sin(), r.top() + 90.0 + 30.0 * (t * 0.27).cos());
                let p2 = egui::pos2(r.left() + 220.0 + 50.0 * (t * 0.22).cos(), r.bottom() - 80.0 + 25.0 * (t * 0.31).sin());
                fx::radial_glow(&painter, p1, egui::vec2(420.0, 300.0), th.accent2.gamma_multiply(k));
                fx::radial_glow(&painter, p2, egui::vec2(480.0, 320.0), th.accent.gamma_multiply(k));
                ctx.request_repaint_after(std::time::Duration::from_millis(33));
            }
            if self.welcome_page == 1 {
                ui.label(RichText::new("Customize").font(theme::semibold(18.0)));
                ui.add_space(16.0);
                self.appearance_settings(ui, ctx, th);
                return;
            }
            ui.horizontal(|ui| {
                ui.add(icons::image("general_search", 16.0));
                ui.add(egui::TextEdit::singleline(&mut self.welcome_filter).hint_text("Search projects").desired_width(260.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if secondary_button(ui, "Open", th).clicked() {
                        self.pick_project();
                    }
                    if primary_button(ui, "New Project", th).on_hover_text("Java, Maven, Gradle или мод/плагин Minecraft").clicked() {
                        self.open_new_project(false);
                    }
                });
            });
            ui.add_space(16.0);
            let filter = self.welcome_filter.to_lowercase();
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                for p in self.cfg.recent.clone() {
                    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    if !filter.is_empty() && !name.to_lowercase().contains(&filter) {
                        continue;
                    }
                    if project_row(ui, &name, &crate::tree::pretty_path(&p), th).clicked() {
                        self.open_project(p);
                    }
                }
                if self.cfg.recent.is_empty() {
                    ui.add_space(40.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new("Welcome to Ferrite IDE").font(theme::semibold(18.0)));
                        ui.label(RichText::new("Create a new project to start from scratch.\nOpen existing project from disk.").color(th.info_fg));
                    });
                }
            });
        });
    }

    /// Все настройки подряд (экран приветствия → Customize).
    fn appearance_settings(&mut self, ui: &mut Ui, ctx: &egui::Context, th: &Theme) {
        for page in 0..3 {
            self.settings_page_rows(ui, ctx, th, page);
            ui.add_space(14.0);
        }
    }

    /// Строки одной страницы настроек: 0 — Appearance, 1 — Editor › Font, 2 — Editor › Color Scheme.
    fn settings_page_rows(&mut self, ui: &mut Ui, ctx: &egui::Context, th: &Theme, page: u8) {
        if page == 3 {
            self.agent_settings_rows(ui, th);
            return;
        }
        let mut reapply = false;
        egui::Grid::new(("settings-grid", page)).num_columns(2).spacing([18.0, 14.0]).min_col_width(150.0).show(ui, |ui| match page {
            0 => {
                ui.label("Тема:");
                ui.horizontal(|ui| {
                    let mut dark = self.cfg.dark;
                    ui.radio_value(&mut dark, true, "Islands Dark");
                    ui.radio_value(&mut dark, false, "Islands Light");
                    if dark != self.cfg.dark {
                        self.cfg.dark = dark;
                        reapply = true;
                    }
                });
                ui.end_row();
                ui.label("Акцентный цвет:");
                ui.horizontal(|ui| {
                    for (i, (name, (a, b))) in theme::ACCENTS.iter().enumerate() {
                        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
                        let hov = fx::hover_t(ctx, resp.id, resp.hovered());
                        let r = rect.shrink(4.0 - 2.0 * hov);
                        fx::gradient_rect(ui.painter(), r, r.width() / 2.0, Color32::from_rgb(a.0, a.1, a.2), Color32::from_rgb(b.0, b.1, b.2), 45.0);
                        if self.cfg.accent as usize == i {
                            ui.painter().circle_stroke(rect.center(), rect.width() / 2.0, Stroke::new(2.0_f32, th.fg));
                        }
                        if resp.on_hover_text(*name).clicked() {
                            self.cfg.accent = i as u8;
                            theme::set_accent(i as u8);
                            reapply = true;
                        }
                    }
                });
                ui.end_row();
            }
            1 => {
                ui.label("Размер шрифта редактора:");
                ui.horizontal(|ui| {
                    let mut size = self.cfg.font_size;
                    ui.add(egui::Slider::new(&mut size, 8.0..=32.0).step_by(1.0).suffix(" px"));
                    ui.label(RichText::new("JetBrains Mono").color(th.info_fg));
                    if size != self.cfg.font_size {
                        self.cfg.font_size = size;
                        reapply = true;
                    }
                });
                ui.end_row();
                ui.label("Толщина шрифта:");
                ui.horizontal(|ui| {
                    for (i, name) in ["Обычная (как в IntelliJ)", "Средняя"].iter().enumerate() {
                        if ui.radio(self.cfg.font_weight as usize == i, *name).clicked() {
                            self.cfg.font_weight = i as u8;
                            theme::set_font_weight(i as u8);
                            reapply = true;
                        }
                    }
                });
                ui.end_row();
                if crate::textraster::available() {
                    ui.label("Отрисовка шрифтов:");
                    ui.horizontal(|ui| {
                        for (i, name) in ["Windows Natural (как в IntelliJ)", "GDI Classic (резче)"].iter().enumerate() {
                            if ui.radio(self.cfg.hint_mode as usize == i, *name).clicked() {
                                self.cfg.hint_mode = i as u8;
                                theme::set_hint_mode(i as u8);
                                reapply = true;
                            }
                        }
                    });
                    ui.end_row();
                }
                ui.label("Сглаживание текста:");
                ui.horizontal(|ui| {
                    for (i, (name, _)) in theme::TEXT_AA.iter().enumerate() {
                        if ui.radio(self.cfg.text_aa as usize == i, *name).clicked() {
                            self.cfg.text_aa = i as u8;
                            theme::set_text_aa(i as u8);
                            reapply = true;
                        }
                    }
                });
                ui.end_row();
            }
            _ => {
                ui.label("Цветовая схема:");
                ui.label(RichText::new(if th.dark { "Islands Dark (IntelliJ)" } else { "Light (IntelliJ)" }).color(th.fg));
                ui.end_row();
                ui.label("Радужные скобки:");
                let mut rb = self.cfg.rainbow;
                if ui.checkbox(&mut rb, "Цветные пары скобок и направляющие отступов").changed() {
                    self.cfg.rainbow = rb;
                    theme::set_rainbow(rb);
                    reapply = true;
                }
                ui.end_row();
            }
        });
        if reapply {
            theme::apply(ctx, self.cfg.dark, self.cfg.font_size);
            self.cfg.save();
        }
    }

    /// Экран загрузки при старте: логотип "вырастает" со свечением, затем всё растворяется (~1.4 с).
    fn splash(&mut self, ctx: &egui::Context, th: &Theme) {
        const TOTAL: f32 = 1.4;
        let now = ctx.input(|i| i.time);
        let start = *self.splash_start.get_or_insert(now);
        let age = (now - start) as f32;
        if age >= TOTAL {
            return;
        }
        ctx.request_repaint();
        // Уведомления ждут окончания заставки и потом выезжают как обычно.
        let release = start + TOTAL as f64 - 0.2;
        for t in &mut self.toasts {
            if t.born < release {
                t.born = release;
            }
        }
        let fade_out = ((TOTAL - age) / 0.45).clamp(0.0, 1.0);
        let grow = fx::ease_out(age / 0.6);
        let screen = ctx.screen_rect();
        egui::Area::new(Id::new("splash")).order(egui::Order::Foreground).fixed_pos(screen.min).interactable(age < 1.0).show(ctx, |ui| {
            ui.multiply_opacity(fade_out);
            let (r, _) = ui.allocate_exact_size(screen.size(), Sense::click());
            let p = ui.painter();
            p.rect_filled(r, 0.0_f32, th.main_bg);
            let c = r.center() - egui::vec2(0.0, 20.0);
            let pulse = 0.85 + 0.15 * (age * 6.0).sin();
            fx::radial_glow(p, c, egui::vec2(260.0, 200.0) * (0.6 + 0.4 * grow), th.accent.gamma_multiply(0.40 * pulse));
            fx::radial_glow(p, c + egui::vec2(60.0, 30.0), egui::vec2(200.0, 150.0) * grow, th.accent2.gamma_multiply(0.30));
            // Логотип (тот же, что в тулбаре), масштабируется от 70% до 100%.
            let size = 76.0 * (0.7 + 0.3 * grow);
            let lr = Rect::from_center_size(c, Vec2::splat(size));
            fx::gradient_rect(p, lr, size * 0.24, Color32::from_rgb(0xF2, 0x8C, 0x28), Color32::from_rgb(0xD9, 0x3A, 0x6B), 50.0);
            p.text(egui::pos2(lr.left() + size * 0.16, lr.top() + size * 0.10), Align2::LEFT_TOP, "Fe", theme::semibold(size * 0.48), Color32::WHITE);
            p.rect_filled(
                Rect::from_min_max(egui::pos2(lr.left() + size * 0.18, lr.bottom() - size * 0.24), egui::pos2(lr.left() + size * 0.55, lr.bottom() - size * 0.16)),
                1.0_f32,
                Color32::WHITE,
            );
            let text_a = fx::ease_out((age - 0.25) / 0.4);
            p.text(c + egui::vec2(0.0, size / 2.0 + 28.0 - 8.0 * (1.0 - text_a)), Align2::CENTER_CENTER, "Ferrite IDE", theme::semibold(22.0), th.fg.gamma_multiply(text_a));
            let bar = Rect::from_center_size(c + egui::vec2(0.0, size / 2.0 + 58.0), egui::vec2(160.0, 2.0));
            p.rect_filled(bar, 1.0_f32, th.separator.gamma_multiply(text_a));
            fx::progress_line(p, bar, th.accent, now);
        });
    }

    /// Всплывающие уведомления (balloons) в правом нижнем углу: выезжают снизу, затухают.
    fn toasts_overlay(&mut self, ctx: &egui::Context, th: &Theme) {
        let now = ctx.input(|i| i.time);
        self.toasts.retain(|t| now - t.born < fx::TOAST_LIFE);
        if self.toasts.is_empty() {
            return;
        }
        let screen = ctx.screen_rect();
        let mut y = screen.bottom() - STATUS_H - 14.0;
        let mut dismiss = None;
        for (i, t) in self.toasts.iter().enumerate().rev() {
            let age = (now - t.born) as f32;
            let t_in = fx::ease_out(age / 0.3);
            let t_out = ((fx::TOAST_LIFE as f32 - age) / 0.4).clamp(0.0, 1.0);
            let alpha = t_in * t_out;
            let w = 340.0;
            let h = 56.0;
            let x = screen.right() - w - 56.0 + (1.0 - t_in) * 40.0;
            let rect = Rect::from_min_size(egui::pos2(x, y - h), egui::vec2(w, h));
            y -= h + 10.0;
            let (icon, c1) = match t.kind {
                fx::ToastKind::Success => ("status_success", th.run_green),
                fx::ToastKind::Error => ("status_error", th.error_stripe),
                fx::ToastKind::Info => ("status_info", th.accent),
            };
            let resp = egui::Area::new(Id::new(("toast", t.born.to_bits())))
                .order(egui::Order::Tooltip)
                .fixed_pos(rect.min)
                .interactable(true)
                .show(ctx, |ui| {
                    ui.multiply_opacity(alpha);
                    let (r, resp) = ui.allocate_exact_size(rect.size(), Sense::click());
                    let p = ui.painter();
                    for s in fx::popup_shapes(r, 12.0, th.popup_bg, th.popup_border, th.dark) {
                        p.add(s);
                    }
                    // Цветная полоска-градиент слева и мягкое свечение.
                    fx::radial_glow(p, egui::pos2(r.left() + 10.0, r.center().y), egui::vec2(90.0, 40.0), c1.gamma_multiply(0.22));
                    fx::gradient_rect(p, Rect::from_min_size(r.min + egui::vec2(6.0, 10.0), egui::vec2(3.0, r.height() - 20.0)), 2.0, c1, th.accent2, 90.0);
                    icons::paint(ui, icon, Rect::from_min_size(egui::pos2(r.left() + 18.0, r.top()), egui::vec2(18.0, r.height())), 18.0);
                    let galley = ui.fonts(|f| f.layout(t.text.clone(), egui::FontId::proportional(13.0), th.fg, r.width() - 64.0));
                    ui.painter().galley(egui::pos2(r.left() + 46.0, r.center().y - galley.size().y / 2.0), galley, th.fg);
                    resp
                })
                .inner;
            if resp.clicked() {
                dismiss = Some(i);
            }
        }
        if let Some(i) = dismiss {
            self.toasts.remove(i);
        }
        ctx.request_repaint();
    }

    // ---------- всплывающие окна ----------

    fn search_popup(&mut self, ctx: &egui::Context, th: &Theme) {
        let Some(se) = self.search.as_mut() else { return };
        let mut close = ctx.input(|i| i.key_pressed(Key::Escape));
        let root = self.root.clone().unwrap_or_default();
        // Результаты: действия + файлы, ранжирование как в автодополнении (CamelHumps).
        let q = se.query.trim().to_string();
        let mut results: Vec<(u32, Option<Action>, Option<PathBuf>, String, String, &'static str)> = Vec::new();
        if !q.is_empty() {
            for p in &se.files {
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let stem = name.split('.').next().unwrap_or(&name).to_string();
                if let Some(s) = completion::matches(&stem, &q).or_else(|| completion::matches(&name, &q)) {
                    let rel = p.strip_prefix(&root).unwrap_or(p).parent().map(|x| x.display().to_string()).unwrap_or_default();
                    results.push((s * 10 + name.len().min(9) as u32, None, Some(p.clone()), name.clone(), rel, icons::for_file(&name)));
                }
                if results.len() > 400 {
                    break;
                }
            }
            for (name, sc, icon, a) in ACTIONS {
                if name.to_lowercase().contains(&q.to_lowercase()) || completion::matches(name, &q).is_some() {
                    results.push((5, Some(*a), None, name.to_string(), sc.to_string(), icon));
                }
            }
            results.sort_by_key(|r| r.0);
            results.truncate(50);
        }
        if !results.is_empty() {
            ctx.input_mut(|i| {
                if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                    se.selected = (se.selected + 1) % results.len();
                }
                if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                    se.selected = (se.selected + results.len() - 1) % results.len();
                }
            });
            se.selected = se.selected.min(results.len() - 1);
        }
        let mut chosen: Option<usize> = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)).then_some(se.selected);
        let screen = ctx.screen_rect();
        let width = 640.0_f32.min(screen.width() - 40.0);
        let appear = fx::ease_out(((ctx.input(|i| i.time) - se.born) / 0.18) as f32);
        if appear < 1.0 {
            ctx.request_repaint();
        }
        let pos = egui::pos2(screen.center().x - width / 2.0, screen.top() + 90.0 - 14.0 * (1.0 - appear));
        let area = egui::Area::new(Id::new("search-everywhere")).order(egui::Order::Foreground).fixed_pos(pos).show(ctx, |ui| {
            ui.multiply_opacity(appear);
            let bg_idx = ui.painter().add(egui::Shape::Noop);
            let fr = Frame::none().inner_margin(Margin::same(0.0)).show(ui, |ui| {
                ui.set_width(width);
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    for (i, t) in ["All", "Classes", "Files", "Actions"].iter().enumerate() {
                        let txt = RichText::new(*t).color(if i == 0 { th.fg } else { th.info_fg });
                        let r = ui.add(egui::Label::new(if i == 0 { txt.font(theme::semibold(13.0)) } else { txt }));
                        if i == 0 {
                            ui.painter().hline(r.rect.x_range(), r.rect.bottom() + 6.0, Stroke::new(2.0_f32, th.accent));
                        }
                        ui.add_space(10.0);
                    }
                });
                ui.add_space(8.0);
                ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0_f32, th.popup_border));
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    ui.add(icons::image("general_search", 16.0));
                    let r = ui.add(egui::TextEdit::singleline(&mut se.query).frame(false).hint_text("Type / to see commands").desired_width(width - 60.0).font(egui::FontId::proportional(14.0)));
                    if se.focus {
                        r.request_focus();
                        se.focus = false;
                    }
                    if r.changed() {
                        se.selected = 0;
                    }
                });
                ui.add_space(4.0);
                ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0_f32, th.popup_border));
                egui::ScrollArea::vertical().max_height(360.0).auto_shrink([false, true]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    if q.is_empty() {
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            ui.add_space(14.0);
                            ui.label(RichText::new("Начните вводить имя файла или действия").color(th.info_fg));
                        });
                        ui.add_space(10.0);
                    }
                    for (i, (_, _, _, name, detail, icon)) in results.iter().enumerate() {
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 26.0), Sense::click());
                        let bg = rect.shrink2(egui::vec2(6.0, 1.0));
                        if i == se.selected {
                            ui.painter().rect_filled(bg, 4.0_f32, th.sel_bg);
                            resp.scroll_to_me(None);
                        } else if resp.hovered() {
                            ui.painter().rect_filled(bg, 4.0_f32, th.list_hover_bg);
                        }
                        icons::paint(ui, icon, Rect::from_min_size(egui::pos2(rect.left() + 14.0, rect.top()), egui::vec2(16.0, rect.height())), 16.0);
                        let r = ui.painter().text(egui::pos2(rect.left() + 38.0, rect.center().y), Align2::LEFT_CENTER, name, egui::FontId::proportional(13.0), th.fg);
                        ui.painter().text(egui::pos2(r.right() + 10.0, rect.center().y), Align2::LEFT_CENTER, detail, egui::FontId::proportional(12.0), th.info_fg);
                        if resp.clicked() {
                            chosen = Some(i);
                        }
                    }
                    ui.add_space(4.0);
                });
            });
            ui.painter().set(bg_idx, egui::Shape::Vec(fx::popup_shapes(fr.response.rect, 12.0, th.popup_bg, th.popup_border, th.dark)));
        });
        // Клик вне окна закрывает его.
        if ctx.input(|i| i.pointer.any_pressed()) && !area.response.rect.contains(ctx.input(|i| i.pointer.interact_pos()).unwrap_or_default()) {
            close = true;
        }
        if let Some(i) = chosen {
            if let Some((_, action, path, ..)) = results.get(i).cloned() {
                self.search = None;
                if let Some(p) = path {
                    self.open_file(&p);
                } else if let Some(a) = action {
                    self.run_action(ctx, a);
                }
                return;
            }
        }
        if close {
            self.search = None;
        }
    }

    /// Окно настроек как в IntelliJ: поиск и дерево разделов слева, страница справа, кнопки внизу.
    fn settings_window(&mut self, ctx: &egui::Context, th: &Theme) {
        if !self.settings_open {
            return;
        }
        // (раздел, страница, заголовок-путь, ключевые слова для поиска)
        const PAGES: &[(&str, &str, &str, &str)] = &[
            ("Appearance & Behavior", "Appearance", "Appearance & Behavior › Appearance", "тема theme accent акцент цвет islands dark light"),
            ("Editor", "Font", "Editor › Font", "шрифт font size размер толщина weight сглаживание antialiasing"),
            ("Editor", "Color Scheme", "Editor › Color Scheme", "цвет схема scheme rainbow радужные скобки отступы"),
            ("Tools", "AI Agent", "Tools › AI Agent", "ai agent агент api ключ key модель model claude anthropic openai ollama openrouter"),
        ];
        let mut close = false;
        let size = egui::vec2(820.0, 540.0).min(ctx.screen_rect().size() - egui::vec2(60.0, 60.0));
        egui::Window::new("Settings")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .fixed_size(size)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .frame(Frame::window(&ctx.style()).inner_margin(Margin::same(0.0)).fill(th.popup_bg).rounding(10.0_f32))
            .show(ctx, |ui| {
                ui.set_min_size(size);
                // Заголовок окна.
                ui.horizontal(|ui| {
                    ui.set_height(40.0);
                    ui.add_space(16.0);
                    ui.label(RichText::new("Settings").font(theme::semibold(13.0)).color(th.fg));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(8.0);
                        if icon_button(ui, "general_close", 28.0, 16.0, false, true, th).on_hover_text("Закрыть  Esc").clicked() {
                            close = true;
                        }
                    });
                });
                ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0_f32, th.popup_border));
                let body_h = size.y - 40.0 - 56.0;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                    // Левая колонка: поиск + дерево разделов.
                    let left = egui::vec2(230.0, body_h);
                    ui.allocate_ui_with_layout(left, Layout::top_down(Align::Min), |ui| {
                        let r = ui.max_rect();
                        ui.painter().rect_filled(r, 0.0_f32, th.island_bg);
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            ui.add_space(10.0);
                            ui.add(icons::image("general_search", 16.0));
                            ui.add_space(6.0);
                            ui.add(egui::TextEdit::singleline(&mut self.settings_filter).hint_text("Поиск").desired_width(180.0));
                        });
                        ui.add_space(8.0);
                        let filter = self.settings_filter.to_lowercase();
                        let mut last_group = "";
                        for (i, (group, page, title, kw)) in PAGES.iter().enumerate() {
                            if !filter.is_empty() && !title.to_lowercase().contains(&filter) && !kw.contains(&filter) {
                                continue;
                            }
                            if *group != last_group {
                                last_group = group;
                                ui.horizontal(|ui| {
                                    ui.add_space(14.0);
                                    ui.add(icons::image("general_chevronDown", 12.0).tint(th.info_fg));
                                    ui.add_space(4.0);
                                    ui.label(RichText::new(*group).color(th.fg));
                                });
                                ui.add_space(2.0);
                            }
                            let (rect, resp) = ui.allocate_exact_size(egui::vec2(left.x, 26.0), Sense::click());
                            let bg = rect.shrink2(egui::vec2(6.0, 1.0));
                            if self.settings_page == i as u8 {
                                ui.painter().rect_filled(bg, 4.0_f32, th.sel_bg);
                            } else if resp.hovered() {
                                ui.painter().rect_filled(bg, 4.0_f32, th.list_hover_bg);
                            }
                            ui.painter().text(egui::pos2(rect.left() + 40.0, rect.center().y), Align2::LEFT_CENTER, *page, egui::FontId::proportional(13.0), th.fg);
                            if resp.clicked() {
                                self.settings_page = i as u8;
                            }
                        }
                    });
                    ui.painter().vline(ui.cursor().left(), ui.max_rect().y_range(), Stroke::new(1.0_f32, th.popup_border));
                    // Правая колонка: страница.
                    ui.allocate_ui_with_layout(egui::vec2(size.x - left.x, body_h), Layout::top_down(Align::Min), |ui| {
                        egui::Frame::none().inner_margin(Margin::symmetric(20.0, 14.0)).show(ui, |ui| {
                            let page = self.settings_page.min(PAGES.len() as u8 - 1);
                            ui.label(RichText::new(PAGES[page as usize].2).color(th.info_fg));
                            ui.add_space(16.0);
                            self.settings_page_rows(ui, ctx, th, page);
                        });
                    });
                });
                // Нижняя панель с кнопками.
                ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0_f32, th.popup_border));
                ui.horizontal(|ui| {
                    ui.set_height(56.0);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(16.0);
                        if primary_button(ui, "OK", th).clicked() {
                            close = true;
                        }
                        ui.add_space(8.0);
                        if secondary_button(ui, "Cancel", th).clicked() {
                            close = true;
                        }
                    });
                });
            });
        if close || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.settings_open = false;
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context, th: &Theme) {
        let Some(d) = self.dialog.as_mut() else { return };
        let mut cancel = false;
        let mut confirm = false;
        let (title, icon) = match d {
            Dialog::NewClass { .. } => ("New Java Class", "nodes_class"),
            Dialog::NewFile { .. } => ("New File", "fileTypes_text"),
            Dialog::NewFolder { .. } => ("New Directory", "nodes_folder"),
            Dialog::Delete { .. } => ("Delete", "general_close"),
        };
        egui::Window::new(title).collapsible(false).resizable(false).anchor(Align2::CENTER_TOP, [0.0, 120.0]).show(ctx, |ui| {
            ui.set_min_width(360.0);
            match d {
                Dialog::NewClass { name, .. } | Dialog::NewFile { name, .. } | Dialog::NewFolder { name, .. } => {
                    ui.horizontal(|ui| {
                        ui.add(icons::image(icon, 16.0));
                        let r = ui.add(egui::TextEdit::singleline(name).hint_text("Name").desired_width(320.0));
                        r.request_focus();
                        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            confirm = true;
                        }
                    });
                }
                Dialog::Delete { path } => {
                    ui.label(format!("Удалить «{}» безвозвратно?", path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()));
                    ui.label(RichText::new(path.display().to_string()).color(th.info_fg).small());
                }
            }
            ui.add_space(10.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if primary_button(ui, "OK", th).clicked() {
                    confirm = true;
                }
                if secondary_button(ui, "Cancel", th).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                    cancel = true;
                }
            });
        });
        if confirm {
            let d = self.dialog.take().unwrap();
            if let Err(e) = self.apply_dialog(d) {
                self.status = format!("Ошибка: {e}");
            }
        } else if cancel {
            self.dialog = None;
        }
    }
}

/// Пункт меню: иконка, текст, сочетание клавиш справа.
pub(super) fn row(ui: &mut Ui, icon: Option<&str>, text: &str, shortcut: &str) -> bool {
    let b = match icon {
        Some(i) => egui::Button::image_and_text(icons::image(i, 16.0), text),
        None => egui::Button::image_and_text(icons::image("general_add", 16.0).tint(Color32::TRANSPARENT), text),
    };
    ui.add(b.shortcut_text(shortcut).frame(false).min_size(egui::vec2(ui.available_width(), 26.0))).clicked()
}

fn project_row(ui: &mut Ui, name: &str, path: &str, th: &Theme) -> Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 44.0), Sense::click());
    let hov = fx::hover_t(ui.ctx(), resp.id, resp.hovered());
    if hov > 0.0 {
        // Подсветка строки: градиент от акцента к прозрачному + сдвиг содержимого вправо.
        fx::gradient_rect(ui.painter(), rect, 8.0, th.accent.gamma_multiply(0.22 * hov), th.list_hover_bg.gamma_multiply(hov), 0.0);
    }
    let shift = 4.0 * fx::ease_out(hov);
    let sq = Rect::from_min_size(egui::pos2(rect.left() + 8.0 + shift, rect.center().y - 14.0), Vec2::splat(28.0));
    let (a, b) = gradient_pair(project_color(name));
    fx::gradient_rect(ui.painter(), sq, 7.0, a, b, 45.0);
    ui.painter().text(sq.center(), Align2::CENTER_CENTER, initials(name), theme::semibold(12.0), Color32::WHITE);
    ui.painter().text(egui::pos2(sq.right() + 10.0, rect.center().y - 8.0), Align2::LEFT_CENTER, name, theme::semibold(13.0), th.fg);
    ui.painter().text(egui::pos2(sq.right() + 10.0, rect.center().y + 9.0), Align2::LEFT_CENTER, path, egui::FontId::proportional(12.0), th.info_fg);
    resp
}

fn status_widget(ui: &mut Ui, text: &str, th: &Theme) -> Response {
    let font = egui::FontId::proportional(12.5);
    let w = ui.fonts(|f| f.layout_no_wrap(text.to_string(), font.clone(), th.fg).size().x) + 14.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 24.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 4.0_f32, th.hover_bg);
    }
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, font, th.status_widget_fg);
    resp
}

fn nav_segment(ui: &mut Ui, icon: Option<&str>, text: &str, th: &Theme) -> Response {
    let font = egui::FontId::proportional(12.5);
    let tw = ui.fonts(|f| f.layout_no_wrap(text.to_string(), font.clone(), th.fg).size().x);
    let w = tw + 10.0 + if icon.is_some() { 20.0 } else { 0.0 };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 24.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 4.0_f32, th.hover_bg);
    }
    let mut x = rect.left() + 5.0;
    if let Some(i) = icon {
        // Значок модуля у IntelliJ — маленький квадрат 8×8, остальные 14 px.
        let sz = if i == "nodes_module8x8" { 8.0 } else { 14.0 };
        icons::paint(ui, i, Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(16.0, rect.height())), sz);
        x += 20.0;
    }
    ui.painter().text(egui::pos2(x, rect.center().y), Align2::LEFT_CENTER, text, font, th.status_widget_fg);
    resp
}

/// Подсказки в пустом редакторе, как в IntelliJ.
fn empty_editor_hints(ui: &mut Ui, th: &Theme) {
    // Как в IntelliJ: блок подсказок выровнен по левому краю, действие — светлым, сочетание — серым.
    let rect = ui.max_rect();
    let lines = [
        ("Search Everywhere", "Double Shift"),
        ("Go to File", "Ctrl+Shift+N"),
        ("Recent Files", "Ctrl+E"),
        ("Project View", "Alt+1"),
        ("Drop files here to open them", ""),
    ];
    let font = egui::FontId::proportional(14.5);
    let name_color = fx::lerp(th.fg, th.info_fg, 0.15);
    let widest = lines
        .iter()
        .map(|(a, b)| ui.fonts(|f| f.layout_no_wrap(format!("{a}  {b}"), font.clone(), th.fg).size().x))
        .fold(0.0_f32, f32::max);
    let x = rect.center().x - widest / 2.0;
    let mut y = rect.center().y - lines.len() as f32 * 18.0;
    for (a, b) in lines {
        let r = ui.painter().text(egui::pos2(x, y), Align2::LEFT_CENTER, a, font.clone(), name_color);
        if !b.is_empty() {
            ui.painter().text(egui::pos2(r.right() + 10.0, y), Align2::LEFT_CENTER, b, font.clone(), th.info_fg);
        }
        y += 36.0;
    }
}
