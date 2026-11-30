//! Gradle и Maven: задачи для окна инструмента, распознавание модов Minecraft
//! (Fabric, Quilt, Forge, NeoForge, Architectury, плагины Paper/Spigot) и нужной версии Java.

use std::path::{Path, PathBuf};

use crate::project::BuildSystem;
use crate::runner::Step;

/// Платформа мода/плагина Minecraft, определённая по скрипту сборки.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModLoader {
    Fabric,
    Quilt,
    Forge,
    NeoForge,
    Architectury,
    Paper,
}

impl ModLoader {
    pub fn name(self) -> &'static str {
        match self {
            ModLoader::Fabric => "Fabric",
            ModLoader::Quilt => "Quilt",
            ModLoader::Forge => "Forge",
            ModLoader::NeoForge => "NeoForge",
            ModLoader::Architectury => "Architectury",
            ModLoader::Paper => "Paper/Spigot",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    pub group: String,
    pub name: String,
    pub description: String,
}

impl Task {
    fn new(group: &str, name: &str, description: &str) -> Task {
        Task { group: group.into(), name: name.into(), description: description.into() }
    }
}

#[derive(Clone, Debug, Default)]
pub struct BuildInfo {
    pub system: Option<BuildSystem>,
    pub loader: Option<ModLoader>,
    /// Версия Minecraft из gradle.properties (`minecraft_version`).
    pub minecraft: Option<String>,
    /// Версия Java, которую требует скрипт сборки (toolchain / release / sourceCompatibility).
    pub java: Option<u32>,
    /// Есть ли обёртка gradlew / mvnw в проекте.
    pub wrapper: bool,
    pub tasks: Vec<Task>,
}

fn read(root: &Path, names: &[&str]) -> String {
    names.iter().filter_map(|n| std::fs::read_to_string(root.join(n)).ok()).collect::<Vec<_>>().join("\n")
}

/// Разобрать проект: система сборки, платформа мода, версия Java, стандартные задачи.
pub fn detect(root: &Path) -> BuildInfo {
    let system = BuildSystem::detect(root);
    let mut info = BuildInfo { system: Some(system), ..Default::default() };
    match system {
        BuildSystem::Gradle => {
            let script = read(root, &["build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts"]);
            // Многомодульные проекты модов (Architectury, мультилоадер): смотрим и подпроекты верхнего уровня.
            let mut all = script.clone();
            if let Ok(rd) = std::fs::read_dir(root) {
                for e in rd.flatten().filter(|e| e.path().is_dir()) {
                    all.push_str(&read(&e.path(), &["build.gradle", "build.gradle.kts"]));
                }
            }
            let props = read(root, &["gradle.properties"]);
            info.loader = detect_loader(&all);
            info.minecraft = property(&props, &["minecraft_version", "mc_version", "minecraftVersion"]);
            info.java = java_version_gradle(&all);
            info.wrapper = root.join("gradlew").exists() || root.join("gradlew.bat").exists();
            info.tasks = gradle_tasks(&all, info.loader);
        }
        BuildSystem::Maven => {
            let pom = read(root, &["pom.xml"]);
            info.java = java_version_maven(&pom);
            info.wrapper = root.join("mvnw").exists() || root.join("mvnw.cmd").exists();
            if pom.contains("paper-api") || pom.contains("spigot-api") || pom.contains("bukkit") {
                info.loader = Some(ModLoader::Paper);
            }
            info.tasks = maven_tasks(&pom);
        }
        BuildSystem::Plain => {}
    }
    info
}

fn detect_loader(script: &str) -> Option<ModLoader> {
    let s = script.to_ascii_lowercase();
    if s.contains("dev.architectury.loom") || s.contains("architectury-plugin") {
        Some(ModLoader::Architectury)
    } else if s.contains("org.quiltmc.loom") || s.contains("quilt-loom") {
        Some(ModLoader::Quilt)
    } else if s.contains("fabric-loom") || s.contains("net.fabricmc") {
        Some(ModLoader::Fabric)
    } else if s.contains("net.neoforged") {
        Some(ModLoader::NeoForge)
    } else if s.contains("net.minecraftforge.gradle") || s.contains("minecraftforge") {
        Some(ModLoader::Forge)
    } else if s.contains("paperweight") || s.contains("paper-api") || s.contains("spigot-api") || s.contains("run-paper") {
        Some(ModLoader::Paper)
    } else {
        None
    }
}

fn property(props: &str, keys: &[&str]) -> Option<String> {
    props.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        keys.contains(&k.trim()).then(|| v.trim().to_string())
    })
}

/// Число после `marker` (пропуская пробелы, кавычки, `=`, `(`): `JavaLanguageVersion.of(21)` → 21.
fn numbers_after(text: &str, marker: &str) -> Vec<u32> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find(marker) {
        rest = &rest[i + marker.len()..];
        let t = rest.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '=' | '(' | '"' | '\'' | ':'));
        let t = t.strip_prefix("1_").or_else(|| t.strip_prefix("1.")).unwrap_or(t);
        let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = digits.parse::<u32>() {
            if (6..=40).contains(&n) {
                out.push(n);
            }
        }
    }
    out
}

