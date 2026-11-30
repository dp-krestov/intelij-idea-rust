//! Поиск ошибок до запуска (как подсветка ошибок в IntelliJ).
//!
//! Два уровня:
//! 1. [`check_syntax`] — мгновенно, на Rust, без JVM: незакрытые скобки, строки, комментарии.
//! 2. [`check_with_javac`] — настоящий компилятор в коротком фоновом процессе по несохранённому
//!    тексту: неизвестные символы, типы, пропущенные `;` и всё остальное, что видит javac.
//!    Процесс завершается сразу после проверки — в памяти IDE ничего не остаётся.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::lexer::{tokenize, TokenKind};
use crate::project::{source_root, BuildSystem};
use crate::runner::jdk_tool;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// Диапазон в байтах текущего текста.
    pub start: usize,
    pub end: usize,
    pub message: String,
    pub severity: Severity,
    /// Источник: "syntax" или "javac".
    pub source: &'static str,
}

impl Diagnostic {
    fn new(start: usize, end: usize, message: impl Into<String>, source: &'static str) -> Self {
        Diagnostic { start, end, message: message.into(), severity: Severity::Error, source }
    }
}

// ---------------------------------------------------------------------------
// 1. Мгновенная синтаксическая проверка
// ---------------------------------------------------------------------------

