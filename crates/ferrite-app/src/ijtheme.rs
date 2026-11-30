//! Загрузка тем IntelliJ «как есть»:
//! * UI-тема `*.theme.json` — палитра `colors`, вложенные ключи `ui`, `*`-ключи, наследование `parentTheme`;
//! * цветовая схема редактора `*.xml`/`*.icls` — `<option name=... value=...>`, атрибуты с `baseAttributes`.
//!
//! Встроены Islands Dark/Light (по умолчанию в IntelliJ 2025.3) и New UI Dark/Light из intellij-community
//! (Apache 2.0). Тот же код загружает темы из плагинов (уровень L1 плана совместимости).

use std::collections::HashMap;

use eframe::egui::Color32;

/// Встроенные темы: (имя темы, содержимое). Имена совпадают с полем `name`/`parentTheme`.
const THEMES: &[(&str, &str)] = &[
    ("Islands Dark", include_str!("../assets/themes/ManyIslandsDark.theme.json")),
    ("Islands Light", include_str!("../assets/themes/ManyIslandsLight.theme.json")),
    ("ExperimentalDark", include_str!("../assets/themes/expUI_dark.theme.json")),
    ("ExperimentalLight", include_str!("../assets/themes/expUI_light.theme.json")),
    ("ExperimentalLightWithLightHeader", include_str!("../assets/themes/expUI_light_with_light_header.theme.json")),
];

const SCHEMES: &[(&str, &str)] = &[
    ("Islands Dark", include_str!("../assets/themes/IslandSchemeDark.xml")),
    ("Dark", include_str!("../assets/themes/expUI_darkScheme.xml")),
    ("Light", include_str!("../assets/themes/expUI_lightScheme.xml")),
];

