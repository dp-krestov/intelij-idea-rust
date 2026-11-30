//! Поиск установленных JDK (как «Detected SDKs» в IntelliJ) и чтение их версии из файла `release`.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Jdk {
    pub home: PathBuf,
    /// Поставщик для показа: «Amazon Corretto», «Eclipse Temurin», «JetBrains Runtime»…
    pub vendor: String,
    /// Версия для показа: «25.0.5», «1.8.0_472».
    pub version: String,
    /// Основная версия языка: 8, 17, 21, 25…
    pub major: u32,
}

impl Jdk {
    /// Короткое имя, как в списке SDK IntelliJ: `corretto-21`, `temurin-25`, `jbr-17`.
    pub fn short_name(&self) -> String {
        let v = self.vendor.to_ascii_lowercase();
        let prefix = if v.contains("corretto") {
            "corretto"
        } else if v.contains("temurin") {
            "temurin"
        } else if v.contains("jetbrains") {
            "jbr"
        } else if v.contains("zulu") {
            "azul"
        } else if v.contains("liberica") {
            "liberica"
        } else if v.contains("microsoft") {
            "ms"
        } else if v.contains("graal") {
            "graalvm"
        } else if v.contains("oracle") {
            "openjdk"
        } else {
            "jdk"
        };
        format!("{prefix}-{}", self.major)
    }

    /// «Amazon Corretto 25.0.5».
    pub fn description(&self) -> String {
        format!("{} {}", self.vendor, self.version)
    }

    pub fn tool(&self, name: &str) -> PathBuf {
        let exe = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
        self.home.join("bin").join(exe)
    }
}

/// Прочитать JDK по домашней папке. `None`, если это не JDK (нет `bin/javac`).
pub fn read_jdk(home: &Path) -> Option<Jdk> {
    let javac = home.join("bin").join(if cfg!(windows) { "javac.exe" } else { "javac" });
    if !javac.is_file() {
        return None;
    }
    let release = std::fs::read_to_string(home.join("release")).unwrap_or_default();
    let field = |key: &str| {
        release.lines().find_map(|l| {
            let (k, v) = l.split_once('=')?;
            (k.trim() == key).then(|| v.trim().trim_matches('"').to_string())
        })
    };
    let dir_name = home.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let raw = field("JAVA_VERSION").unwrap_or_default();
    let (version, major) = parse_version(&raw)?;
    let implementor = field("IMPLEMENTOR").unwrap_or_default();
    let impl_version = field("IMPLEMENTOR_VERSION").unwrap_or_default().to_lowercase();
    let vendor = vendor_name(&implementor, &impl_version, &dir_name, &home.to_string_lossy().to_lowercase());
    Some(Jdk { home: home.to_path_buf(), vendor, version, major })
}

/// `25.0.5.1` → («25.0.5», 25); `1.8.0_472` → («1.8.0_472», 8); `21` → («21», 21).
fn parse_version(raw: &str) -> Option<(String, u32)> {
    if raw.is_empty() {
        return None;
    }
    if let Some(rest) = raw.strip_prefix("1.") {
        let major = rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
        return Some((raw.to_string(), major));
    }
    let parts: Vec<&str> = raw.split('.').collect();
    let major = parts[0].split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
    Some((parts.iter().take(3).copied().collect::<Vec<_>>().join("."), major))
}

fn vendor_name(implementor: &str, impl_version: &str, dir: &str, path: &str) -> String {
    let i = implementor.to_lowercase();
    let any = |s: &str| i.contains(s) || impl_version.contains(s) || dir.contains(s) || path.contains(s);
    if any("corretto") || i.contains("amazon") {
        "Amazon Corretto".into()
    } else if any("temurin") || i.contains("adoptium") {
        "Eclipse Temurin".into()
    } else if any("jbr") || i.contains("jetbrains") {
        "JetBrains Runtime".into()
    } else if any("zulu") || i.contains("azul") {
        "Azul Zulu".into()
    } else if any("liberica") || i.contains("bellsoft") {
        "BellSoft Liberica".into()
    } else if any("graal") {
        "GraalVM".into()
    } else if i.contains("microsoft") {
        "Microsoft OpenJDK".into()
    } else if i.contains("oracle") {
        "Oracle OpenJDK".into()
    } else if !implementor.is_empty() {
        implementor.to_string()
    } else {
        "JDK".into()
    }
}