fn java_version_gradle(script: &str) -> Option<u32> {
    let mut v = Vec::new();
    for m in ["JavaLanguageVersion.of", "JavaVersion.VERSION_", "options.release", "release.set", "sourceCompatibility", "targetCompatibility", "jvmToolchain"] {
        v.extend(numbers_after(script, m));
    }
    v.into_iter().max()
}

fn java_version_maven(pom: &str) -> Option<u32> {
    let mut v = Vec::new();
    for m in ["<maven.compiler.release>", "<release>", "<maven.compiler.source>", "<maven.compiler.target>", "<java.version>"] {
        v.extend(numbers_after(pom, m));
    }
    v.into_iter().max()
}

fn gradle_tasks(script: &str, loader: Option<ModLoader>) -> Vec<Task> {
    let s = script.to_ascii_lowercase();
    let mut t = vec![
        Task::new("build", "build", "Собрать проект и прогнать тесты"),
        Task::new("build", "clean", "Удалить папку build"),
        Task::new("build", "assemble", "Собрать без тестов"),
        Task::new("build", "jar", "Собрать JAR"),
        Task::new("verification", "test", "Запустить тесты"),
        Task::new("verification", "check", "Все проверки"),
    ];
    if s.contains("application") {
        t.push(Task::new("application", "run", "Запустить приложение"));
    }
    if s.contains("org.springframework.boot") {
        t.push(Task::new("application", "bootRun", "Запустить Spring Boot"));
    }
    if s.contains("shadow") {
        t.push(Task::new("shadow", "shadowJar", "Собрать JAR со всеми зависимостями"));
    }
    match loader {
        Some(ModLoader::Fabric | ModLoader::Quilt) => {
            t.push(Task::new("minecraft", "runClient", "Запустить Minecraft с модом"));
            t.push(Task::new("minecraft", "runServer", "Запустить сервер Minecraft с модом"));
            t.push(Task::new("minecraft", "runDatagen", "Сгенерировать данные (datagen)"));
            t.push(Task::new("minecraft", "genSources", "Декомпилировать исходники Minecraft"));
            t.push(Task::new("minecraft", "remapJar", "Собрать готовый JAR мода"));
        }
        Some(ModLoader::Forge | ModLoader::NeoForge) => {
            t.push(Task::new("minecraft", "runClient", "Запустить Minecraft с модом"));
            t.push(Task::new("minecraft", "runServer", "Запустить сервер Minecraft с модом"));
            t.push(Task::new("minecraft", "runData", "Сгенерировать данные (data)"));
            t.push(Task::new("minecraft", "runGameTestServer", "Игровые тесты"));
        }
        Some(ModLoader::Architectury) => {
            t.push(Task::new("minecraft", "fabric:runClient", "Клиент Fabric"));
            t.push(Task::new("minecraft", "neoforge:runClient", "Клиент NeoForge"));
            t.push(Task::new("minecraft", "forge:runClient", "Клиент Forge"));
        }
        Some(ModLoader::Paper) => {
            if s.contains("run-paper") || s.contains("xyz.jpenilla") {
                t.push(Task::new("minecraft", "runServer", "Запустить сервер Paper с плагином"));
            }
            if s.contains("paperweight") {
                t.push(Task::new("minecraft", "reobfJar", "Собрать JAR плагина (reobf)"));
            }
        }
        None => {}
    }
    t
}

fn maven_tasks(pom: &str) -> Vec<Task> {
    let mut t: Vec<Task> = [
        ("clean", "Удалить target"),
        ("validate", "Проверить проект"),
        ("compile", "Скомпилировать"),
        ("test", "Запустить тесты"),
        ("package", "Собрать JAR/WAR"),
        ("verify", "Проверки после сборки"),
        ("install", "Установить в локальный репозиторий"),
    ]
    .iter()
    .map(|(n, d)| Task::new("lifecycle", n, d))
    .collect();
    if pom.contains("spring-boot-maven-plugin") {
        t.push(Task::new("plugins", "spring-boot:run", "Запустить Spring Boot"));
    }
    if pom.contains("exec-maven-plugin") {
        t.push(Task::new("plugins", "exec:java", "Запустить главный класс"));
    }
    t
}

/// Разбор вывода `gradle tasks --all`: строки «имя - описание» под заголовками групп.
pub fn parse_gradle_tasks(output: &str) -> Vec<Task> {
    let mut out = Vec::new();
    let mut group = String::from("other");
    let lines: Vec<&str> = output.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        let l = line.trim_end();
        // Заголовок группы: «Build tasks» + строка из дефисов под ним.
        if lines.get(i + 1).is_some_and(|n| n.starts_with("---") && n.trim_start_matches('-').is_empty()) && l.ends_with(" tasks") {
            group = l.trim_end_matches(" tasks").to_lowercase();
            continue;
        }
        if l.is_empty() || l.starts_with("---") || l.starts_with(' ') || l.starts_with("BUILD") || l.starts_with('>') {
            continue;
        }
        let (name, desc) = match l.split_once(" - ") {
            Some((n, d)) => (n.trim(), d.trim()),
            None => (l.trim(), ""),
        };
        if name.contains(' ') || name.is_empty() {
            continue;
        }
        out.push(Task { group: group.clone(), name: name.into(), description: desc.into() });
    }
    out
}

