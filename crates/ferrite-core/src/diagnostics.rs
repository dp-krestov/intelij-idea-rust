//! Разбор вывода компиляторов в ссылки "файл:строка".

use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub path: PathBuf,
    /// 1-based, как в выводе компилятора.
    pub line: usize,
    pub is_error: bool,
}

/// Поддерживаемые форматы:
/// * javac:  `src/Main.java:12: error: ...`
/// * Maven:  `[ERROR] /abs/Main.java:[12,5] ...`
/// * Gradle: `e: file:///abs/Main.kt:12:5 ...` и javac-формат
pub fn parse_location(line: &str) -> Option<Location> {
    let l = line.trim();
    let l = l.strip_prefix("[ERROR]").or_else(|| l.strip_prefix("[WARNING]")).unwrap_or(l).trim();
    let l = l.strip_prefix("e:").or_else(|| l.strip_prefix("w:")).unwrap_or(l).trim();
    let l = l.strip_prefix("file:///").or_else(|| l.strip_prefix("file://")).unwrap_or(l);
    let is_error = line.contains("error") || line.contains("[ERROR]") || line.trim_start().starts_with("e:");

    let idx = l.find(".java:").or_else(|| l.find(".kt:"))?;
    let ext_end = l[idx..].find(':')? + idx;
    let path = &l[..ext_end];
    let rest = &l[ext_end + 1..];
    let rest = rest.strip_prefix('[').unwrap_or(rest);
    let num: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    let line_no = num.parse().ok()?;
    Some(Location { path: PathBuf::from(path), line: line_no, is_error })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn javac() {
        let l = parse_location("src\\com\\a\\Main.java:12: error: ';' expected").unwrap();
        assert_eq!(l.line, 12);
        assert!(l.is_error);
        assert_eq!(l.path, PathBuf::from("src\\com\\a\\Main.java"));
    }

    #[test]
    fn maven() {
        let l = parse_location("[ERROR] C:\\p\\src\\main\\java\\A.java:[7,9] cannot find symbol").unwrap();
        assert_eq!(l.line, 7);
        assert_eq!(l.path, PathBuf::from("C:\\p\\src\\main\\java\\A.java"));
    }

    #[test]
    fn none() {
        assert!(parse_location("BUILD SUCCESSFUL").is_none());
    }
}
