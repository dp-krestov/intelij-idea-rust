//! Дерево проекта в стиле IntelliJ: строки фиксированной высоты, шевроны, иконки New UI,
//! скруглённое выделение. Дети каталогов читаются с диска только при раскрытии.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use eframe::egui::{self, Rect, Sense};
use ferrite_core::outline::{outline, SymbolKind};
use ferrite_core::project::Node;

use crate::icons;
use crate::theme::Theme;

pub enum TreeAction {
    Open(PathBuf),
    NewClass(PathBuf),
    NewFile(PathBuf),
    NewFolder(PathBuf),
    Refresh(PathBuf),
    Delete(PathBuf),
}

pub struct TreeState<'a> {
    pub expanded: &'a mut HashSet<PathBuf>,
    pub selected: &'a mut Option<PathBuf>,
    pub active_file: Option<&'a Path>,
    pub kinds: &'a mut HashMap<PathBuf, (Option<std::time::SystemTime>, Option<(SymbolKind, bool)>)>,
    pub source_root: &'a Path,
    pub root: &'a Path,
    /// Отметки папок из Project Structure → Modules.
    pub proj: &'a ferrite_core::settings::ProjectSettings,
    pub focused: bool,
    pub actions: Vec<TreeAction>,
}

pub fn show(ui: &mut egui::Ui, root: &mut Node, st: &mut TreeState, th: &Theme) {
    egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        node_ui(ui, root, 0, st, th, true);
    });
}

/// Вид верхнего типа файла и есть ли в нём `main` (для значка запуска).
/// Кэш проверяется по времени изменения файла: после сохранения (или правки извне) значок обновится.
fn java_kind(path: &Path, kinds: &mut HashMap<PathBuf, (Option<std::time::SystemTime>, Option<(SymbolKind, bool)>)>) -> Option<(SymbolKind, bool)> {
    let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    if let Some((t, k)) = kinds.get(path) {
        if *t == mtime {
            return *k;
        }
    }
    // Читаем не больше 64 КБ — для иконки достаточно объявления верхнего типа.
    let k = std::fs::File::open(path).ok().and_then(|f| {
        use std::io::Read;
        let mut s = String::new();
        let _ = f.take(64 * 1024).read_to_string(&mut s);
        let o = outline(&s);
        o.symbols.iter().find(|s| s.kind.is_type() && s.depth == 0).map(|s| (s.kind, o.has_main))
    });
    kinds.insert(path.to_path_buf(), (mtime, k));
    k
}

fn dir_icon(node: &Node, st: &TreeState, is_root: bool) -> &'static str {
    if is_root {
        return "nodes_module";
    }
    let name = node.name.as_str();
    if let Ok(rel) = node.path.strip_prefix(st.root) {
        use ferrite_core::settings::Mark;
        match st.proj.mark_of(rel) {
            Some(Mark::Sources) => return "nodes_sourceRoot",
            Some(Mark::Tests) => return "nodes_testRoot",
            Some(Mark::Resources) => return "nodes_resourcesRoot",
            Some(Mark::Excluded) => return "nodes_excludeRoot",
            None => {}
        }
    }
    if node.path == st.source_root || node.path.ends_with("src/main/java") || node.path.ends_with("src/main/kotlin") {
        "nodes_sourceRoot"
    } else if node.path.ends_with("src/test/java") || node.path.ends_with("src/test/kotlin") {
        "nodes_testRoot"
    } else if node.path.ends_with("src/main/resources") {
        "nodes_resourcesRoot"
    } else if matches!(name, "target" | "out" | "build" | ".gradle") {
        "nodes_excludeRoot"
    } else if node.path.starts_with(st.source_root) {
        // Каталоги внутри корня исходников — это пакеты.
        "nodes_package"
    } else {
        "nodes_folder"
    }
}

