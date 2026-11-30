//! SVG-иконки New UI из intellij-community (Apache 2.0), встроенные в бинарник.
//! Имя: `<папка>_<иконка>`, например `nodes_class`, `run_run`, `toolwindows_project`.
//! Тёмный вариант (`_dark`) и крупный (`@20x20`) выбираются автоматически.

use std::collections::HashMap;
use std::sync::OnceLock;

use eframe::egui::{self, ImageSource, Rect, Ui};

include!(concat!(env!("OUT_DIR"), "/icons_table.rs"));

fn table() -> &'static HashMap<&'static str, &'static [u8]> {
    static T: OnceLock<HashMap<&'static str, &'static [u8]>> = OnceLock::new();
    T.get_or_init(|| ICONS.iter().copied().collect())
}

/// Источник изображения для иконки с учётом темы и размера.
pub fn source(name: &str, big: bool) -> Option<ImageSource<'static>> {
    let dark = crate::theme::current().dark;
    let mut candidates: Vec<String> = Vec::with_capacity(4);
    if big {
        if dark {
            candidates.push(format!("{name}@20x20_dark"));
        }
        candidates.push(format!("{name}@20x20"));
    }
    if dark {
        candidates.push(format!("{name}_dark"));
    }
    candidates.push(name.to_string());
    let t = table();
    let (key, bytes) = candidates.iter().find_map(|k| t.get_key_value(k.as_str()))?;
    Some(ImageSource::Bytes { uri: format!("bytes://icon/{key}.svg").into(), bytes: egui::load::Bytes::Static(bytes) })
}

/// Иконка заданного размера (16 — обычная, 20 — для полосок инструментов).
pub fn image(name: &str, size: f32) -> egui::Image<'static> {
    let src = source(name, size >= 18.0).or_else(|| source("fileTypes_unknown", false)).expect("иконка unknown");
    egui::Image::new(src).fit_to_exact_size(egui::vec2(size, size))
}

/// Нарисовать иконку в прямоугольнике (по центру).
/// Суффикс `+run` добавляет зелёный значок запуска (класс с `main`, как в IntelliJ).
pub fn paint(ui: &Ui, name: &str, rect: Rect, size: f32) {
    let r = Rect::from_center_size(rect.center(), egui::vec2(size, size));
    if let Some(base) = name.strip_suffix("+run") {
        image(base, size).paint_at(ui, r);
        image("nodes_runnableMark", size).paint_at(ui, r);
    } else {
        image(name, size).paint_at(ui, r);
    }
}

/// Иконка для файла по расширению (как в дереве проекта IntelliJ).
pub fn for_file(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "java" => "fileTypes_java",
        "class" => "fileTypes_javaClass",
        "xml" | "pom" => "fileTypes_xml",
        "json" => "fileTypes_json",
        "yml" | "yaml" => "fileTypes_yaml",
        "properties" => "fileTypes_properties",
        "md" => "fileTypes_markdown",
        "gradle" | "kts" => "fileTypes_gradle",
        "html" | "htm" => "fileTypes_html",
        "css" => "fileTypes_css",
        "sh" | "bat" | "cmd" | "ps1" => "fileTypes_shell",
        "toml" => "fileTypes_toml",
        "jar" | "zip" | "war" | "gz" => "fileTypes_archive",
        "png" | "jpg" | "jpeg" | "gif" | "svg" | "ico" => "fileTypes_image",
        "sql" => "fileTypes_sql",
        "txt" | "log" => "fileTypes_text",
        "iml" => "fileTypes_ideaModule",
        "cfg" | "conf" | "ini" | "editorconfig" => "fileTypes_config",
        _ if name == ".gitignore" => "fileTypes_gitignore",
        _ => "fileTypes_unknown",
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn icons_embedded() {
        let t = super::table();
        for n in ["nodes_class", "run_run", "toolwindows_project", "general_chevronRight", "windows_close", "fileTypes_unknown"] {
            assert!(t.contains_key(n), "{n}");
        }
        assert!(t.contains_key("toolwindows_project@20x20_dark"));
    }
}
