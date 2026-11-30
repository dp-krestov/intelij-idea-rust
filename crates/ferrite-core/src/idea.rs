//! Перенос проекта из IntelliJ IDEA: читаем открытый формат `.idea/` и `*.iml`
//! (SDK и уровень языка из `misc.xml`, модули из `modules.xml`, папки исходников/тестов/
//! ресурсов/исключений и библиотеки из `.iml` и `.idea/libraries`) и превращаем
//! в настройки Ferrite (`.ferrite/project.txt`). Файлы IntelliJ не изменяются.

use std::path::{Path, PathBuf};

use crate::jdk::Jdk;
use crate::settings::ProjectSettings;

pub struct ImportResult {
    pub settings: ProjectSettings,
    /// Что перенесено и что не удалось — для уведомления пользователю.
    pub notes: Vec<String>,
}

pub fn has_idea(root: &Path) -> bool {
    root.join(".idea").is_dir()
}

/// Значение атрибута `name="..."` в строке XML (без полноценного парсера: форматы IntelliJ простые).
fn attr(tag: &str, name: &str) -> Option<String> {
    let key = format!("{name}=\"");
    let mut search = tag;
    loop {
        let i = search.find(&key)?;
        // Граница имени: перед ним пробел или начало, чтобы `url` не совпал с `fileurl`.
        let ok = i == 0 || search[..i].ends_with(char::is_whitespace);
        let rest = &search[i + key.len()..];
        if ok {
            let end = rest.find('"')?;
            return Some(unescape(&rest[..end]));
        }
        search = rest;
    }
}