/// Папки, где обычно лежат JDK на этой ОС.
fn search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        dirs.push(PathBuf::from(home).join(".jdks"));
    }
    if cfg!(windows) {
        for base in [std::env::var_os("ProgramFiles"), std::env::var_os("ProgramW6432")].into_iter().flatten() {
            let base = PathBuf::from(base);
            for v in ["Java", "Amazon Corretto", "Eclipse Adoptium", "Eclipse Foundation", "Zulu", "Microsoft", "BellSoft", "GraalVM", "OpenJDK"] {
                dirs.push(base.join(v));
            }
        }
    } else if cfg!(target_os = "macos") {
        dirs.push(PathBuf::from("/Library/Java/JavaVirtualMachines"));
    } else {
        dirs.push(PathBuf::from("/usr/lib/jvm"));
        dirs.push(PathBuf::from("/usr/java"));
        dirs.push(PathBuf::from("/opt"));
    }
    dirs
}

/// Все найденные JDK: `JAVA_HOME`, `java` из PATH и типовые папки установки. Отсортированы по версии (новые выше).
pub fn detect() -> Vec<Jdk> {
    let mut homes: Vec<PathBuf> = Vec::new();
    if let Some(h) = std::env::var_os("JAVA_HOME") {
        homes.push(PathBuf::from(h));
    }
    for dir in search_dirs() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            // macOS: <jdk>/Contents/Home.
            let mac = p.join("Contents").join("Home");
            homes.push(if mac.is_dir() { mac } else { p });
        }
    }
    let mut out: Vec<Jdk> = Vec::new();
    for h in homes {
        let canon = h.canonicalize().map(strip_unc).unwrap_or(h);
        if out.iter().any(|j| j.home == canon) {
            continue;
        }
        if let Some(j) = read_jdk(&canon) {
            out.push(j);
        }
    }
    out.sort_by(|a, b| b.major.cmp(&a.major).then_with(|| b.version.cmp(&a.version)));
    out
}

fn strip_unc(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => p,
    }
}

/// Уровни языка Java с описанием, как в списке «Language level» IntelliJ (новые сверху).
pub const LANGUAGE_LEVELS: &[(u32, &str)] = &[
    (25, "Compact source files, module imports"),
    (24, "Stream gatherers, flexible constructor bodies"),
    (23, "Markdown documentation comments"),
    (22, "Unnamed variables and patterns"),
    (21, "Record patterns, pattern matching for switch"),
    (20, "No new language features"),
    (19, "No new language features"),
    (18, "No new language features"),
    (17, "Sealed types, always-strict floating-point semantics"),
    (16, "Records, patterns, local enums and interfaces"),
    (15, "Text blocks"),
    (14, "Switch expressions"),
    (13, "No new language features"),
    (12, "No new language features"),
    (11, "Local variable syntax for lambda parameters"),
    (10, "Local variable type inference"),
    (9, "Modules, private methods in interfaces etc."),
    (8, "Lambdas, type annotations etc."),
];

/// «25 - Compact source files, module imports».
pub fn level_label(level: u32) -> String {
    match LANGUAGE_LEVELS.iter().find(|(l, _)| *l == level) {
        Some((l, d)) => format!("{l} - {d}"),
        None => level.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(parse_version("25.0.5.1"), Some(("25.0.5".into(), 25)));
        assert_eq!(parse_version("1.8.0_472"), Some(("1.8.0_472".into(), 8)));
        assert_eq!(parse_version("21"), Some(("21".into(), 21)));
        assert_eq!(parse_version(""), None);
    }

    #[test]
    fn vendors() {
        assert_eq!(vendor_name("Amazon.com Inc.", "", "", ""), "Amazon Corretto");
        assert_eq!(vendor_name("", "", "corretto-1.8.0_472", ""), "Amazon Corretto");
        assert_eq!(vendor_name("Eclipse Adoptium", "temurin-25", "", ""), "Eclipse Temurin");
        assert_eq!(vendor_name("JetBrains s.r.o.", "", "", ""), "JetBrains Runtime");
        let j = Jdk { home: PathBuf::new(), vendor: "Eclipse Temurin".into(), version: "25.0.5".into(), major: 25 };
        assert_eq!(j.short_name(), "temurin-25");
        assert_eq!(j.description(), "Eclipse Temurin 25.0.5");
        assert_eq!(level_label(21), "21 - Record patterns, pattern matching for switch");
    }
}
