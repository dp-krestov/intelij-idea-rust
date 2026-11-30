//! Настройки проекта (окно Project Structure): имя, SDK, уровень языка, папка вывода,
//! разметка папок модуля. Хранятся в `.ferrite/project.txt` (key=value) и применяются
//! к сборке, запуску и проверке ошибок через [`apply`].

use std::path::{Path, PathBuf};

use crate::jdk::{read_jdk, Jdk};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectSettings {
    /// Имя проекта; пустое — имя папки.
    pub name: String,
    /// Домашняя папка JDK проекта; `None` — JAVA_HOME / PATH.
    pub sdk: Option<PathBuf>,
    /// Уровень языка; `None` — «SDK default».
    pub level: Option<u32>,
    /// Папка для .class; `None` — `.ferrite/out`.
    pub output: Option<PathBuf>,
    /// Папки, отмеченные как Sources / Tests / Resources / Excluded (относительно корня).
    pub sources: Vec<PathBuf>,
    pub tests: Vec<PathBuf>,
    pub resources: Vec<PathBuf>,
    pub excluded: Vec<PathBuf>,
    /// JAR-библиотеки вне lib/ (абсолютные пути), например из проекта IntelliJ IDEA.
    pub libraries: Vec<PathBuf>,
}

/// Как отмечена папка модуля (кнопки «Mark as» в Project Structure → Modules).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Sources,
    Tests,
    Resources,
    Excluded,
}

fn file(root: &Path) -> PathBuf {
    root.join(".ferrite").join("project.txt")
}

impl ProjectSettings {
    pub fn load(root: &Path) -> Self {
        let mut s = ProjectSettings::default();
        let Ok(text) = std::fs::read_to_string(file(root)) else { return s };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let v = v.trim();
            if v.is_empty() {
                continue;
            }
            match k.trim() {
                "name" => s.name = v.to_string(),
                "sdk" => s.sdk = Some(PathBuf::from(v)),
                "level" => s.level = v.parse().ok(),
                "output" => s.output = Some(PathBuf::from(v)),
                "source" => s.sources.push(PathBuf::from(v)),
                "test" => s.tests.push(PathBuf::from(v)),
                "resource" => s.resources.push(PathBuf::from(v)),
                "exclude" => s.excluded.push(PathBuf::from(v)),
                "library" => s.libraries.push(PathBuf::from(v)),
                _ => {}
            }
        }
        s
    }

    pub fn save(&self, root: &Path) -> std::io::Result<()> {
        let mut out = String::new();
        if !self.name.is_empty() {
            out.push_str(&format!("name={}\n", self.name));
        }
        if let Some(p) = &self.sdk {
            out.push_str(&format!("sdk={}\n", p.display()));
        }
        if let Some(l) = self.level {
            out.push_str(&format!("level={l}\n"));
        }
        if let Some(p) = &self.output {
            out.push_str(&format!("output={}\n", p.display()));
        }
        for (key, list) in [("source", &self.sources), ("test", &self.tests), ("resource", &self.resources), ("exclude", &self.excluded)] {
            for p in list {
                out.push_str(&format!("{key}={}\n", p.to_string_lossy().replace('\\', "/")));
            }
        }
        for p in &self.libraries {
            out.push_str(&format!("library={}\n", p.display()));
        }
        std::fs::create_dir_all(root.join(".ferrite"))?;
        std::fs::write(file(root), out)
    }

    pub fn display_name(&self, root: &Path) -> String {
        if self.name.is_empty() {
            root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        } else {
            self.name.clone()
        }
    }

    pub fn jdk(&self) -> Option<Jdk> {
        self.sdk.as_deref().and_then(read_jdk)
    }

    /// Папка вывода (абсолютная).
    pub fn output_dir(&self, root: &Path) -> PathBuf {
        match &self.output {
            Some(p) if p.is_absolute() => p.clone(),
            Some(p) => root.join(p),
            None => root.join(".ferrite").join("out"),
        }
    }

    /// Как отмечена папка (`rel` — путь относительно корня).
    pub fn mark_of(&self, rel: &Path) -> Option<Mark> {
        if self.sources.iter().any(|p| p == rel) {
            Some(Mark::Sources)
        } else if self.tests.iter().any(|p| p == rel) {
            Some(Mark::Tests)
        } else if self.resources.iter().any(|p| p == rel) {
            Some(Mark::Resources)
        } else if self.excluded.iter().any(|p| p == rel) {
            Some(Mark::Excluded)
        } else {
            None
        }
    }

    /// Отметить папку (повторная отметка тем же видом — снимает её, как в IntelliJ).
    pub fn toggle_mark(&mut self, rel: &Path, mark: Mark) {
        let was = self.mark_of(rel);
        for list in [&mut self.sources, &mut self.tests, &mut self.resources, &mut self.excluded] {
            list.retain(|p| p != rel);
        }
        if was != Some(mark) {
            let list = match mark {
                Mark::Sources => &mut self.sources,
                Mark::Tests => &mut self.tests,
                Mark::Resources => &mut self.resources,
                Mark::Excluded => &mut self.excluded,
            };
            list.push(rel.to_path_buf());
        }
    }

    /// Проблемы конфигурации (страница Problems).
    pub fn problems(&self, root: &Path) -> Vec<String> {
        let mut v = Vec::new();
        match &self.sdk {
            Some(p) => match read_jdk(p) {
                None => v.push(format!("SDK не найден: {}", p.display())),
                Some(j) => {
                    if let Some(l) = self.level {
                        if l > j.major {
                            v.push(format!("Уровень языка {l} выше версии SDK {} ({})", j.major, j.short_name()));
                        }
                    }
                }
            },
            None => {
                if crate::runner::default_jdk().is_none() {
                    v.push("Не задан SDK проекта, и JDK не найден в JAVA_HOME/PATH".into());
                }
            }
        }
        for p in &self.libraries {
            if !p.exists() {
                v.push(format!("Библиотека не найдена: {}", p.display()));
            }
        }
        for p in self.sources.iter().chain(&self.tests).chain(&self.resources) {
            if !root.join(p).is_dir() {
                v.push(format!("Папка модуля не существует: {}", p.display()));
            }
        }
        v
    }
}

/// Применить настройки к сборке/запуску/проверке (глобально для процесса IDE).
pub fn apply(root: &Path, s: &ProjectSettings) {
    let jdk = s.jdk();
    let major = jdk.as_ref().map(|j| j.major).or_else(|| crate::runner::default_jdk().map(|j| j.major));
    crate::runner::set_options(crate::runner::BuildOptions {
        jdk_home: jdk.map(|j| j.home),
        jdk_major: major,
        release: s.level,
        out_dir: Some(s.output_dir(root)),
        sources: s.sources.iter().chain(&s.tests).map(|p| root.join(p)).collect(),
        excluded: s.excluded.iter().map(|p| root.join(p)).collect(),
        classpath: s.libraries.clone(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_marks() {
        let dir = std::env::temp_dir().join(format!("ferrite-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let mut s = ProjectSettings { name: "demo".into(), level: Some(17), ..Default::default() };
        s.toggle_mark(Path::new("src"), Mark::Sources);
        assert_eq!(s.mark_of(Path::new("src")), Some(Mark::Sources));
        s.toggle_mark(Path::new("out"), Mark::Excluded);
        s.save(&dir).unwrap();
        let l = ProjectSettings::load(&dir);
        assert_eq!(l, s);
        s.toggle_mark(Path::new("src"), Mark::Sources);
        assert_eq!(s.mark_of(Path::new("src")), None);
        assert_eq!(l.output_dir(&dir), dir.join(".ferrite").join("out"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
