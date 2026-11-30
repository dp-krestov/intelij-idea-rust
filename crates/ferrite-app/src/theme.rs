//! Тема оформления: цвета берутся из настоящих тем IntelliJ (Islands Dark/Light, 2025.3)
//! через [`crate::ijtheme`], шрифты — Inter (интерфейс) и JetBrains Mono (редактор), как в IntelliJ.

use std::sync::{Arc, RwLock};

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId, Rounding, Stroke, TextStyle};
use ferrite_core::lexer::TokenKind;

use crate::ijtheme::{EditorScheme, TextAttr, UiTheme};

/// Все цвета и размеры, которые нужны интерфейсу (вычисляются один раз при смене темы).
#[allow(dead_code)]
pub struct Theme {
    pub dark: bool,
    pub name: String,
    // --- окно и "острова"
    pub main_bg: Color32,
    pub toolbar_bg: Color32,
    pub island_bg: Color32,
    pub island_radius: f32,
    pub island_gap: f32,
    pub stripe_bg: Color32,
    pub status_bg: Color32,
    // --- текст и состояния
    pub fg: Color32,
    pub info_fg: Color32,
    pub disabled_fg: Color32,
    pub sel_bg: Color32,
    pub sel_inactive_bg: Color32,
    pub hover_bg: Color32,
    pub pressed_bg: Color32,
    pub list_hover_bg: Color32,
    pub accent: Color32,
    pub separator: Color32,
    pub border: Color32,
    pub link: Color32,
    pub modified_fg: Color32,
    // --- полоски инструментов
    pub stripe_fg: Color32,
    pub stripe_sel_bg: Color32,
    pub stripe_sel_fg: Color32,
    pub stripe_hover_bg: Color32,
    // --- вкладки редактора
    pub tab_sel_bg: Color32,
    pub tab_sel_border: Color32,
    pub tab_sel_inactive_bg: Color32,
    pub tab_sel_inactive_border: Color32,
    pub tab_hover_bg: Color32,
    // --- всплывающие окна
    pub popup_bg: Color32,
    pub popup_border: Color32,
    pub tooltip_bg: Color32,
    pub tooltip_fg: Color32,
    pub tooltip_border: Color32,
    pub field_bg: Color32,
    pub field_border: Color32,
    pub button_default_bg: Color32,
    pub button_default_fg: Color32,
    pub button_border: Color32,
    pub status_widget_fg: Color32,
    pub tree_row_h: f32,
    // --- редактор (из цветовой схемы)
    pub scheme: EditorScheme,
    pub editor_bg: Color32,
    pub text: Color32,
    pub gutter_fg: Color32,
    pub gutter_caret_fg: Color32,
    pub caret_row: Color32,
    pub caret: Color32,
    pub selection: Color32,
    pub error: Color32,
    pub warning: Color32,
    pub error_stripe: Color32,
    pub warning_stripe: Color32,
    pub wrong_ref: Color32,
    pub under_caret_bg: Color32,
    pub indent_guide: Color32,
    pub run_green: Color32,
    pub console_err: Color32,
    /// Второй цвет градиента акцента.
    pub accent2: Color32,
    pub accent_index: u8,
}

static CURRENT: RwLock<Option<Arc<Theme>>> = RwLock::new(None);
static ACCENT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Акцентные градиенты: (название, (начало, конец)).
pub const ACCENTS: &[(&str, ((u8, u8, u8), (u8, u8, u8)))] = &[
    // Как в IntelliJ: сплошной синий акцент (по умолчанию).
    ("IntelliJ", ((0x38, 0x71, 0xE1), (0x38, 0x71, 0xE1))),
    ("Ocean", ((0x38, 0x71, 0xE1), (0x8A, 0x5C, 0xF5))),
    ("Violet", ((0x8A, 0x5C, 0xF5), (0xE0, 0x4F, 0x9E))),
    ("Sunset", ((0xE0, 0x6C, 0x2B), (0xE0, 0xB1, 0x2B))),
    ("Aurora", ((0x22, 0xA0, 0x6B), (0x2B, 0xB5, 0xC9))),
    ("Peach", ((0xE0, 0x4F, 0x7A), (0xF2, 0x99, 0x4A))),
];