fn unescape(s: &str) -> String {
    s.replace("&quot;", "\"").replace("&apos;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

/// Все теги `<name ...>` (открывающие и самозакрывающиеся) в тексте.
fn tags<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let open = format!("<{name}");
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find(&open) {
        let after = &rest[i + open.len()..];
        if after.starts_with(|c: char| c.is_whitespace() || c == '>' || c == '/') {
            let end = after.find('>').unwrap_or(after.len());
            out.push(&after[..end]);
        }
        rest = after;
    }
    out
}

/// `file://$MODULE_DIR$/src` или `jar://$PROJECT_DIR$/lib/a.jar!/` → путь на диске.
fn url_to_path(url: &str, project_dir: &Path, module_dir: &Path) -> Option<PathBuf> {
    let s = url.strip_prefix("file://").or_else(|| url.strip_prefix("jar://"))?;
    let s = s.trim_end_matches("!/");
    let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default();
    let m2 = PathBuf::from(&home).join(".m2").join("repository");
    let s = s
        .replace("$PROJECT_DIR$", &project_dir.to_string_lossy())
        .replace("$MODULE_DIR$", &module_dir.to_string_lossy())
        .replace("$USER_HOME$", &home)
        .replace("$MAVEN_REPOSITORY$", &m2.to_string_lossy());
    if s.contains('$') {
        return None;
    }
    Some(PathBuf::from(s.replace('/', std::path::MAIN_SEPARATOR_STR)))
}

/// `JDK_21` → 21, `JDK_1_8` → 8.
fn parse_level(s: &str) -> Option<u32> {
    let t = s.strip_prefix("JDK_")?;
    let t = t.strip_prefix("1_").unwrap_or(t);
    t.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

/// Домашние папки JDK из таблицы SDK IntelliJ (`%APPDATA%/JetBrains/*/options/jdk.table.xml`).
fn intellij_jdk_table() -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .map(|b| b.join("JetBrains"));
    let Some(base) = base else { return out };
    let Ok(rd) = std::fs::read_dir(&base) else { return out };
    let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    dirs.sort();
    dirs.reverse(); // новые версии IDE первыми
    for d in dirs {
        let Ok(xml) = std::fs::read_to_string(d.join("options").join("jdk.table.xml")) else { continue };
        for block in xml.split("<jdk ").skip(1) {
            let name = tags(block, "name").first().and_then(|t| attr(t, "value"));
            let home = tags(block, "homePath").first().and_then(|t| attr(t, "value"));
            let user_home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default();
            if let (Some(n), Some(h)) = (name, home) {
                out.push((n, PathBuf::from(h.replace("$USER_HOME$", &user_home))));
            }
        }
    }
    out
}

/// SDK проекта IntelliJ → JDK на этом компьютере: по таблице SDK IntelliJ, иначе по номеру версии в имени.
fn match_jdk(name: &str, jdks: &[Jdk]) -> Option<PathBuf> {
    match_jdk_in(name, jdks, &intellij_jdk_table())
}

fn match_jdk_in(name: &str, jdks: &[Jdk], table: &[(String, PathBuf)]) -> Option<PathBuf> {
    for (n, home) in table.iter().cloned() {
        if n == name && crate::jdk::read_jdk(&home).is_some() {
            return Some(home);
        }
    }
    let lower = name.to_ascii_lowercase();
    let major: Option<u32> = lower
        .split(|c: char| !c.is_ascii_digit())
        .filter(|p| !p.is_empty())
        .find_map(|p| p.parse::<u32>().ok().map(|n| if n == 1 { 8 } else { n }).filter(|n| (6..=40).contains(n)));
    let major = major?;
    let mut candidates: Vec<&Jdk> = jdks.iter().filter(|j| j.major == major).collect();
    // Тот же поставщик в приоритете (temurin-21 → Eclipse Temurin 21).
    candidates.sort_by_key(|j| !lower.contains(j.short_name().split('-').next().unwrap_or("")));
    candidates.first().map(|j| j.home.clone())
}

/// Прочитать настройки проекта IntelliJ. `None`, если папки `.idea` нет.
pub fn import(root: &Path, jdks: &[Jdk]) -> Option<ImportResult> {
    let idea = root.join(".idea");
    if !idea.is_dir() {
        return None;
    }
    let mut s = ProjectSettings::default();
    let mut notes = Vec::new();
    if let Ok(name) = std::fs::read_to_string(idea.join(".name")) {
        s.name = name.trim().to_string();
    }
    // misc.xml: SDK, уровень языка, папка вывода.
    if let Ok(misc) = std::fs::read_to_string(idea.join("misc.xml")) {
        if let Some(t) = tags(&misc, "component").into_iter().find(|t| attr(t, "name").as_deref() == Some("ProjectRootManager")) {
            if let Some(l) = attr(t, "languageLevel").and_then(|l| parse_level(&l)) {
                s.level = Some(l);
                notes.push(format!("уровень языка {l}"));
            }
            if let Some(name) = attr(t, "project-jdk-name") {
                match match_jdk(&name, jdks) {
                    Some(home) => {
                        notes.push(format!("SDK «{name}»"));
                        s.sdk = Some(home);
                    }
                    None => notes.push(format!("SDK «{name}» не найден на этом компьютере — выберите JDK в Project Structure")),
                }
            }
        }
        if let Some(u) = tags(&misc, "output").first().and_then(|t| attr(t, "url")) {
            if let Some(p) = url_to_path(&u, root, root) {
                s.output = Some(p.strip_prefix(root).map(Path::to_path_buf).unwrap_or(p));
            }
        }
    }
    // modules.xml → .iml каждого модуля внутри проекта.
    let mut imls: Vec<PathBuf> = Vec::new();
    if let Ok(modules) = std::fs::read_to_string(idea.join("modules.xml")) {
        for t in tags(&modules, "module") {
            if let Some(p) = attr(t, "filepath").map(|f| PathBuf::from(f.replace("$PROJECT_DIR$", &root.to_string_lossy()))) {
                imls.push(p);
            }
        }
    }
    let mut libs: Vec<PathBuf> = Vec::new();
    let mut module_count = 0;
    for iml in &imls {
        let Ok(xml) = std::fs::read_to_string(iml) else { continue };
        let module_dir = iml.parent().unwrap_or(root).to_path_buf();
        if !module_dir.starts_with(root) {
            continue;
        }
        module_count += 1;
        let rel = |p: PathBuf| p.strip_prefix(root).map(Path::to_path_buf).ok();
        for t in tags(&xml, "sourceFolder") {
            let Some(p) = attr(t, "url").and_then(|u| url_to_path(&u, root, &module_dir)).and_then(rel) else { continue };
            match attr(t, "type").as_deref() {
                Some("java-resource") | Some("java-test-resource") => s.resources.push(p),
                _ if attr(t, "isTestSource").as_deref() == Some("true") => s.tests.push(p),
                _ => s.sources.push(p),
            }
        }
        for t in tags(&xml, "excludeFolder") {
            if let Some(p) = attr(t, "url").and_then(|u| url_to_path(&u, root, &module_dir)).and_then(rel) {
                s.excluded.push(p);
            }
        }
        // Библиотеки модуля: <orderEntry type="module-library"> … <root url="jar://…!/"/>.
        for block in xml.split("<CLASSES>").skip(1) {
            let block = block.split("</CLASSES>").next().unwrap_or("");
            for t in tags(block, "root") {
                if let Some(p) = attr(t, "url").filter(|u| u.starts_with("jar://")).and_then(|u| url_to_path(&u, root, &module_dir)) {
                    libs.push(p);
                }
            }
        }
        if s.level.is_none() {
            if let Some(l) = tags(&xml, "component").iter().find_map(|t| attr(t, "LanguageLevel")).and_then(|l| parse_level(&l)) {
                s.level = Some(l);
            }
        }
    }
    // Библиотеки проекта: .idea/libraries/*.xml.
    if let Ok(rd) = std::fs::read_dir(idea.join("libraries")) {
        for e in rd.flatten() {
            let Ok(xml) = std::fs::read_to_string(e.path()) else { continue };
            for block in xml.split("<CLASSES>").skip(1) {
                let block = block.split("</CLASSES>").next().unwrap_or("");
                for t in tags(block, "root") {
                    if let Some(p) = attr(t, "url").filter(|u| u.starts_with("jar://")).and_then(|u| url_to_path(&u, root, root)) {
                        libs.push(p);
                    }
                }
            }
        }
    }
    libs.sort();
    libs.dedup();
    let missing = libs.iter().filter(|p| !p.exists()).count();
    if !libs.is_empty() {
        notes.push(format!("библиотек: {}{}", libs.len(), if missing > 0 { format!(" (не найдено файлов: {missing})") } else { String::new() }));
    }
    s.libraries = libs.into_iter().filter(|p| p.exists()).collect();
    for list in [&mut s.sources, &mut s.tests, &mut s.resources, &mut s.excluded] {
        list.sort();
        list.dedup();
    }
    if module_count > 0 {
        notes.push(format!("модулей: {module_count}, папок исходников: {}", s.sources.len()));
    }
    Some(ImportResult { settings: s, notes })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_misc_modules_iml_and_libraries() {
        let root = std::env::temp_dir().join(format!("ferrite-idea-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(".idea/libraries")).unwrap();
        std::fs::create_dir_all(root.join("lib")).unwrap();
        std::fs::write(root.join("lib/gson.jar"), b"PK").unwrap();
        std::fs::write(
            root.join(".idea/misc.xml"),
            r#"<?xml version="1.0" encoding="UTF-8"?>
<project version="4">
  <component name="ProjectRootManager" version="2" languageLevel="JDK_17" default="true" project-jdk-name="no-such-jdk-99" project-jdk-type="JavaSDK">
    <output url="file://$PROJECT_DIR$/out" />
  </component>
</project>"#,
        )
        .unwrap();
        std::fs::write(
            root.join(".idea/modules.xml"),
            r#"<project version="4"><component name="ProjectModuleManager"><modules>
  <module fileurl="file://$PROJECT_DIR$/app.iml" filepath="$PROJECT_DIR$/app.iml" />
</modules></component></project>"#,
        )
        .unwrap();
        std::fs::write(
            root.join("app.iml"),
            r#"<module type="JAVA_MODULE" version="4">
  <component name="NewModuleRootManager" inherit-compiler-output="true">
    <content url="file://$MODULE_DIR$">
      <sourceFolder url="file://$MODULE_DIR$/src/main/java" isTestSource="false" />
      <sourceFolder url="file://$MODULE_DIR$/src/test/java" isTestSource="true" />
      <sourceFolder url="file://$MODULE_DIR$/src/main/resources" type="java-resource" />
      <excludeFolder url="file://$MODULE_DIR$/out" />
    </content>
  </component>
</module>"#,
        )
        .unwrap();
        std::fs::write(
            root.join(".idea/libraries/gson.xml"),
            r#"<component name="libraryTable"><library name="gson"><CLASSES><root url="jar://$PROJECT_DIR$/lib/gson.jar!/" /></CLASSES><JAVADOC /><SOURCES /></library></component>"#,
        )
        .unwrap();
        let r = import(&root, &[]).unwrap();
        let s = r.settings;
        assert_eq!(s.level, Some(17));
        assert_eq!(s.sdk, None);
        assert!(r.notes.iter().any(|n| n.contains("no-such-jdk-99") && n.contains("не найден")));
        assert_eq!(s.output.as_deref(), Some(Path::new("out")));
        assert_eq!(s.sources, vec![PathBuf::from("src").join("main").join("java")]);
        assert_eq!(s.tests, vec![PathBuf::from("src").join("test").join("java")]);
        assert_eq!(s.resources, vec![PathBuf::from("src").join("main").join("resources")]);
        assert_eq!(s.excluded, vec![PathBuf::from("out")]);
        assert_eq!(s.libraries, vec![root.join("lib").join("gson.jar")]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn levels_and_jdk_matching() {
        assert_eq!(parse_level("JDK_21"), Some(21));
        assert_eq!(parse_level("JDK_1_8"), Some(8));
        assert_eq!(parse_level("JDK_25_PREVIEW"), Some(25));
        let jdks = vec![
            Jdk { home: PathBuf::from("a"), vendor: "Amazon Corretto".into(), version: "21.0.1".into(), major: 21 },
            Jdk { home: PathBuf::from("b"), vendor: "Eclipse Temurin".into(), version: "21.0.2".into(), major: 21 },
        ];
        assert_eq!(match_jdk_in("temurin-21", &jdks, &[]), Some(PathBuf::from("b")));
        assert_eq!(match_jdk_in("corretto-21", &jdks, &[]), Some(PathBuf::from("a")));
        assert_eq!(match_jdk_in("1.8", &jdks, &[]), None);
        assert_eq!(attr(r#"<module fileurl="x" filepath="y" />"#, "url"), None);
    }
}
