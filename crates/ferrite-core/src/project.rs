//! Модель проекта: ленивое дерево файлов и определение системы сборки.

use std::fs;
use std::path::{Path, PathBuf};

pub const IGNORED_DIRS: &[&str] = &[
    ".git", ".idea", ".gradle", ".ferrite", "target", "build", "out", "bin", "node_modules", ".vscode",
];

pub fn is_ignored(name: &str) -> bool {
    IGNORED_DIRS.contains(&name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildSystem {
    Maven,
    Gradle,
    Plain,
}

impl BuildSystem {
    pub fn detect(root: &Path) -> Self {
        if root.join("pom.xml").is_file() {
            BuildSystem::Maven
        } else if ["build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts"]
            .iter()
            .any(|f| root.join(f).is_file())
        {
            BuildSystem::Gradle
        } else {
            BuildSystem::Plain
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            BuildSystem::Maven => "Maven",
            BuildSystem::Gradle => "Gradle",
            BuildSystem::Plain => "javac",
        }
    }
}

/// Узел дерева. Дети загружаются только при первом раскрытии (`children == None`).
#[derive(Debug)]
pub struct Node {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub children: Option<Vec<Node>>,
}

impl Node {
    pub fn new(path: PathBuf, is_dir: bool) -> Self {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        Node { path, name, is_dir, children: None }
    }

    /// Загружает детей, если ещё не загружены. Папки идут первыми.
    pub fn ensure_loaded(&mut self) {
        if !self.is_dir || self.children.is_some() {
            return;
        }
        let mut kids: Vec<Node> = fs::read_dir(&self.path)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let ft = e.file_type().ok()?;
                let name = e.file_name();
                let name = name.to_string_lossy();
                if ft.is_dir() && is_ignored(&name) {
                    return None;
                }
                Some(Node::new(e.path(), ft.is_dir()))
            })
            .collect();
        kids.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        kids.shrink_to_fit();
        self.children = Some(kids);
    }

    /// Сбрасывает загруженных детей (для обновления после изменений на диске).
    pub fn invalidate(&mut self) {
        self.children = None;
    }
}

/// Рекурсивный обход файлов проекта с фильтром по расширению. Вызывает `f` для каждого файла.
pub fn walk_files(root: &Path, exts: &[&str], f: &mut dyn FnMut(&Path) -> bool) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let p = e.path();
            if ft.is_dir() {
                if !is_ignored(&e.file_name().to_string_lossy()) {
                    stack.push(p);
                }
            } else if exts.is_empty()
                || p.extension().and_then(|x| x.to_str()).is_some_and(|x| exts.iter().any(|e| x.eq_ignore_ascii_case(e)))
            {
                if !f(&p) {
                    return;
                }
            }
        }
    }
}

/// Корень проекта для отдельно открытого файла: ближайший предок с `pom.xml`,
/// `build.gradle(.kts)`, `settings.gradle(.kts)`, `.git`, `.idea` или папкой `src`.
pub fn find_project_root(file: &Path) -> Option<PathBuf> {
    const MARKERS: &[&str] = &[
        "pom.xml", "build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts", ".git", ".idea",
    ];
    let start = if file.is_dir() { file } else { file.parent()? };
    // Ближайший предок с маркером сборки/VCS или с папкой `src`.
    start
        .ancestors()
        .find(|a| a.join("src").is_dir() || MARKERS.iter().any(|m| a.join(m).exists()))
        .map(Path::to_path_buf)
}

/// Корень исходников, вычисленный по `package` файла: `.../com/acme/Main.java` + `package com.acme` → `...`.
pub fn source_root_from_package(file: &Path, package: Option<&str>) -> Option<PathBuf> {
    let mut dir = file.parent()?.to_path_buf();
    if let Some(pkg) = package.filter(|p| !p.is_empty()) {
        for part in pkg.rsplit('.') {
            if dir.file_name()?.to_string_lossy() != part {
                return None;
            }
            dir = dir.parent()?.to_path_buf();
        }
    }
    Some(dir)
}

/// Корень исходников для простого проекта: `src/main/java`, `src` или сам корень.
pub fn source_root(root: &Path) -> PathBuf {
    for c in ["src/main/java", "src"] {
        let p = root.join(c);
        if p.is_dir() {
            return p;
        }
    }
    root.to_path_buf()
}

pub fn is_text_file(path: &Path) -> bool {
    const BIN: &[&str] = &[
        "class", "jar", "png", "jpg", "jpeg", "gif", "ico", "zip", "gz", "exe", "dll", "so", "pdf", "bin", "war", "ear",
    ];
    !path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| BIN.iter().any(|b| e.eq_ignore_ascii_case(b)))
}