/// Режимы сглаживания текста: (название, гамма покрытия глифов).
pub const TEXT_AA: &[(&str, f32)] = &[("Чёткое", 0.42), ("Жирное", 0.34), ("Тонкое (как в egui)", 0.55)];
static TEXT_AA_IDX: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub fn set_text_aa(idx: u8) {
    TEXT_AA_IDX.store(idx, std::sync::atomic::Ordering::Relaxed);
}

/// Радужные скобки и направляющие отступов (в IntelliJ по умолчанию выключено — серые направляющие).
static RAINBOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_rainbow(on: bool) {
    RAINBOW.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn rainbow_enabled() -> bool {
    RAINBOW.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_accent(idx: u8) {
    ACCENT.store(idx, std::sync::atomic::Ordering::Relaxed);
}

/// Текущая тема (дёшево: клон Arc).
pub fn current() -> Arc<Theme> {
    CURRENT.read().unwrap().clone().unwrap_or_else(|| Arc::new(Theme::build(true)))
}

impl Theme {
    pub fn build(dark: bool) -> Theme {
        let ui = UiTheme::builtin(dark);
        let scheme = EditorScheme::builtin(&ui.editor_scheme, dark);
        let c = |k: &str, f: &str| ui.color(k, f);
        let sc = |k: &str, f: &str| scheme.color(k).unwrap_or_else(|| crate::ijtheme::parse_color(f).unwrap());
        let main_bg = c("MainWindow.background", if dark { "#26282C" } else { "#EBECF0" });
        let island_bg = c("ToolWindow.background", if dark { "#191A1C" } else { "#F7F8FA" });
        let errors = scheme.attr("ERRORS_ATTRIBUTES");
        let warnings = scheme.attr("WARNING_ATTRIBUTES");
        let editor_bg = scheme.text_bg();
        Theme {
            dark,
            name: ui.name.clone(),
            main_bg,
            toolbar_bg: c("MainToolbar.background", "#26282C"),
            island_bg,
            island_radius: ui.number("Island.arc", 20.0) / 2.0,
            island_gap: ui.number("Island.borderWidth", 6.0),
            stripe_bg: c("ToolWindow.Stripe.background", "#26282C"),
            status_bg: c("StatusBar.background", "#26282C"),
            fg: c("Label.foreground", if dark { "#D1D3D9" } else { "#000000" }),
            info_fg: c("Label.infoForeground", "#73767C"),
            disabled_fg: c("Label.disabledForeground", "#5F6269"),
            sel_bg: c("Tree.selectionBackground", "#2A4371"),
            sel_inactive_bg: c("Tree.selectionInactiveBackground", "#33353B"),
            hover_bg: c("ActionButton.hoverBackground", "#FFFFFF17"),
            pressed_bg: c("ActionButton.pressedBackground", "#FFFFFF29"),
            list_hover_bg: c("List.hoverBackground", "#FFFFFF10"),
            accent: c("Component.focusColor", "#3871E1"),
            separator: c("Separator.separatorColor", "#33353B"),
            border: c("Borders.color", "#26282C"),
            link: c("Link.activeForeground", if dark { "#548AF7" } else { "#2E55A3" }),
            modified_fg: c("Tree.modifiedItemForeground", "#71A1FE"),
            stripe_fg: c("ToolWindow.Button.foreground", "#9FA2A8"),
            stripe_sel_bg: c("ToolWindow.Button.selectedBackground", "#3871E1"),
            stripe_sel_fg: c("ToolWindow.Button.selectedForeground", "#FFFFFF"),
            stripe_hover_bg: c("ToolWindow.Button.hoverBackground", "#FFFFFF17"),
            tab_sel_bg: c("EditorTabs.underlinedTabBackground", "#233558"),
            tab_sel_border: c("EditorTabs.underlinedBorderColor", "#2E4D89"),
            tab_sel_inactive_bg: c("EditorTabs.inactiveUnderlinedTabBackground", "#26282C"),
            tab_sel_inactive_border: c("EditorTabs.inactiveUnderlinedTabBorderColor", "#40434A"),
            tab_hover_bg: c("EditorTabs.hoverBackground", "#FFFFFF17"),
            popup_bg: c("Popup.background", "#26282C"),
            popup_border: c("Popup.borderColor", "#33353B"),
            tooltip_bg: c("Editor.ToolTip.background", "#26282C"),
            tooltip_fg: c("Editor.ToolTip.foreground", "#DFE1E5"),
            tooltip_border: c("Editor.ToolTip.border", "#33353B"),
            field_bg: c("TextField.background", if dark { "#191A1C" } else { "#FFFFFF" }),
            field_border: c("Component.borderColor", "#40434A"),
            button_default_bg: c("Button.default.startBackground", "#3871E1"),
            button_default_fg: c("Button.default.foreground", "#FFFFFF"),
            button_border: c("Button.startBorderColor", "#40434A"),
            status_widget_fg: c("StatusBar.Widget.foreground", "#9FA2A8"),
            tree_row_h: ui.number("Tree.rowHeight", 24.0),
            editor_bg,
            text: scheme.text_fg(),
            gutter_fg: sc("LINE_NUMBERS_COLOR", "4B5059"),
            gutter_caret_fg: sc("LINE_NUMBER_ON_CARET_ROW_COLOR", "A1A3AB"),
            caret_row: sc("CARET_ROW_COLOR", "1F2024"),
            caret: sc("CARET_COLOR", "CED0D6"),
            selection: sc("SELECTION_BACKGROUND", "214283"),
            error: errors.effect.unwrap_or(Color32::from_rgb(0xF5, 0x00, 0x00)),
            warning: warnings.effect.unwrap_or(Color32::from_rgb(0xF2, 0xC5, 0x5C)),
            error_stripe: errors.stripe.or(errors.effect).unwrap_or(Color32::from_rgb(0xD6, 0x4D, 0x5B)),
            warning_stripe: warnings.stripe.or(warnings.effect).unwrap_or(Color32::from_rgb(0xC2, 0x9E, 0x4A)),
            wrong_ref: scheme.attr("WRONG_REFERENCES_ATTRIBUTES").fg.unwrap_or(Color32::from_rgb(0xF7, 0x54, 0x64)),
            under_caret_bg: scheme.attr("IDENTIFIER_UNDER_CARET_ATTRIBUTES").bg.unwrap_or(Color32::from_rgb(0x37, 0x3B, 0x39)),
            indent_guide: sc("INDENT_GUIDE", "323438"),
            run_green: if dark { Color32::from_rgb(0x5F, 0xB8, 0x65) } else { Color32::from_rgb(0x20, 0x8A, 0x3C) },
            console_err: scheme.attr("CONSOLE_ERROR_OUTPUT").fg.unwrap_or(if dark {
                Color32::from_rgb(0xF7, 0x54, 0x64)
            } else {
                Color32::from_rgb(0xE5, 0x1A, 0x1A)
            }),
            scheme,
            accent2: Color32::from_rgb(0x8A, 0x5C, 0xF5),
            accent_index: 0,
        }
        .with_accent(ACCENT.load(std::sync::atomic::Ordering::Relaxed))
    }

    /// Акцент: пара цветов для градиентов (кнопки, выделение, свечения, индикатор прогресса).
    /// 0 — синий IntelliJ (выделение списков остаётся как в теме), остальные перекрашивают акценты.
    fn with_accent(mut self, idx: u8) -> Theme {
        let (a, b) = ACCENTS[(idx as usize).min(ACCENTS.len() - 1)].1;
        let (a, b) = (Color32::from_rgb(a.0, a.1, a.2), Color32::from_rgb(b.0, b.1, b.2));
        self.accent_index = idx;
        self.accent2 = b;
        if idx != 0 {
            let lerp = crate::fx::lerp;
            self.accent = a;
            self.stripe_sel_bg = a;
            self.button_default_bg = a;
            self.sel_bg = lerp(self.island_bg, a, if self.dark { 0.38 } else { 0.25 });
            self.tab_sel_bg = lerp(self.editor_bg, a, if self.dark { 0.24 } else { 0.14 });
            self.tab_sel_border = lerp(self.editor_bg, a, 0.55);
            self.link = lerp(a, Color32::WHITE, if self.dark { 0.25 } else { 0.0 });
        }
        self
    }

    /// Радужная палитра для пар скобок и направляющих отступов (по уровню вложенности).
    pub fn rainbow(&self) -> [Color32; 5] {
        if self.dark {
            [
                Color32::from_rgb(0xE5, 0xC0, 0x7B),
                Color32::from_rgb(0xC6, 0x78, 0xDD),
                Color32::from_rgb(0x56, 0xB6, 0xC2),
                Color32::from_rgb(0x61, 0xAF, 0xEF),
                Color32::from_rgb(0x98, 0xC3, 0x79),
            ]
        } else {
            [
                Color32::from_rgb(0xB0, 0x7D, 0x0B),
                Color32::from_rgb(0x8E, 0x44, 0xAD),
                Color32::from_rgb(0x0E, 0x8A, 0x9A),
                Color32::from_rgb(0x1F, 0x6F, 0xD1),
                Color32::from_rgb(0x3C, 0x8D, 0x2F),
            ]
        }
    }

    pub fn attr(&self, key: &str) -> TextAttr {
        self.scheme.attr(key)
    }

    /// Цвет и курсив для токена Java (ключи цветовой схемы IntelliJ).
    pub fn token(&self, kind: TokenKind) -> (Color32, bool) {
        let key = match kind {
            TokenKind::Keyword | TokenKind::PrimitiveType | TokenKind::Literal => "JAVA_KEYWORD",
            TokenKind::String | TokenKind::TextBlock | TokenKind::Char => "JAVA_STRING",
            TokenKind::Number => "JAVA_NUMBER",
            TokenKind::LineComment => "JAVA_LINE_COMMENT",
            TokenKind::BlockComment => "JAVA_BLOCK_COMMENT",
            TokenKind::DocComment => "JAVA_DOC_COMMENT",
            TokenKind::Annotation => "ANNOTATION_NAME_ATTRIBUTES",
            TokenKind::Operator => "DEFAULT_OPERATION_SIGN",
            TokenKind::Punct => "DEFAULT_BRACES",
            _ => "TEXT",
        };
        let a = self.attr(key);
        (a.fg.unwrap_or(self.text), a.italic)
    }
}

/// Применяет тему: цвета виджетов egui, шрифты, размеры.
pub fn apply(ctx: &egui::Context, dark: bool, font_size: f32) {
    let t = Theme::build(dark);
    install_fonts(ctx);

    let th = if dark { egui::Theme::Dark } else { egui::Theme::Light };
    ctx.set_theme(th);
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = t.main_bg;
    // Всплывающие окна и меню непрозрачные, как в IntelliJ.
    v.window_fill = t.popup_bg;
    v.window_stroke = Stroke::new(1.0_f32, t.popup_border);
    v.window_rounding = Rounding::same(8.0);
    v.menu_rounding = Rounding::same(8.0);
    v.window_shadow = egui::epaint::Shadow { offset: egui::vec2(0.0, 8.0), blur: 24.0, spread: 0.0, color: Color32::from_black_alpha(if dark { 110 } else { 45 }) };
    v.popup_shadow = egui::epaint::Shadow { offset: egui::vec2(0.0, 6.0), blur: 18.0, spread: 0.0, color: Color32::from_black_alpha(if dark { 100 } else { 40 }) };
    v.extreme_bg_color = t.field_bg;
    v.faint_bg_color = t.list_hover_bg;
    v.code_bg_color = t.editor_bg;
    v.override_text_color = Some(t.fg);
    v.hyperlink_color = t.link;
    v.selection.bg_fill = t.selection;
    // Рамка поля ввода в фокусе — акцентом, как в IntelliJ.
    v.selection.stroke = Stroke::new(1.5_f32, t.accent);
    v.text_cursor.stroke = Stroke::new(2.0_f32, t.caret);
    // Мигающий курсор, как в IntelliJ (500 мс).
    v.text_cursor.blink = true;
    v.text_cursor.on_duration = 0.5;
    v.text_cursor.off_duration = 0.5;
    v.error_fg_color = t.error;
    v.warn_fg_color = t.warning;
    v.striped = false;

    let r = Rounding::same(4.0);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = t.island_bg;
    w.noninteractive.weak_bg_fill = t.island_bg;
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, t.separator);
    w.noninteractive.fg_stroke = Stroke::new(1.0_f32, t.fg);
    w.noninteractive.rounding = r;
    w.inactive.bg_fill = t.field_bg;
    w.inactive.weak_bg_fill = Color32::TRANSPARENT;
    w.inactive.bg_stroke = Stroke::new(1.0_f32, t.button_border);
    w.inactive.fg_stroke = Stroke::new(1.0_f32, t.fg);
    w.inactive.rounding = r;
    w.hovered.bg_fill = t.hover_bg;
    // Наведение на пункт меню/списка — синее выделение, как в IntelliJ.
    w.hovered.weak_bg_fill = t.sel_bg;
    w.hovered.bg_stroke = Stroke::new(1.0_f32, t.button_border);
    w.hovered.fg_stroke = Stroke::new(1.0_f32, t.fg);
    w.hovered.rounding = r;
    w.hovered.expansion = 0.0;
    w.active.bg_fill = t.pressed_bg;
    w.active.weak_bg_fill = t.pressed_bg;
    w.active.bg_stroke = Stroke::new(1.0_f32, t.accent);
    w.active.fg_stroke = Stroke::new(1.0_f32, t.fg);
    w.active.rounding = r;
    w.active.expansion = 0.0;
    w.open.bg_fill = t.pressed_bg;
    w.open.weak_bg_fill = t.hover_bg;
    w.open.bg_stroke = Stroke::NONE;
    w.open.fg_stroke = Stroke::new(1.0_f32, t.fg);
    w.open.rounding = r;

    let mut style = (*ctx.style_of(th)).clone();
    style.visuals = v;
    let ui = 13.0;
    style.text_styles = [
        (TextStyle::Small, FontId::new(ui - 2.0, FontFamily::Proportional)),
        (TextStyle::Body, FontId::new(ui, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(ui, FontFamily::Proportional)),
        (TextStyle::Heading, FontId::new(ui + 3.0, FontFamily::Name("semibold".into()))),
        (TextStyle::Monospace, FontId::new(font_size, FontFamily::Monospace)),
    ]
    .into();
    style.spacing.item_spacing = egui::vec2(6.0, 4.0);
    style.spacing.button_padding = egui::vec2(8.0, 5.0);
    style.spacing.interact_size.y = 24.0;
    style.spacing.menu_margin = egui::Margin::same(6.0);
    style.spacing.window_margin = egui::Margin::same(12.0);
    style.spacing.scroll = egui::style::ScrollStyle::floating();
    // Тонкие скруглённые полосы прокрутки, проявляются при наведении (как в IntelliJ).
    style.spacing.scroll.bar_width = 7.0;
    style.spacing.scroll.floating_width = 3.0;
    style.spacing.scroll.dormant_handle_opacity = 0.35;
    style.spacing.scroll.active_handle_opacity = 0.6;
    style.spacing.scroll.interact_handle_opacity = 0.85;
    style.spacing.scroll.foreground_color = true;
    style.interaction.tooltip_delay = 0.4;
    style.visuals.interact_cursor = Some(egui::CursorIcon::Default);
    ctx.set_style_of(th, style);

    *CURRENT.write().unwrap() = Some(Arc::new(t));
}

/// Толщина шрифтов: 0 — обычная (как в IntelliJ, по умолчанию), 1 — средняя.
static FONT_WEIGHT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
/// Хинтинг DirectWrite (Windows): 0 — Natural Symmetric, 1 — GDI Classic.
static HINT_MODE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub fn set_font_weight(idx: u8) {
    FONT_WEIGHT.store(idx, std::sync::atomic::Ordering::Relaxed);
}

pub fn set_hint_mode(idx: u8) {
    HINT_MODE.store(idx, std::sync::atomic::Ordering::Relaxed);
    crate::textraster::set_mode(idx);
}

fn install_fonts(ctx: &egui::Context) {
    // Атлас шрифтов пересобирается только при смене сглаживания, толщины или хинтинга.
    static LOADED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(u64::MAX);
    let hinted = crate::textraster::available();
    let mut gamma = TEXT_AA[(TEXT_AA_IDX.load(std::sync::atomic::Ordering::Relaxed) as usize).min(TEXT_AA.len() - 1)].1;
    if hinted {
        // Глифы с хинтингом уже "попадают в пиксели" — усиливать покрытие почти не нужно.
        gamma = (gamma + 0.43).min(1.0);
    }
    if let Some(g) = std::env::var("FERRITE_TEXT_GAMMA").ok().and_then(|v| v.parse::<f32>().ok()) {
        gamma = g; // для подбора на снимках
    }
    let medium = FONT_WEIGHT.load(std::sync::atomic::Ordering::Relaxed) == 1;
    let hint = std::env::var("FERRITE_HINT").ok().and_then(|v| v.parse::<u8>().ok()).unwrap_or_else(|| HINT_MODE.load(std::sync::atomic::Ordering::Relaxed));
    let key = ((gamma.to_bits() as u64) << 8) | ((medium as u64) << 1) | hint as u64;
    if LOADED.swap(key, std::sync::atomic::Ordering::Relaxed) == key {
        return;
    }
    egui_glow::set_text_gamma(if medium && !hinted { gamma + 0.08 } else { gamma });
    // Целые ширины символов: ровные интервалы и чёткий моноширинный текст (как в IntelliJ).
    egui::epaint::text::set_round_advances(true);
    crate::textraster::install();
    crate::textraster::set_mode(hint);

    let mut fonts = FontDefinitions::default();
    // Маркер: другие определения шрифтов => egui перестроит атлас (и глифы растеризуются заново).
    fonts.font_data.insert(format!("marker-{key}"), FontData::from_static(include_bytes!("../assets/fonts/inter-latin-400.ttf")));
    let mut add = |name: &str, bytes: &'static [u8]| {
        crate::textraster::register(name, bytes);
        fonts.font_data.insert(name.to_owned(), FontData::from_static(bytes));
    };
    if medium {
        add("inter-body", include_bytes!("../assets/fonts/inter-latin-500.ttf"));
        add("inter-body-ext", include_bytes!("../assets/fonts/inter-latin-ext-500.ttf"));
        add("inter-body-cyr", include_bytes!("../assets/fonts/inter-cyrillic-500.ttf"));
        add("jbmono", include_bytes!("../assets/fonts/JetBrainsMono-Medium.ttf"));
    } else {
        add("inter-body", include_bytes!("../assets/fonts/inter-latin-400.ttf"));
        add("inter-body-ext", include_bytes!("../assets/fonts/inter-latin-ext-400.ttf"));
        add("inter-body-cyr", include_bytes!("../assets/fonts/inter-cyrillic-400.ttf"));
        add("jbmono", include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"));
    }
    add("inter-600", include_bytes!("../assets/fonts/inter-latin-600.ttf"));
    add("inter-600-ext", include_bytes!("../assets/fonts/inter-latin-ext-600.ttf"));
    add("inter-600-cyr", include_bytes!("../assets/fonts/inter-cyrillic-600.ttf"));
    add("jbmono-bold", include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf"));

    let defaults_prop = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let defaults_mono = fonts.families.get(&FontFamily::Monospace).cloned().unwrap_or_default();
    let chain = |first: &[&str], rest: &[String]| -> Vec<String> {
        first.iter().map(|s| s.to_string()).chain(rest.iter().cloned()).collect()
    };
    fonts.families.insert(FontFamily::Proportional, chain(&["inter-body", "inter-body-ext", "inter-body-cyr"], &defaults_prop));
    fonts.families.insert(FontFamily::Name("semibold".into()), chain(&["inter-600", "inter-600-ext", "inter-600-cyr"], &defaults_prop));
    fonts.families.insert(FontFamily::Monospace, chain(&["jbmono"], &defaults_mono));
    fonts.families.insert(FontFamily::Name("mono-bold".into()), chain(&["jbmono-bold", "jbmono"], &defaults_mono));
    ctx.set_fonts(fonts);
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}