/// Программа сборки: обёртка проекта или глобальная команда.
fn tool(root: &Path, system: BuildSystem) -> String {
    let (unix, win, global) = match system {
        BuildSystem::Gradle => ("gradlew", "gradlew.bat", "gradle"),
        BuildSystem::Maven => ("mvnw", "mvnw.cmd", "mvn"),
        BuildSystem::Plain => ("", "", ""),
    };
    let local = root.join(if cfg!(windows) { win } else { unix });
    if local.is_file() {
        return local.to_string_lossy().into_owned();
    }
    if cfg!(windows) {
        format!("{global}.cmd")
    } else {
        global.to_string()
    }
}

/// Шаг запуска задачи Gradle/Maven (JDK проекта подставляется в `JAVA_HOME` при запуске).
pub fn task_step(root: &Path, system: BuildSystem, task: &str) -> Option<Step> {
    let args: Vec<String> = match system {
        BuildSystem::Gradle => {
            let mut a: Vec<String> = task.split_whitespace().map(str::to_string).collect();
            a.push("--console=plain".into());
            a
        }
        BuildSystem::Maven => {
            let mut a = vec!["-B".to_string()];
            a.extend(task.split_whitespace().map(str::to_string));
            a
        }
        BuildSystem::Plain => return None,
    };
    Some(Step { program: tool(root, system), args, cwd: root.to_path_buf() })
}

/// Готовые JAR после сборки (`build/libs` у Gradle, `target` у Maven), новые сверху.
pub fn output_jars(root: &Path, system: BuildSystem) -> Vec<PathBuf> {
    let dir = match system {
        BuildSystem::Gradle => root.join("build").join("libs"),
        BuildSystem::Maven => root.join("target"),
        BuildSystem::Plain => return Vec::new(),
    };
    let mut v: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("jar")))
                .map(|p| (std::fs::metadata(&p).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), p))
                .collect()
        })
        .unwrap_or_default();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().map(|(_, p)| p).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fabric_mod() {
        let script = r#"
plugins {
    id 'fabric-loom' version '1.9-SNAPSHOT'
    id 'maven-publish'
}
tasks.withType(JavaCompile).configureEach {
    it.options.release = 21
}
java {
    sourceCompatibility = JavaVersion.VERSION_21
}
"#;
        assert_eq!(detect_loader(script), Some(ModLoader::Fabric));
        assert_eq!(java_version_gradle(script), Some(21));
        let t = gradle_tasks(script, Some(ModLoader::Fabric));
        assert!(t.iter().any(|t| t.name == "runClient"));
        assert!(t.iter().any(|t| t.name == "remapJar"));
    }

    #[test]
    fn forge_and_neoforge() {
        assert_eq!(detect_loader("id 'net.neoforged.moddev' version '2.0.1'"), Some(ModLoader::NeoForge));
        assert_eq!(detect_loader("id 'net.minecraftforge.gradle' version '[6.0,6.2)'"), Some(ModLoader::Forge));
        assert_eq!(java_version_gradle("java.toolchain.languageVersion = JavaLanguageVersion.of(17)"), Some(17));
        assert_eq!(java_version_gradle("sourceCompatibility = JavaVersion.VERSION_1_8"), Some(8));
        assert_eq!(detect_loader("plugins { id(\"io.papermc.paperweight.userdev\") }"), Some(ModLoader::Paper));
        assert_eq!(detect_loader("id 'java'"), None);
    }

    #[test]
    fn maven_java() {
        let pom = "<properties><maven.compiler.release>21</maven.compiler.release></properties><artifactId>paper-api</artifactId>";
        assert_eq!(java_version_maven(pom), Some(21));
        assert_eq!(java_version_maven("<java.version>17</java.version>"), Some(17));
        assert!(maven_tasks(pom).iter().any(|t| t.name == "package"));
    }

    #[test]
    fn parse_tasks_output() {
        let out = "\n> Task :tasks\n\n------------------------------------------------------------\nTasks runnable from root project 'mod'\n------------------------------------------------------------\n\nBuild tasks\n-----------\nassemble - Assembles the outputs of this project.\nbuild - Assembles and tests this project.\n\nFabric tasks\n------------\nrunClient - Starts a development version of the Minecraft client.\ngenSources\n\nBUILD SUCCESSFUL in 2s\n";
        let t = parse_gradle_tasks(out);
        assert!(t.iter().any(|t| t.group == "build" && t.name == "build"));
        assert!(t.iter().any(|t| t.group == "fabric" && t.name == "runClient" && t.description.starts_with("Starts")));
        assert!(t.iter().any(|t| t.name == "genSources"));
        assert!(!t.iter().any(|t| t.name.contains("Tasks")));
    }
}
