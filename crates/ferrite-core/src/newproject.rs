//! Мастер нового проекта (как New Project в IntelliJ): Java (простой / Maven / Gradle),
//! пустой проект и генераторы Minecraft — моды Fabric, NeoForge, Forge и плагин Paper.
//!
//! Моды создаются из **официальных шаблонов** (fabric-example-mod, NeoForge MDK, Forge MDK)
//! под выбранную версию Minecraft: шаблон скачивается, распаковывается, затем подставляются
//! id мода, пакет, имя и класс. Обёртки Gradle/Maven кладутся в проект, так что сборке
//! не нужен установленный Gradle или Maven — всё остальное скачается при первой сборке.
//! Сеть — через системный `curl`, распаковка — системным `tar` (Windows 10+) или `unzip`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Java,
    Empty,
    Fabric,
    NeoForge,
    Forge,
    Paper,
}

impl Kind {
    pub fn is_minecraft(self) -> bool {
        matches!(self, Kind::Fabric | Kind::NeoForge | Kind::Forge | Kind::Paper)
    }
    pub fn name(self) -> &'static str {
        match self {
            Kind::Java => "Java",
            Kind::Empty => "Empty Project",
            Kind::Fabric => "Fabric",
            Kind::NeoForge => "NeoForge",
            Kind::Forge => "Forge",
            Kind::Paper => "Paper",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JavaBuild {
    /// Без системы сборки (как «IntelliJ» в мастере IntelliJ): src/Main.java.
    Plain,
    Maven,
    Gradle,
}

#[derive(Clone, Debug)]
pub struct NewProject {
    pub kind: Kind,
    pub build: JavaBuild,
    pub name: String,
    /// Папка, в которой будет создана папка проекта.
    pub location: PathBuf,
    pub group: String,
    pub mod_id: String,
    pub mc_version: String,
    pub git: bool,
    pub sample: bool,
    /// Версия Java для pom.xml / build.gradle обычного Java-проекта.
    pub java: u32,
}

impl NewProject {
    pub fn dir(&self) -> PathBuf {
        self.location.join(self.name.trim())
    }
    /// Java-пакет: `com.example` + id мода (для модов) или `com.example` (для Java).
    pub fn package(&self) -> String {
        let g = sanitize_package(&self.group);
        if self.kind.is_minecraft() {
            format!("{g}.{}", sanitize_mod_id(&self.mod_id))
        } else {
            g
        }
    }
}

/// `My Cool Mod` → `my_cool_mod` (id мода: строчные латинские буквы, цифры, `_`).
pub fn sanitize_mod_id(s: &str) -> String {
    let mut out = String::new();
    for c in s.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if (c == ' ' || c == '-' || c == '_') && !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    let out = out.trim_end_matches('_').to_string();
    if out.is_empty() || out.starts_with(|c: char| c.is_ascii_digit()) {
        format!("mod{out}")
    } else {
        out
    }
}

fn sanitize_package(s: &str) -> String {
    let parts: Vec<String> = s
        .split('.')
        .map(|p| p.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect::<String>().to_ascii_lowercase())
        .filter(|p| !p.is_empty())
        .map(|p| if p.starts_with(|c: char| c.is_ascii_digit()) { format!("_{p}") } else { p })
        .collect();
    if parts.is_empty() {
        "com.example".into()
    } else {
        parts.join(".")
    }
}

/// `my cool mod` → `MyCoolMod` (имя главного класса).
pub fn pascal(s: &str) -> String {
    let mut out = String::new();
    for w in s.split(|c: char| !c.is_ascii_alphanumeric()) {
        let mut ch = w.chars();
        if let Some(f) = ch.next() {
            out.push(f.to_ascii_uppercase());
            out.extend(ch);
        }
    }
    if out.is_empty() || out.starts_with(|c: char| c.is_ascii_digit()) {
        format!("Mod{out}")
    } else {
        out
    }
}

/// Версия Java, которую требует Minecraft.
pub fn java_for_mc(mc: &str) -> u32 {
    let v = parse_ver(mc);
    if v.first().copied().unwrap_or(0) >= 26 {
        25
    } else if v >= vec![1, 20, 5] {
        21
    } else if v >= vec![1, 18] {
        17
    } else if v >= vec![1, 17] {
        16
    } else {
        8
    }
}

fn parse_ver(s: &str) -> Vec<u32> {
    s.split(['.', '-']).map_while(|p| p.parse::<u32>().ok()).collect()
}

fn sort_versions_desc(v: &mut Vec<String>) {
    v.sort_by(|a, b| parse_ver(b).cmp(&parse_ver(a)));
    v.dedup();
}

// ---------------------------------------------------------------- сеть и архивы

fn no_window(_c: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        _c.creation_flags(0x0800_0000);
    }
}

/// GET через curl (с переходами по редиректам). Ошибка HTTP — `Err`.
pub fn http_get(url: &str) -> Result<Vec<u8>, String> {
    let mut c = Command::new(if cfg!(windows) { "curl.exe" } else { "curl" });
    c.args(["-fsSL", "--retry", "2", "--connect-timeout", "20", "-A", "Ferrite-IDE", url]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    no_window(&mut c);
    let out = c.output().map_err(|e| format!("не найден curl: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!("{url}: {}", if err.is_empty() { "ошибка загрузки".into() } else { err }));
    }
    Ok(out.stdout)
}

fn http_text(url: &str) -> Result<String, String> {
    http_get(url).map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// Скачать ZIP и распаковать в `dest` (верхнюю общую папку архива убираем).
fn download_zip(url: &str, dest: &Path) -> Result<(), String> {
    let bytes = http_get(url)?;
    let tmp = std::env::temp_dir().join(format!("ferrite-tpl-{}-{}", std::process::id(), bytes.len()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let zip = tmp.join("t.zip");
    std::fs::write(&zip, &bytes).map_err(|e| e.to_string())?;
    let out_dir = tmp.join("x");
    std::fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
    let mut c = if cfg!(windows) {
        // Системный bsdtar Windows умеет ZIP (tar из Git Bash — нет), поэтому полный путь.
        let sys = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        let mut c = Command::new(Path::new(&sys).join("System32").join("tar.exe"));
        c.arg("-xf").arg(&zip).arg("-C").arg(&out_dir);
        c
    } else {
        let mut c = Command::new("unzip");
        c.arg("-q").arg(&zip).arg("-d").arg(&out_dir);
        c
    };
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    no_window(&mut c);
    let o = c.output().map_err(|e| format!("не удалось распаковать архив: {e}"))?;
    if !o.status.success() {
        return Err(format!("не удалось распаковать архив: {}", String::from_utf8_lossy(&o.stderr).trim()));
    }
    // GitHub кладёт всё в папку «repo-ветка/» — поднимаем содержимое на уровень выше.
    let entries: Vec<PathBuf> = std::fs::read_dir(&out_dir).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).collect();
    let src = if entries.len() == 1 && entries[0].is_dir() { entries[0].clone() } else { out_dir.clone() };
    copy_dir(&src, dest)?;
    let _ = std::fs::remove_dir_all(&tmp);
    Ok(())
}

fn copy_dir(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    for e in std::fs::read_dir(src).map_err(|e| e.to_string())?.flatten() {
        let p = e.path();
        let t = dst.join(e.file_name());
        if p.is_dir() {
            copy_dir(&p, &t)?;
        } else {
            std::fs::copy(&p, &t).map_err(|e| format!("{}: {e}", t.display()))?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- версии Minecraft

/// Версии Minecraft, для которых есть официальный шаблон (новые сверху).
pub fn mc_versions(kind: Kind) -> Result<Vec<String>, String> {
    let mut v: Vec<String> = match kind {
        Kind::Fabric => {
            let json = http_text("https://api.github.com/repos/FabricMC/fabric-example-mod/branches?per_page=100")?;
            json_names(&json).into_iter().filter(|n| n.starts_with(|c: char| c.is_ascii_digit())).collect()
        }
        Kind::NeoForge => {
            let json = http_text("https://api.github.com/orgs/NeoForgeMDKs/repos?per_page=100")?;
            json_names(&json).into_iter().filter_map(|n| n.strip_prefix("MDK-")?.strip_suffix("-ModDevGradle").map(str::to_string)).filter(|n| n.starts_with(|c: char| c.is_ascii_digit())).collect()
        }
        Kind::Forge => {
            let json = http_text("https://files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json")?;
            let v: serde_json::Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
            v["promos"].as_object().map(|m| m.keys().filter_map(|k| k.rsplit_once('-').map(|(mc, _)| mc.to_string())).filter(|mc| parse_ver(mc) >= vec![1, 16]).collect()).unwrap_or_default()
        }
        Kind::Paper => paper_versions()?.into_iter().map(|(mc, _)| mc).collect(),
        _ => Vec::new(),
    };
    sort_versions_desc(&mut v);
    if v.is_empty() {
        return Err("не удалось получить список версий".into());
    }
    Ok(v)
}

fn json_names(json: &str) -> Vec<String> {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .and_then(|v| v.as_array().map(|a| a.iter().filter_map(|x| x["name"].as_str().map(str::to_string)).collect()))
        .unwrap_or_default()
}

/// (версия Minecraft, версия paper-api) — последняя стабильная сборка для каждой версии.
fn paper_versions() -> Result<Vec<(String, String)>, String> {
    let xml = http_text("https://repo.papermc.io/repository/maven-public/io/papermc/paper/paper-api/maven-metadata.xml")?;
    let mut out: Vec<(String, String)> = Vec::new();
    for part in xml.split("<version>").skip(1) {
        let ver = part.split('<').next().unwrap_or("").trim();
        let mc = if let Some(mc) = ver.strip_suffix("-R0.1-SNAPSHOT") {
            mc.to_string()
        } else if ver.ends_with("-stable") {
            ver.split(".build.").next().unwrap_or("").to_string()
        } else {
            continue;
        };
        if mc.contains("pre") || mc.contains("rc") || parse_ver(&mc) < vec![1, 16] {
            continue;
        }
        out.retain(|(m, _)| m != &mc);
        out.push((mc, ver.to_string()));
    }
    Ok(out)
}

// ---------------------------------------------------------------- подстановки в шаблоне

/// Замена нескольких строк за один проход (самое длинное совпадение в каждой позиции):
/// повторная замена уже подставленного текста невозможна.
fn replace_many(text: &str, pairs: &[(String, String)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let bytes = text.as_bytes();
    'outer: while i < text.len() {
        let mut best: Option<&(String, String)> = None;
        for p in pairs {
            if !p.0.is_empty() && text[i..].starts_with(p.0.as_str()) && best.is_none_or(|b| p.0.len() > b.0.len()) {
                best = Some(p);
            }
        }
        if let Some((from, to)) = best {
            out.push_str(to);
            i += from.len();
            continue 'outer;
        }
        let ch_len = (1..=4).find(|n| text.is_char_boundary(i + n)).unwrap_or(1);
        out.push_str(std::str::from_utf8(&bytes[i..i + ch_len]).unwrap_or(""));
        i += ch_len;
    }
    out
}

const TEXT_EXT: &[&str] = &["java", "json", "toml", "gradle", "kts", "properties", "mcmeta", "yml", "yaml", "txt", "md", "cfg", "xml"];

/// Подставить id мода, пакет, имя и класс во все текстовые файлы и имена файлов шаблона.
fn customize(root: &Path, pairs: &[(String, String)], pkg_from: &[&str], pkg_to: &str) -> Result<(), String> {
    // 1. Пакеты Java: src/*/java/com/example/... → src/*/java/<пакет>.
    for java_dir in find_dirs_named(root, "java") {
        for from in pkg_from {
            let src = java_dir.join(from.replace('.', "/"));
            if src.is_dir() {
                let tmp = java_dir.join("__ferrite_tmp__");
                std::fs::rename(&src, &tmp).map_err(|e| e.to_string())?;
                remove_empty_parents(src.parent(), &java_dir);
                let dst = java_dir.join(pkg_to.replace('.', "/"));
                if let Some(p) = dst.parent() {
                    std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
                }
                std::fs::rename(&tmp, &dst).map_err(|e| e.to_string())?;
                break;
            }
        }
    }
    // 2. Текст файлов и имена файлов/папок.
    rewrite_tree(root, pairs)
}

fn find_dirs_named(root: &Path, name: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                if p.file_name().is_some_and(|n| n == name) {
                    out.push(p);
                } else if !p.file_name().is_some_and(|n| n == ".git" || n == "gradle") {
                    stack.push(p);
                }
            }
        }
    }
    out
}

fn remove_empty_parents(mut dir: Option<&Path>, stop: &Path) {
    while let Some(d) = dir {
        if d == stop || std::fs::remove_dir(d).is_err() {
            break;
        }
        dir = d.parent();
    }
}

fn rewrite_tree(dir: &Path, pairs: &[(String, String)]) -> Result<(), String> {
    let entries: Vec<PathBuf> = std::fs::read_dir(dir).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).collect();
    for p in entries {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if name == ".git" {
            continue;
        }
        let new_name = replace_many(&name, pairs);
        let target = if new_name != name {
            let t = p.with_file_name(&new_name);
            std::fs::rename(&p, &t).map_err(|e| e.to_string())?;
            t
        } else {
            p
        };
        if target.is_dir() {
            rewrite_tree(&target, pairs)?;
        } else if target.extension().and_then(|e| e.to_str()).is_some_and(|e| TEXT_EXT.contains(&e.to_ascii_lowercase().as_str())) {
            if let Ok(text) = std::fs::read_to_string(&target) {
                let new = replace_many(&text, pairs);
                if new != text {
                    std::fs::write(&target, new).map_err(|e| e.to_string())?;
                }
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- создание

/// Создать проект. `log` получает строки хода работы. Возвращает папку проекта.
pub fn create(p: &NewProject, log: &mut dyn FnMut(String)) -> Result<PathBuf, String> {
    let name = p.name.trim();
    if name.is_empty() || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) {
        return Err("недопустимое имя проекта".into());
    }
    let dir = p.dir();
    if dir.exists() && std::fs::read_dir(&dir).map(|mut r| r.next().is_some()).unwrap_or(false) {
        return Err(format!("папка уже существует и не пуста: {}", dir.display()));
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let result = match p.kind {
        Kind::Empty => Ok(()),
        Kind::Java => create_java(p, &dir, log),
        Kind::Fabric | Kind::NeoForge | Kind::Forge => create_mod(p, &dir, log),
        Kind::Paper => create_paper(p, &dir, log),
    };
    if let Err(e) = result {
        // Не оставляем полусозданный проект.
        let _ = std::fs::remove_dir_all(&dir);
        return Err(e);
    }
    write_if_absent(&dir.join(".gitignore"), ".ferrite/\nout/\nbuild/\ntarget/\n.gradle/\nrun/\n*.class\n")?;
    if p.git {
        let mut c = Command::new("git");
        c.arg("init").arg("-q").current_dir(&dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        no_window(&mut c);
        match c.status() {
            Ok(s) if s.success() => log("Создан Git-репозиторий".into()),
            _ => log("Git не найден — репозиторий не создан".into()),
        }
    }
    log(format!("Проект создан: {}", dir.display()));
    Ok(dir)
}

fn write_if_absent(path: &Path, text: &str) -> Result<(), String> {
    if !path.exists() {
        std::fs::write(path, text).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

fn main_java(package: &str) -> String {
    let pkg = if package.is_empty() { String::new() } else { format!("package {package};\n\n") };
    format!(
        "{pkg}public class Main {{\n    public static void main(String[] args) {{\n        System.out.println(\"Hello, World!\");\n    }}\n}}\n"
    )
}

/// Обёртка Gradle (gradlew + gradle-wrapper.jar) из официального шаблона Fabric — это стандартная обёртка Gradle.
fn add_gradle_wrapper(dir: &Path, log: &mut dyn FnMut(String)) -> Result<(), String> {
    log("Скачиваю обёртку Gradle…".into());
    let tmp = std::env::temp_dir().join(format!("ferrite-gw-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    download_zip("https://github.com/FabricMC/fabric-example-mod/archive/HEAD.zip", &tmp)?;
    for f in ["gradlew", "gradlew.bat"] {
        std::fs::copy(tmp.join(f), dir.join(f)).map_err(|e| e.to_string())?;
    }
    copy_dir(&tmp.join("gradle").join("wrapper"), &dir.join("gradle").join("wrapper"))?;
    let _ = std::fs::remove_dir_all(&tmp);
    Ok(())
}

/// Обёртка Maven (mvnw, тип only-script) из официального репозитория Maven.
fn add_maven_wrapper(dir: &Path, log: &mut dyn FnMut(String)) -> Result<(), String> {
    log("Скачиваю обёртку Maven…".into());
    let base = "https://repo.maven.apache.org/maven2/org/apache/maven";
    let wrapper = latest_release(&http_text(&format!("{base}/wrapper/maven-wrapper-distribution/maven-metadata.xml"))?, |_| true).unwrap_or_else(|| "3.3.2".into());
    let maven = latest_release(&http_text(&format!("{base}/apache-maven/maven-metadata.xml"))?, |v| v.starts_with("3.") && v.chars().all(|c| c.is_ascii_digit() || c == '.')).unwrap_or_else(|| "3.9.9".into());
    let tmp = std::env::temp_dir().join(format!("ferrite-mw-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    download_zip(&format!("{base}/wrapper/maven-wrapper-distribution/{wrapper}/maven-wrapper-distribution-{wrapper}-only-script.zip"), &tmp)?;
    for f in ["mvnw", "mvnw.cmd"] {
        std::fs::copy(tmp.join(f), dir.join(f)).map_err(|e| e.to_string())?;
    }
    let _ = std::fs::remove_dir_all(&tmp);
    write(
        &dir.join(".mvn").join("wrapper").join("maven-wrapper.properties"),
        &format!("wrapperVersion={wrapper}\ndistributionType=only-script\ndistributionUrl={base}/apache-maven/{maven}/apache-maven-{maven}-bin.zip\n"),
    )
}

/// Последняя версия из maven-metadata.xml, подходящая под условие.
fn latest_release(xml: &str, ok: impl Fn(&str) -> bool) -> Option<String> {
    let mut v: Vec<String> = xml.split("<version>").skip(1).map(|p| p.split('<').next().unwrap_or("").trim().to_string()).filter(|v| ok(v)).collect();
    sort_versions_desc(&mut v);
    v.into_iter().next()
}

fn create_java(p: &NewProject, dir: &Path, log: &mut dyn FnMut(String)) -> Result<(), String> {
    let pkg = p.package();
    let java = p.java.max(8);
    match p.build {
        JavaBuild::Plain => {
            std::fs::create_dir_all(dir.join("src")).map_err(|e| e.to_string())?;
            if p.sample {
                write(&dir.join("src").join("Main.java"), &main_java(""))?;
            }
        }
        JavaBuild::Maven => {
            let artifact = sanitize_mod_id(&p.name).replace('_', "-");
            write(
                &dir.join("pom.xml"),
                &format!(
                    r#"<?xml version="1.0" encoding="UTF-8"?>
<project xmlns="http://maven.apache.org/POM/4.0.0"
         xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"
         xsi:schemaLocation="http://maven.apache.org/POM/4.0.0 http://maven.apache.org/xsd/maven-4.0.0.xsd">
    <modelVersion>4.0.0</modelVersion>

    <groupId>{pkg}</groupId>
    <artifactId>{artifact}</artifactId>
    <version>1.0-SNAPSHOT</version>

    <properties>
        <maven.compiler.release>{java}</maven.compiler.release>
        <project.build.sourceEncoding>UTF-8</project.build.sourceEncoding>
    </properties>
</project>
"#
                ),
            )?;
            std::fs::create_dir_all(dir.join("src/main/resources")).map_err(|e| e.to_string())?;
            std::fs::create_dir_all(dir.join("src/test/java")).map_err(|e| e.to_string())?;
            if p.sample {
                write(&dir.join("src/main/java").join(pkg.replace('.', "/")).join("Main.java"), &main_java(&pkg))?;
            }
            add_maven_wrapper(dir, log)?;
        }
        JavaBuild::Gradle => {
            write(&dir.join("settings.gradle"), &format!("rootProject.name = '{}'\n", p.name.trim().replace('\'', "")))?;
            write(
                &dir.join("build.gradle"),
                &format!(
                    "plugins {{\n    id 'java'\n    id 'application'\n}}\n\ngroup = '{pkg}'\nversion = '1.0-SNAPSHOT'\n\nrepositories {{\n    mavenCentral()\n}}\n\njava {{\n    toolchain {{\n        languageVersion = JavaLanguageVersion.of({java})\n    }}\n}}\n\napplication {{\n    mainClass = '{pkg}.Main'\n}}\n"
                ),
            )?;
            std::fs::create_dir_all(dir.join("src/main/resources")).map_err(|e| e.to_string())?;
            std::fs::create_dir_all(dir.join("src/test/java")).map_err(|e| e.to_string())?;
            if p.sample {
                write(&dir.join("src/main/java").join(pkg.replace('.', "/")).join("Main.java"), &main_java(&pkg))?;
            }
            add_gradle_wrapper(dir, log)?;
        }
    }
    Ok(())
}

fn create_mod(p: &NewProject, dir: &Path, log: &mut dyn FnMut(String)) -> Result<(), String> {
    let mc = p.mc_version.trim();
    if mc.is_empty() {
        return Err("не выбрана версия Minecraft".into());
    }
    let url = match p.kind {
        Kind::Fabric => format!("https://github.com/FabricMC/fabric-example-mod/archive/refs/heads/{mc}.zip"),
        Kind::NeoForge => format!("https://github.com/NeoForgeMDKs/MDK-{mc}-ModDevGradle/archive/HEAD.zip"),
        Kind::Forge => {
            log("Узнаю версию Forge…".into());
            let json = http_text("https://files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json")?;
            let v: serde_json::Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
            let fv = v["promos"][format!("{mc}-recommended")].as_str().or_else(|| v["promos"][format!("{mc}-latest")].as_str()).ok_or_else(|| format!("нет Forge для Minecraft {mc}"))?;
            log(format!("Forge {fv}"));
            format!("https://maven.minecraftforge.net/net/minecraftforge/forge/{mc}-{fv}/forge-{mc}-{fv}-mdk.zip")
        }
        _ => unreachable!(),
    };
    log(format!("Скачиваю официальный шаблон {} для Minecraft {mc}…", p.kind.name()));
    download_zip(&url, dir)?;
    for junk in [".github", "README.md", "changelog.txt"] {
        let path = dir.join(junk);
        let _ = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
    }
    let id = sanitize_mod_id(&p.mod_id);
    let pkg = p.package();
    let class = pascal(&p.name);
    log(format!("Настраиваю: id «{id}», пакет {pkg}, класс {class}"));
    let pairs: Vec<(String, String)> = vec![
        ("com.example.examplemod".into(), pkg.clone()),
        ("net.fabricmc.example".into(), pkg.clone()),
        ("com.example".into(), pkg.clone()),
        ("com/example/examplemod".into(), pkg.replace('.', "/")),
        ("com/example".into(), pkg.replace('.', "/")),
        ("examplemod".into(), id.clone()),
        ("modid".into(), id.clone()),
        ("template-mod".into(), id.clone()),
        ("ExampleModClient".into(), format!("{class}Client")),
        ("ExampleMod".into(), class.clone()),
        ("Example Mod".into(), p.name.trim().to_string()),
    ];
    customize(dir, &pairs, &["com.example.examplemod", "net.fabricmc.example", "com.example"], &pkg)?;
    if !dir.join("gradlew").exists() && !dir.join("gradlew.bat").exists() {
        add_gradle_wrapper(dir, log)?;
    }
    Ok(())
}

fn create_paper(p: &NewProject, dir: &Path, log: &mut dyn FnMut(String)) -> Result<(), String> {
    let mc = p.mc_version.trim();
    log("Узнаю версию Paper API…".into());
    let api = paper_versions()?.into_iter().find(|(m, _)| m == mc).map(|(_, v)| v).ok_or_else(|| format!("нет Paper API для Minecraft {mc}"))?;
    let java = java_for_mc(mc);
    let pkg = p.package();
    let class = pascal(&p.name);
    let name = p.name.trim().replace(['\'', '"'], "");
    let api_version = {
        let v = parse_ver(mc);
        if v.first().copied().unwrap_or(0) >= 26 { mc.to_string() } else { v.iter().take(2).map(|n| n.to_string()).collect::<Vec<_>>().join(".") }
    };
    write(&dir.join("settings.gradle"), &format!("rootProject.name = '{name}'\n"))?;
    write(
        &dir.join("build.gradle"),
        &format!(
            r#"plugins {{
    id 'java'
}}

group = '{pkg}'
version = '1.0.0'

repositories {{
    mavenCentral()
    maven {{
        name = 'papermc'
        url = 'https://repo.papermc.io/repository/maven-public/'
    }}
}}

dependencies {{
    compileOnly 'io.papermc.paper:paper-api:{api}'
}}

java {{
    toolchain.languageVersion = JavaLanguageVersion.of({java})
}}

processResources {{
    def props = [version: version]
    inputs.properties props
    filesMatching('plugin.yml') {{
        expand props
    }}
}}
"#
        ),
    )?;
    write(
        &dir.join("src/main/resources/plugin.yml"),
        &format!("name: {class}\nversion: '${{version}}'\nmain: {pkg}.{class}\napi-version: '{api_version}'\ndescription: {name}\n"),
    )?;
    write(
        &dir.join("src/main/java").join(pkg.replace('.', "/")).join(format!("{class}.java")),
        &format!(
            "package {pkg};\n\nimport org.bukkit.plugin.java.JavaPlugin;\n\npublic final class {class} extends JavaPlugin {{\n    @Override\n    public void onEnable() {{\n        getLogger().info(\"{name} включён!\");\n    }}\n\n    @Override\n    public void onDisable() {{\n        getLogger().info(\"{name} выключен\");\n    }}\n}}\n"
        ),
    )?;
    add_gradle_wrapper(dir, log)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(sanitize_mod_id("My Cool Mod!"), "my_cool_mod");
        assert_eq!(sanitize_mod_id("123"), "mod123");
        assert_eq!(pascal("my cool-mod"), "MyCoolMod");
        assert_eq!(sanitize_package("Com.My-Name..mod"), "com.myname.mod");
        assert_eq!(java_for_mc("26.3"), 25);
        assert_eq!(java_for_mc("1.21.1"), 21);
        assert_eq!(java_for_mc("1.20.4"), 17);
        assert_eq!(java_for_mc("1.16.5"), 8);
        let mut v = vec!["1.21.9".to_string(), "26.1".into(), "1.21.10".into(), "26.1.2".into()];
        sort_versions_desc(&mut v);
        assert_eq!(v, vec!["26.1.2", "26.1", "1.21.10", "1.21.9"]);
    }

    #[test]
    fn replace_is_single_pass() {
        let pairs = vec![("com.example.examplemod".to_string(), "com.example.cool".to_string()), ("com.example".into(), "com.example".into()), ("examplemod".into(), "cool".into())];
        assert_eq!(replace_many("package com.example.examplemod; // examplemod", &pairs), "package com.example.cool; // cool");
        assert_eq!(replace_many("Привет modid", &[("modid".into(), "x".into())]), "Привет x");
    }

    /// С сетью: `cargo test -p ferrite-core newproject -- --ignored`.
    #[test]
    #[ignore]
    fn create_real_templates() {
        let base = std::env::var("FERRITE_NP_DIR").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir().join("ferrite-np-real"));
        let _ = std::fs::remove_dir_all(&base);
        let mk = |kind: Kind, build: JavaBuild, name: &str, mc: &str| NewProject {
            kind,
            build,
            name: name.into(),
            location: base.clone(),
            group: "com.example".into(),
            mod_id: name.into(),
            mc_version: mc.into(),
            git: false,
            sample: true,
            java: 21,
        };
        for kind in [Kind::Fabric, Kind::NeoForge, Kind::Forge, Kind::Paper] {
            let versions = mc_versions(kind).unwrap();
            println!("{:?}: {:?}", kind, &versions[..versions.len().min(5)]);
            let p = mk(kind, JavaBuild::Plain, &format!("Cool {}", kind.name()), &versions[0]);
            let dir = create(&p, &mut |l| println!("  {l}")).unwrap();
            assert!(dir.join("build.gradle").exists() || dir.join("build.gradle.kts").exists());
            assert!(dir.join("gradlew.bat").exists(), "{kind:?} без gradlew");
            assert!(dir.join("gradle/wrapper/gradle-wrapper.jar").exists());
        }
        let d = create(&mk(Kind::Java, JavaBuild::Maven, "maven-app", ""), &mut |l| println!("  {l}")).unwrap();
        assert!(d.join("mvnw.cmd").exists() && d.join("pom.xml").exists() && d.join(".mvn/wrapper/maven-wrapper.properties").exists());
        let d = create(&mk(Kind::Java, JavaBuild::Gradle, "gradle-app", ""), &mut |l| println!("  {l}")).unwrap();
        assert!(d.join("gradlew.bat").exists() && d.join("src/main/java/com/example/Main.java").exists());
    }

    #[test]
    fn customize_template_tree() {
        let root = std::env::temp_dir().join(format!("ferrite-np-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        write(&root.join("src/main/java/com/example/ExampleMod.java"), "package com.example;\nclass ExampleMod { String ID = \"modid\"; }\n").unwrap();
        write(&root.join("src/main/resources/modid.mixins.json"), "{\"package\": \"com.example.mixin\"}").unwrap();
        write(&root.join("src/main/resources/assets/modid/icon.png"), "PNG").unwrap();
        let pairs = vec![("com.example".to_string(), "com.example.cool".to_string()), ("modid".into(), "cool".into()), ("ExampleMod".into(), "CoolMod".into())];
        customize(&root, &pairs, &["com.example"], "com.example.cool").unwrap();
        let java = std::fs::read_to_string(root.join("src/main/java/com/example/cool/CoolMod.java")).unwrap();
        assert!(java.contains("package com.example.cool;") && java.contains("class CoolMod") && java.contains("\"cool\""));
        assert!(root.join("src/main/resources/cool.mixins.json").exists());
        assert!(root.join("src/main/resources/assets/cool/icon.png").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