/// Парсинг цвета IntelliJ: `#RRGGBB`, `#RRGGBBAA` (альфа в конце), `RRGGBB` без `#`.
pub fn parse_color(s: &str) -> Option<Color32> {
    let s = s.trim();
    // В схемах редактора IntelliJ пишет цвет как int в hex без ведущих нулей: "33b3" = #0033B3.
    let padded;
    let h = if !s.starts_with('#') && !s.is_empty() && s.len() < 6 && s.chars().all(|c| c.is_ascii_hexdigit()) {
        padded = format!("{s:0>6}");
        padded.as_str()
    } else {
        s.trim_start_matches('#')
    };
    let v = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok();
    match h.len() {
        6 => Some(Color32::from_rgb(v(0)?, v(2)?, v(4)?)),
        8 => Some(Color32::from_rgba_unmultiplied(v(0)?, v(2)?, v(4)?, v(6)?)),
        3 => {
            let d = |i: usize| u8::from_str_radix(&h[i..i + 1].repeat(2), 16).ok();
            Some(Color32::from_rgb(d(0)?, d(1)?, d(2)?))
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// UI-тема
// ---------------------------------------------------------------------------

#[allow(dead_code)]
pub struct UiTheme {
    pub name: String,
    pub dark: bool,
    pub editor_scheme: String,
    values: HashMap<String, String>,
    palette: HashMap<String, String>,
}

impl UiTheme {
    pub fn builtin(dark: bool) -> UiTheme {
        Self::by_name(if dark { "Islands Dark" } else { "Islands Light" }).expect("встроенная тема")
    }

    pub fn by_name(name: &str) -> Option<UiTheme> {
        let src = THEMES.iter().find(|(n, _)| *n == name)?.1;
        Self::from_json(src, &|parent| THEMES.iter().find(|(n, _)| *n == parent).map(|(_, s)| s.to_string()))
    }

    /// Загружает тему; `resolve_parent` отдаёт JSON родительской темы по имени.
    pub fn from_json(src: &str, resolve_parent: &dyn Fn(&str) -> Option<String>) -> Option<UiTheme> {
        let mut chain: Vec<serde_json::Value> = Vec::new();
        let mut cur: serde_json::Value = serde_json::from_str(src).ok()?;
        for _ in 0..8 {
            let parent = cur.get("parentTheme").and_then(|p| p.as_str()).map(str::to_string);
            chain.push(cur);
            match parent.and_then(|p| resolve_parent(&p)).and_then(|s| serde_json::from_str(&s).ok()) {
                Some(p) => cur = p,
                None => break,
            }
        }
        let top = &chain[0];
        let mut t = UiTheme {
            name: top.get("name").and_then(|v| v.as_str()).unwrap_or("Custom").to_string(),
            dark: top.get("dark").and_then(|v| v.as_bool()).unwrap_or(true),
            editor_scheme: chain
                .iter()
                .find_map(|c| c.get("editorScheme").and_then(|v| v.as_str()))
                .unwrap_or("Dark")
                .to_string(),
            values: HashMap::new(),
            palette: HashMap::new(),
        };
        // Родители первыми, потомок перекрывает.
        for theme in chain.iter().rev() {
            if let Some(c) = theme.get("colors").and_then(|c| c.as_object()) {
                for (k, v) in c {
                    if let Some(s) = v.as_str() {
                        t.palette.insert(k.clone(), s.to_string());
                    }
                }
            }
            if let Some(ui) = theme.get("ui") {
                flatten(ui, String::new(), &mut t.values);
            }
        }
        Some(t)
    }

    fn resolve(&self, v: &str) -> Option<Color32> {
        let mut v = v;
        for _ in 0..8 {
            if let Some(c) = parse_color(v).filter(|_| v.starts_with('#') || v.len() == 6 || v.len() == 8) {
                return Some(c);
            }
            v = self.palette.get(v)?;
        }
        None
    }

    /// Цвет по ключу `Component.property` c поиском по `*.property`.
    pub fn get(&self, key: &str) -> Option<Color32> {
        if let Some(v) = self.values.get(key) {
            if let Some(c) = self.resolve(v) {
                return Some(c);
            }
        }
        let prop = key.rsplit('.').next()?;
        self.values.get(&format!("*.{prop}")).and_then(|v| self.resolve(v))
    }

    pub fn color(&self, key: &str, fallback: &str) -> Color32 {
        self.get(key).unwrap_or_else(|| parse_color(fallback).unwrap_or(Color32::from_rgb(255, 0, 255)))
    }

    pub fn number(&self, key: &str, fallback: f32) -> f32 {
        self.values.get(key).and_then(|v| v.parse().ok()).unwrap_or(fallback)
    }
}

/// `{"ToolWindow": {"Header": {"background": x}}}` → `ToolWindow.Header.background = x`.
fn flatten(v: &serde_json::Value, prefix: String, out: &mut HashMap<String, String>) {
    match v {
        serde_json::Value::Object(m) => {
            for (k, v) in m {
                // Ключи для конкретных ОС (`background[os.mac]`) — оставляем только общие и windows/linux.
                let k = match k.split_once('[') {
                    Some((base, os)) if os.contains("windows") || os.contains("linux") => base,
                    Some(_) => continue,
                    None => k.as_str(),
                };
                let key = if prefix.is_empty() { k.to_string() } else { format!("{prefix}.{k}") };
                flatten(v, key, out);
            }
        }
        serde_json::Value::String(s) => {
            out.insert(prefix, s.clone());
        }
        serde_json::Value::Number(n) => {
            out.insert(prefix, n.to_string());
        }
        serde_json::Value::Bool(b) => {
            out.insert(prefix, b.to_string());
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Цветовая схема редактора
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TextAttr {
    pub fg: Option<Color32>,
    pub bg: Option<Color32>,
    pub bold: bool,
    pub italic: bool,
    pub effect: Option<Color32>,
    /// 1 — подчёркивание, 2 — волна, 3 — зачёркивание, 4 — жирное подчёркивание, 5 — рамка.
    pub effect_type: u8,
    pub stripe: Option<Color32>,
}

#[allow(dead_code)]
pub struct EditorScheme {
    pub name: String,
    colors: HashMap<String, Color32>,
    attrs: HashMap<String, TextAttr>,
    base: HashMap<String, String>,
}

impl EditorScheme {
    pub fn builtin(name: &str, dark: bool) -> EditorScheme {
        let src = SCHEMES
            .iter()
            .find(|(n, _)| *n == name)
            .or_else(|| SCHEMES.iter().find(|(n, _)| *n == if dark { "Islands Dark" } else { "Light" }))
            .unwrap()
            .1;
        Self::from_xml(src, dark).expect("встроенная схема")
    }

    pub fn from_xml(src: &str, dark: bool) -> Option<EditorScheme> {
        let doc = roxmltree::Document::parse(src).ok()?;
        let root = doc.root_element();
        let mut s = EditorScheme {
            name: root.attribute("name").unwrap_or("Custom").to_string(),
            colors: HashMap::new(),
            attrs: HashMap::new(),
            base: HashMap::new(),
        };
        s.defaults(dark);
        for sect in root.children().filter(|n| n.is_element()) {
            match sect.tag_name().name() {
                "colors" => {
                    for o in sect.children().filter(|n| n.has_tag_name("option")) {
                        if let (Some(k), Some(v)) = (o.attribute("name"), o.attribute("value")) {
                            if let Some(c) = parse_color(v) {
                                s.colors.insert(k.to_string(), c);
                            }
                        }
                    }
                }
                "attributes" => {
                    for o in sect.children().filter(|n| n.has_tag_name("option")) {
                        let Some(k) = o.attribute("name") else { continue };
                        if let Some(b) = o.attribute("baseAttributes") {
                            s.base.insert(k.to_string(), b.to_string());
                            s.attrs.remove(k);
                            continue;
                        }
                        let mut a = TextAttr::default();
                        for val in o.children().filter(|n| n.has_tag_name("value")) {
                            for p in val.children().filter(|n| n.has_tag_name("option")) {
                                let v = p.attribute("value").unwrap_or("");
                                match p.attribute("name").unwrap_or("") {
                                    "FOREGROUND" => a.fg = parse_color(v),
                                    "BACKGROUND" => a.bg = parse_color(v),
                                    "EFFECT_COLOR" => a.effect = parse_color(v),
                                    "ERROR_STRIPE_COLOR" => a.stripe = parse_color(v),
                                    "EFFECT_TYPE" => a.effect_type = v.parse().unwrap_or(0),
                                    "FONT_TYPE" => {
                                        let f: u8 = v.parse().unwrap_or(0);
                                        a.bold = f & 1 != 0;
                                        a.italic = f & 2 != 0;
                                    }
                                    _ => {}
                                }
                            }
                        }
                        s.base.remove(k);
                        s.attrs.insert(k.to_string(), a);
                    }
                }
                _ => {}
            }
        }
        Some(s)
    }

    /// Значения родительской схемы Darcula/Default, которых нет в файлах New UI.
    fn defaults(&mut self, dark: bool) {
        let c = |s: &str| parse_color(s).unwrap();
        if dark {
            self.colors.insert("SELECTION_BACKGROUND".into(), c("214283"));
            self.colors.insert("GUTTER_BACKGROUND".into(), c("1E1F22"));
            self.attrs.insert("TEXT".into(), TextAttr { fg: Some(c("BCBEC4")), bg: Some(c("1E1F22")), ..Default::default() });
            self.attrs.insert("JAVA_KEYWORD".into(), TextAttr::default());
            self.base.insert("JAVA_KEYWORD".into(), "DEFAULT_KEYWORD".into());
        } else {
            self.colors.insert("SELECTION_BACKGROUND".into(), c("A6D2FF"));
            self.colors.insert("GUTTER_BACKGROUND".into(), c("FFFFFF"));
            self.attrs.insert("TEXT".into(), TextAttr { fg: Some(c("080808")), bg: Some(c("FFFFFF")), ..Default::default() });
        }
        // Связи атрибутов Java → общие DEFAULT_* (как в платформе IntelliJ).
        for (k, b) in [
            ("JAVA_KEYWORD", "DEFAULT_KEYWORD"),
            ("JAVA_STRING", "DEFAULT_STRING"),
            ("JAVA_NUMBER", "DEFAULT_NUMBER"),
            ("JAVA_LINE_COMMENT", "DEFAULT_LINE_COMMENT"),
            ("JAVA_BLOCK_COMMENT", "DEFAULT_BLOCK_COMMENT"),
            ("JAVA_DOC_COMMENT", "DEFAULT_DOC_COMMENT"),
            ("METHOD_DECLARATION_ATTRIBUTES", "DEFAULT_FUNCTION_DECLARATION"),
            ("METHOD_CALL_ATTRIBUTES", "DEFAULT_FUNCTION_CALL"),
            ("ANNOTATION_NAME_ATTRIBUTES", "DEFAULT_METADATA"),
            ("DEFAULT_FUNCTION_CALL", "DEFAULT_IDENTIFIER"),
        ] {
            self.base.insert(k.into(), b.into());
        }
    }

    pub fn color(&self, key: &str) -> Option<Color32> {
        self.colors.get(key).copied()
    }

    /// Атрибуты с разрешением цепочки `baseAttributes`.
    pub fn attr(&self, key: &str) -> TextAttr {
        let mut k = key;
        for _ in 0..8 {
            if let Some(a) = self.attrs.get(k) {
                if a != &TextAttr::default() || !self.base.contains_key(k) {
                    return *a;
                }
            }
            match self.base.get(k) {
                Some(b) => k = b,
                None => break,
            }
        }
        TextAttr::default()
    }

    pub fn text_fg(&self) -> Color32 {
        self.attr("TEXT").fg.unwrap_or(Color32::GRAY)
    }
    pub fn text_bg(&self) -> Color32 {
        self.attr("TEXT").bg.unwrap_or(Color32::BLACK)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn islands_dark_resolves() {
        let t = UiTheme::builtin(true);
        assert_eq!(t.name, "Islands Dark");
        assert_eq!(t.editor_scheme, "Islands Dark");
        assert_eq!(t.get("MainWindow.background"), parse_color("#26282C"));
        assert_eq!(t.get("ToolWindow.background"), parse_color("#191A1C"));
        // *-ключ
        assert_eq!(t.get("Tree.selectionBackground"), parse_color("#2A4371"));
        assert_eq!(t.number("Island.arc", 0.0), 20.0);
    }

    #[test]
    fn light_theme_chain() {
        let t = UiTheme::builtin(false);
        assert!(!t.dark);
        assert!(t.get("MainWindow.background").is_some());
    }

    #[test]
    fn scheme_attrs() {
        let s = EditorScheme::builtin("Islands Dark", true);
        assert_eq!(s.text_bg(), parse_color("191A1C").unwrap());
        assert_eq!(s.attr("DEFAULT_KEYWORD").fg, parse_color("cf8e6d"));
        assert_eq!(s.attr("JAVA_KEYWORD").fg, parse_color("cf8e6d"));
        assert_eq!(s.attr("ANNOTATION_NAME_ATTRIBUTES").fg, parse_color("b3ae60"));
        assert_eq!(s.attr("DEFAULT_FUNCTION_DECLARATION").fg, parse_color("56a8f5"));
        assert!(s.attr("DEFAULT_DOC_COMMENT").italic);
        assert_eq!(s.attr("ERRORS_ATTRIBUTES").effect, parse_color("fa6675"));
        assert_eq!(s.color("CARET_ROW_COLOR"), parse_color("1F2024"));
        let l = EditorScheme::builtin("Light", false);
        assert_eq!(l.attr("DEFAULT_KEYWORD").fg, parse_color("#0033B3"));
        assert_eq!(l.text_fg(), parse_color("#080808").unwrap());
    }
}