pub fn check_syntax(src: &str) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let mut stack: Vec<(u8, usize)> = Vec::new();
    for t in tokenize(src) {
        let s = t.text(src);
        let (a, b) = (t.start as usize, t.end as usize);
        match t.kind {
            TokenKind::String | TokenKind::Char => {
                let q = if t.kind == TokenKind::String { '"' } else { '\'' };
                let body = s.trim_end_matches('\n');
                if !closed_quote(body, q) {
                    let msg = if q == '"' { "Незакрытый строковый литерал" } else { "Незакрытый символьный литерал" };
                    out.push(Diagnostic::new(a, a + body.len().max(1), msg, "syntax"));
                } else if q == '\'' && body.len() == 2 {
                    out.push(Diagnostic::new(a, b, "Пустой символьный литерал", "syntax"));
                }
            }
            TokenKind::TextBlock if s.len() < 6 || !s.ends_with("\"\"\"") => {
                out.push(Diagnostic::new(a, a + 3, "Незакрытый текстовый блок", "syntax"));
            }
            TokenKind::BlockComment | TokenKind::DocComment if s.len() < 4 || !s.ends_with("*/") => {
                out.push(Diagnostic::new(a, a + 2, "Незакрытый комментарий", "syntax"));
            }
            TokenKind::Punct => match s.as_bytes()[0] {
                c @ (b'(' | b'[' | b'{') => stack.push((c, a)),
                c @ (b')' | b']' | b'}') => {
                    let open = match c {
                        b')' => b'(',
                        b']' => b'[',
                        _ => b'{',
                    };
                    if stack.last().map(|x| x.0) == Some(open) {
                        stack.pop();
                    } else if let Some(pos) = stack.iter().rposition(|x| x.0 == open) {
                        // Пропущены закрывающие скобки внутри: сообщаем о каждой.
                        for (o, off) in stack.drain(pos + 1..).rev() {
                            out.push(Diagnostic::new(off, off + 1, format!("Ожидается '{}'", closing(o)), "syntax"));
                        }
                        stack.pop();
                    } else {
                        out.push(Diagnostic::new(a, b, format!("Лишняя '{}'", c as char), "syntax"));
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
    for (o, off) in stack {
        out.push(Diagnostic::new(off, off + 1, format!("'{}' не закрыта: ожидается '{}'", o as char, closing(o)), "syntax"));
    }
    out.sort_by_key(|d| d.start);
    out
}

fn closing(c: u8) -> char {
    match c {
        b'(' => ')',
        b'[' => ']',
        _ => '}',
    }
}

fn closed_quote(s: &str, q: char) -> bool {
    if s.len() < 2 || !s.ends_with(q) {
        return false;
    }
    // Кавычка в конце не должна быть экранирована (чётное число `\` перед ней).
    let inner = &s[..s.len() - 1];
    let backslashes = inner.bytes().rev().take_while(|&b| b == b'\\').count();
    backslashes % 2 == 0 && inner.len() >= 1
}

// ---------------------------------------------------------------------------
// 2. Проверка настоящим компилятором
// ---------------------------------------------------------------------------

/// Проверяет несохранённый `text` файла `file` в контексте проекта `root`.
/// Возвращает `Err`, если javac не найден/не запустился.
pub fn check_with_javac(root: &Path, file: &Path, text: &str) -> std::io::Result<Vec<Diagnostic>> {
    let work = root.join(".ferrite").join("check");
    let src_dir = work.join("src");
    let out_dir = work.join("out");
    std::fs::create_dir_all(&src_dir)?;
    std::fs::create_dir_all(&out_dir)?;
    let name = file.file_name().ok_or_else(|| std::io::Error::other("нет имени файла"))?;
    let shadow = src_dir.join(name);
    std::fs::write(&shadow, text)?;

    let build = BuildSystem::detect(root);
    let mut cp: Vec<PathBuf> = Vec::new();
    for dir in ["target/classes", "build/classes/java/main"] {
        let p = root.join(dir);
        if p.is_dir() {
            cp.push(p);
        }
    }
    cp.extend(crate::runner::library_classpath(root));
    // Classpath зависимостей Maven/Gradle, если IDE его уже вычислила (см. `cache_maven_classpath`).
    if let Ok(extra) = std::fs::read_to_string(root.join(".ferrite").join("classpath.txt")) {
        cp.extend(std::env::split_paths(extra.trim()).filter(|p| !p.as_os_str().is_empty()));
    }

    let mut args: Vec<String> = vec![
        "-J-Duser.language=en".into(),
        "-J-Dstdout.encoding=UTF-8".into(),
        "-J-Dstderr.encoding=UTF-8".into(),
        // Быстрый старт и мало памяти для короткоживущей JVM.
        "-J-XX:+UseSerialGC".into(),
        "-J-XX:TieredStopAtLevel=1".into(),
        "-J-Xss2m".into(),
        "-encoding".into(),
        "UTF-8".into(),
        "-proc:none".into(),
        "-implicit:none".into(),
        "-Xmaxerrs".into(),
        "200".into(),
        // Остановиться после анализа — байткод не нужен.
        "-XDshould-stop.ifNoError=FLOW".into(),
        // И не останавливаться на первой синтаксической ошибке: продолжить разбор типов,
        // чтобы показать все ошибки файла сразу, как IntelliJ.
        "-XDshould-stop.ifError=FLOW".into(),
        "-d".into(),
        out_dir.to_string_lossy().into_owned(),
        "-sourcepath".into(),
        sourcepath(root, file, text),
    ];
    // Уровень языка проекта (Project Structure): ошибки как у компилятора этой версии.
    args.extend(crate::runner::release_args());
    if !cp.is_empty() {
        args.push("-cp".into());
        args.push(std::env::join_paths(&cp).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
    }
    args.push(shadow.to_string_lossy().into_owned());

    let mut cmd = Command::new(jdk_tool("javac"));
    cmd.args(&args).current_dir(root).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn()?;
    let mut stderr = child.stderr.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let reader = std::thread::spawn(move || {
        use std::io::Read;
        let mut s = Vec::new();
        let _ = stderr.read_to_end(&mut s);
        let _ = stdout.read_to_end(&mut s);
        s
    });
    let started = Instant::now();
    loop {
        if child.try_wait()?.is_some() {
            break;
        }
        if started.elapsed() > Duration::from_secs(60) {
            let _ = child.kill();
            return Err(std::io::Error::other("javac: превышено время ожидания"));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let output = String::from_utf8_lossy(&reader.join().unwrap_or_default()).into_owned();
    let mut diags = parse_javac(&output, &shadow.to_string_lossy(), text);
    if build != BuildSystem::Plain && !root.join(".ferrite").join("classpath.txt").is_file() {
        // Без classpath зависимостей ошибки "package ... does not exist" — ложные.
        diags.retain(|d| !d.message.contains("does not exist"));
    }
    Ok(diags)
}

/// Пути поиска исходников: корень, вычисленный по `package` файла (надёжно, даже если проект
/// открыт "не с того" уровня), плюс стандартный корень проекта.
fn sourcepath(root: &Path, file: &Path, text: &str) -> String {
    let pkg = crate::outline::outline(text).package;
    let mut paths: Vec<PathBuf> = Vec::new();
    if let Some(p) = crate::project::source_root_from_package(file, pkg.as_deref()) {
        paths.push(p);
    }
    let std_root = source_root(root);
    if !paths.contains(&std_root) {
        paths.push(std_root);
    }
    std::env::join_paths(&paths).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Разбор вывода javac:
/// ```text
/// C:\p\Main.java:12: error: ';' expected
///         int x = 5
///                  ^
/// ```
pub fn parse_javac(output: &str, file: &str, text: &str) -> Vec<Diagnostic> {
    let lines: Vec<&str> = output.lines().collect();
    let file_name = Path::new(file).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i];
        let Some((path, line_no, sev, msg)) = header(l) else {
            i += 1;
            continue;
        };
        i += 1;
        let mut message = msg.to_string();
        let mut col: Option<usize> = None;
        // Дальше: (доп. строки сообщения)*, строка исходника, строка с `^`.
        let mut j = i;
        while j < lines.len() && j < i + 12 && header(lines[j]).is_none() {
            let t = lines[j];
            if !t.trim().is_empty() && t.trim() == "^" {
                col = Some(t.chars().take_while(|c| *c != '^').count());
                j += 1;
                break;
            }
            j += 1;
        }
        // После `^` javac печатает уточнения с отступом ("  symbol: ...").
        while j < lines.len() && header(lines[j]).is_none() && lines[j].starts_with("  ") {
            j += 1;
        }
        // Доп. строки вида "  symbol:   variable foo" полезны в подсказке.
        for t in &lines[i..j] {
            let tt = t.trim();
            if tt.starts_with("symbol:") || tt.starts_with("location:") || tt.starts_with("required:") || tt.starts_with("found:") {
                message.push('\n');
                message.push_str(tt);
            }
        }
        i = j;
        let same_file = Path::new(path).file_name().is_some_and(|n| n.to_string_lossy() == file_name);
        if !same_file {
            continue;
        }
        let ls = crate::line_start_byte(text, line_no.saturating_sub(1));
        let line_end = text[ls..].find('\n').map(|x| ls + x).unwrap_or(text.len());
        let line_text = &text[ls..line_end];
        let start = match col {
            Some(c) => ls + line_text.char_indices().nth(c).map(|(b, _)| b).unwrap_or(line_text.len()),
            None => ls + (line_text.len() - line_text.trim_start().len()),
        };
        let mut start = start.min(text.len());
        // javac указывает на `.` в `obj.unknown()` — подчёркиваем само имя после точки.
        if text[start..].starts_with('.') && text[start + 1..].chars().next().is_some_and(|c| c.is_alphabetic() || c == '_') {
            start += 1;
        }
        let end = token_end(text, start, line_end);
        out.push(Diagnostic { start, end, message, severity: sev, source: "javac" });
    }
    out
}

/// `path:line: error: msg` → (path, line, severity, msg). Путь может содержать `C:`.
fn header(l: &str) -> Option<(&str, usize, Severity, &str)> {
    for (marker, sev) in [(": error: ", Severity::Error), (": warning: ", Severity::Warning)] {
        if let Some(p) = l.find(marker) {
            let head = &l[..p];
            let colon = head.rfind(':')?;
            let line_no: usize = head[colon + 1..].parse().ok()?;
            return Some((&head[..colon], line_no, sev, &l[p + marker.len()..]));
        }
    }
    None
}

/// Конец "слова" для подчёркивания: идентификатор целиком или 1 символ.
fn token_end(text: &str, start: usize, line_end: usize) -> usize {
    let rest = &text[start..line_end.max(start)];
    let ident: usize = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$').map(|c| c.len_utf8()).sum();
    if ident > 0 {
        start + ident
    } else {
        start + rest.chars().next().map(|c| c.len_utf8()).unwrap_or(0)
    }
}

/// Один раз вычисляет classpath зависимостей Maven (`mvn dependency:build-classpath`)
/// и кэширует его в `.ferrite/classpath.txt`, чтобы проверка видела библиотеки.
pub fn cache_maven_classpath(root: &Path) -> std::io::Result<bool> {
    if BuildSystem::detect(root) != BuildSystem::Maven {
        return Ok(false);
    }
    let out = root.join(".ferrite").join("classpath.txt");
    if out.is_file() {
        return Ok(true);
    }
    std::fs::create_dir_all(root.join(".ferrite"))?;
    let mvn = if root.join(if cfg!(windows) { "mvnw.cmd" } else { "mvnw" }).is_file() {
        root.join(if cfg!(windows) { "mvnw.cmd" } else { "mvnw" }).to_string_lossy().into_owned()
    } else if cfg!(windows) {
        "mvn.cmd".into()
    } else {
        "mvn".into()
    };
    let mut cmd = Command::new(mvn);
    cmd.args(["-q", "-B", "dependency:build-classpath", &format!("-Dmdep.outputFile={}", out.display())])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    Ok(cmd.status()?.success() && out.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syntax_ok() {
        let src = "class A { void f() { int[] a = {1, 2}; String s = \"x\\\"y\"; char c = '\\''; } }";
        assert!(check_syntax(src).is_empty(), "{:?}", check_syntax(src));
    }

    #[test]
    fn syntax_errors() {
        let src = "class A {\n  void f() {\n    String s = \"abc;\n  }\n";
        let d = check_syntax(src);
        assert!(d.iter().any(|d| d.message.contains("строковый")), "{d:?}");
        assert!(d.iter().any(|d| d.message.contains("не закрыта")), "{d:?}");

        let d = check_syntax("class A { void f() ) }");
        assert!(d.iter().any(|d| d.message.contains("Лишняя ')'")), "{d:?}");

        let d = check_syntax("class A { void f() { foo(1; } }");
        assert!(d.iter().any(|d| d.message.contains("Ожидается ')'")), "{d:?}");

        let d = check_syntax("/* oops");
        assert_eq!(d[0].message, "Незакрытый комментарий");
    }

    #[test]
    fn parses_javac_output() {
        let text = "public class Main {\n    void f() {\n        int x = 5\n        foo();\n    }\n}\n";
        let out = "C:\\p\\.ferrite\\check\\src\\Main.java:3: error: ';' expected\n        int x = 5\n                 ^\n\
C:\\p\\.ferrite\\check\\src\\Main.java:4: error: cannot find symbol\n        foo();\n        ^\n  symbol:   method foo()\n  location: class Main\n\
C:\\p\\Other.java:1: error: elsewhere\nx\n^\n2 errors\n";
        let d = parse_javac(out, "C:\\p\\.ferrite\\check\\src\\Main.java", text);
        assert_eq!(d.len(), 2, "{d:?}");
        assert_eq!(d[0].start, text.find("= 5").unwrap() + 3); // позиция сразу после `5`
        assert_eq!(&text[d[1].start..d[1].end], "foo");
        assert!(d[1].message.contains("symbol:   method foo()"));
    }
}