fn node_ui(ui: &mut egui::Ui, node: &mut Node, depth: usize, st: &mut TreeState, th: &Theme, is_root: bool) {
    let h = th.tree_row_h;
    let indent = 18.0;
    let x0 = 8.0 + depth as f32 * indent;
    let expanded = node.is_dir && st.expanded.contains(&node.path);

    // Текст строки: Java-файлы — без расширения, как в IntelliJ.
    let (icon, label) = if node.is_dir {
        (dir_icon(node, st, is_root), node.name.clone())
    } else if node.name.ends_with(".java") {
        let icon = match java_kind(&node.path, st.kinds) {
            Some((SymbolKind::Interface, _)) => "nodes_interface",
            Some((SymbolKind::Enum, _)) => "nodes_enum",
            Some((SymbolKind::Record, _)) => "nodes_record",
            Some((SymbolKind::Annotation, _)) => "nodes_annotation",
            Some((_, true)) => "nodes_class+run",
            Some(_) => "nodes_class",
            None => "fileTypes_java",
        };
        (icon, node.name.trim_end_matches(".java").to_string())
    } else {
        (icons::for_file(&node.name), node.name.clone())
    };

    let font = egui::TextStyle::Body.resolve(ui.style());
    // Корень проекта — жирным, как в IntelliJ.
    let label_font = if is_root { crate::theme::semibold(13.0) } else { font.clone() };
    let label_w = ui.fonts(|f| f.layout_no_wrap(label.clone(), label_font.clone(), th.fg).size().x);
    let suffix = if is_root { Some(pretty_path(&node.path)) } else { None };
    let suffix_w = suffix.as_ref().map(|s| ui.fonts(|f| f.layout_no_wrap(s.clone(), font.clone(), th.info_fg).size().x) + 8.0).unwrap_or(0.0);
    let content_w = x0 + 18.0 + 20.0 + label_w + suffix_w + 16.0;
    let width = ui.available_width().max(content_w);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, h), Sense::click());

    let selected = st.selected.as_deref() == Some(node.path.as_path())
        || (st.selected.is_none() && st.active_file == Some(node.path.as_path()));
    let row_bg = Rect::from_min_max(egui::pos2(rect.left() + 4.0, rect.top()), egui::pos2(rect.right() - 4.0, rect.bottom()));
    let sel_t = ui.ctx().animate_bool_with_time(resp.id.with("sel"), selected, 0.15);
    if sel_t > 0.0 {
        let c = if st.focused { th.sel_bg } else { th.sel_inactive_bg };
        let c2 = if st.focused { crate::fx::lerp(c, th.accent2, 0.18) } else { c };
        crate::fx::gradient_rect(ui.painter(), row_bg, 5.0, c.gamma_multiply(sel_t), c2.gamma_multiply(sel_t), 0.0);
    }
    let hov = crate::fx::hover_t(ui.ctx(), resp.id, resp.hovered() && !selected);
    if hov > 0.0 {
        ui.painter().rect_filled(row_bg, 5.0_f32, th.list_hover_bg.gamma_multiply(hov));
    }

    let mut x = rect.left() + x0;
    let chevron = Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(16.0, h));
    if node.is_dir {
        icons::paint(ui, if expanded { "general_chevronDown" } else { "general_chevronRight" }, chevron, 16.0);
    }
    x += 18.0;
    icons::paint(ui, icon, Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(16.0, h)), 16.0);
    x += 22.0;
    let galley = ui.fonts(|f| f.layout_no_wrap(label, label_font.clone(), th.fg));
    let ty = rect.center().y - galley.size().y / 2.0;
    ui.painter().galley(egui::pos2(x, ty), galley, th.fg);
    if let Some(s) = suffix {
        let g = ui.fonts(|f| f.layout_no_wrap(s, font.clone(), th.info_fg));
        ui.painter().galley(egui::pos2(x + label_w + 8.0, ty), g, th.info_fg);
    }

    // Взаимодействие: клик по шеврону раскрывает, двойной клик открывает файл/раскрывает папку.
    let on_chevron = resp.interact_pointer_pos().is_some_and(|p| p.x <= chevron.right() + 2.0);
    if resp.clicked() {
        *st.selected = Some(node.path.clone());
        if node.is_dir && on_chevron {
            toggle(st.expanded, &node.path);
        }
    }
    if resp.double_clicked() {
        if node.is_dir {
            if !on_chevron {
                toggle(st.expanded, &node.path);
            }
        } else {
            st.actions.push(TreeAction::Open(node.path.clone()));
        }
    }
    let path = node.path.clone();
    let is_dir = node.is_dir;
    resp.context_menu(|ui| {
        ui.set_min_width(220.0);
        let dir = if is_dir { path.clone() } else { path.parent().map(Path::to_path_buf).unwrap_or_else(|| path.clone()) };
        ui.menu_button("Новый", |ui| {
            if menu_item(ui, "nodes_class", "Java-класс") {
                st.actions.push(TreeAction::NewClass(dir.clone()));
                ui.close_menu();
            }
            if menu_item(ui, "fileTypes_text", "Файл") {
                st.actions.push(TreeAction::NewFile(dir.clone()));
                ui.close_menu();
            }
            if menu_item(ui, "nodes_folder", "Каталог") {
                st.actions.push(TreeAction::NewFolder(dir.clone()));
                ui.close_menu();
            }
        });
        ui.separator();
        if !is_dir && menu_item(ui, "general_locate", "Открыть") {
            st.actions.push(TreeAction::Open(path.clone()));
            ui.close_menu();
        }
        if menu_item(ui, "general_refresh", "Обновить с диска") {
            st.actions.push(TreeAction::Refresh(dir.clone()));
            ui.close_menu();
        }
        if !is_root && menu_item(ui, "general_close", "Удалить…") {
            st.actions.push(TreeAction::Delete(path.clone()));
            ui.close_menu();
        }
    });

    if expanded {
        node.ensure_loaded();
        if let Some(kids) = node.children.as_mut() {
            for k in kids.iter_mut() {
                node_ui(ui, k, depth + 1, st, th, false);
            }
        }
    }
}

/// Путь для показа пользователю: без `\\?\`, домашний каталог — как `~`, как в IntelliJ.
pub fn pretty_path(p: &Path) -> String {
    let s = p.display().to_string();
    let s = s.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(s);
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        let home = home.to_string_lossy().to_string();
        if !home.is_empty() && s.to_lowercase().starts_with(&home.to_lowercase()) {
            return format!("~{}", &s[home.len()..]);
        }
    }
    s
}

fn toggle(set: &mut HashSet<PathBuf>, p: &Path) {
    if !set.remove(p) {
        set.insert(p.to_path_buf());
    }
}

/// Пункт меню с иконкой слева, как в IntelliJ.
pub fn menu_item(ui: &mut egui::Ui, icon: &str, text: &str) -> bool {
    ui.add(egui::Button::image_and_text(icons::image(icon, 16.0), text).frame(false).min_size(egui::vec2(200.0, 26.0)))
        .clicked()
}

/// Найти узел по пути и сбросить его детей (перечитать с диска при следующем раскрытии).
pub fn invalidate(root: &mut Node, dir: &Path) -> bool {
    if root.path == dir {
        root.invalidate();
        return true;
    }
    if let Some(kids) = root.children.as_mut() {
        for k in kids.iter_mut() {
            if dir.starts_with(&k.path) && invalidate(k, dir) {
                return true;
            }
        }
    }
    false
}
