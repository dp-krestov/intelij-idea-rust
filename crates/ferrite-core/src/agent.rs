//! AI-агент IDE: диалог с языковой моделью, которая читает и меняет код проекта
//! через инструменты. Каждый вызов инструмента проходит через IDE: интерфейс решает,
//! спросить пользователя или выполнить сразу (по настройкам), агент всегда ждёт ответа.
//!
//! Поддерживаются два протокола:
//! - **Anthropic Messages API** (`/v1/messages`, потоковый SSE);
//! - **OpenAI-совместимый Chat Completions** (`/chat/completions`) — OpenAI, OpenRouter,
//!   DeepSeek, локальные Ollama / LM Studio и другие.
//!
//! HTTP-запросы выполняет системный `curl` (есть в Windows 10+, macOS и Linux): никаких
//! TLS-библиотек в IDE, ключ API передаётся curl через stdin, а не в командной строке.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::project::{is_ignored, is_text_file};

// ---------------------------------------------------------------- настройки

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Anthropic,
    OpenAi,
}

impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Provider::Anthropic => "Anthropic",
            Provider::OpenAi => "OpenAI-compatible",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AgentConfig {
    pub provider: Provider,
    /// Базовый адрес: `https://api.anthropic.com`, `https://api.openai.com/v1`, `http://localhost:11434/v1`…
    pub base_url: String,
    /// Ключ API; пустой — берётся из `ANTHROPIC_API_KEY` / `OPENAI_API_KEY`.
    pub api_key: String,
    pub model: String,
    /// Усилие модели Claude: low / medium / high / xhigh / max (пусто — по умолчанию модели).
    pub effort: String,
}

impl Default for AgentConfig {
    fn default() -> Self {
        AgentConfig {
            provider: Provider::Anthropic,
            base_url: "https://api.anthropic.com".into(),
            api_key: String::new(),
            model: "claude-opus-5-5".into(),
            effort: "high".into(),
        }
    }
}

/// Готовые варианты для окна настроек: (название, протокол, адрес, модель по умолчанию).
pub const PRESETS: &[(&str, Provider, &str, &str)] = &[
    ("Anthropic (Claude)", Provider::Anthropic, "https://api.anthropic.com", "claude-opus-5-5"),
    ("OpenAI", Provider::OpenAi, "https://api.openai.com/v1", ""),
    ("Google Gemini", Provider::OpenAi, "https://generativelanguage.googleapis.com/v1beta/openai", ""),
    ("OpenRouter", Provider::OpenAi, "https://openrouter.ai/api/v1", ""),
    ("DeepSeek", Provider::OpenAi, "https://api.deepseek.com/v1", "deepseek-chat"),
    ("Ollama (локально)", Provider::OpenAi, "http://localhost:11434/v1", ""),
    ("LM Studio (локально)", Provider::OpenAi, "http://localhost:1234/v1", ""),
];

impl AgentConfig {
    fn key(&self) -> String {
        if !self.api_key.trim().is_empty() {
            return self.api_key.trim().to_string();
        }
        let var = match self.provider {
            Provider::Anthropic => "ANTHROPIC_API_KEY",
            Provider::OpenAi => "OPENAI_API_KEY",
        };
        std::env::var(var).unwrap_or_default()
    }

    fn endpoint(&self) -> String {
        let base = self.base_url.trim().trim_end_matches('/');
        match self.provider {
            Provider::Anthropic => {
                if base.ends_with("/v1") {
                    format!("{base}/messages")
                } else {
                    format!("{base}/v1/messages")
                }
            }
            Provider::OpenAi => format!("{base}/chat/completions"),
        }
    }
}

// ---------------------------------------------------------------- инструменты

/// Вид действия инструмента — от него зависит, нужно ли спрашивать пользователя.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolKind {
    Read,
    Write,
    Run,
}

pub fn tool_kind(name: &str) -> ToolKind {
    match name {
        "write_file" | "edit_file" => ToolKind::Write,
        "run_command" | "ide_run_build_task" | "ide_run_main" | "ide_stop" => ToolKind::Run,
        _ => ToolKind::Read,
    }
}

/// Инструменты, которые выполняет сама IDE (интерфейс): запуск задач Gradle/Maven и программы,
/// открытие файла, вывод консоли. Результат присылает интерфейс в [`AgentCmd::Decide::result`].
pub fn is_ide_tool(name: &str) -> bool {
    matches!(name, "ide_project_info" | "ide_run_build_task" | "ide_run_main" | "ide_stop" | "ide_open_file" | "ide_get_run_output")
}

fn tool_specs() -> Vec<(&'static str, &'static str, Value)> {
    vec![
        (
            "list_files",
            "List files and folders in a project directory (relative to the project root). Folders end with '/'.",
            json!({"type": "object", "properties": {
                "path": {"type": "string", "description": "Directory relative to the project root; '.' for the root"},
                "depth": {"type": "integer", "description": "How many levels to descend (1-4, default 2)"}
            }, "required": ["path"]}),
        ),
        (
            "read_file",
            "Read a text file of the project. Lines are returned with numbers. Use start_line/end_line for large files.",
            json!({"type": "object", "properties": {
                "path": {"type": "string", "description": "File path relative to the project root"},
                "start_line": {"type": "integer", "description": "First line (1-based), optional"},
                "end_line": {"type": "integer", "description": "Last line (inclusive), optional"}
            }, "required": ["path"]}),
        ),
        (
            "search",
            "Search the project's text files for a substring (case-insensitive). Returns file:line: text.",
            json!({"type": "object", "properties": {
                "query": {"type": "string", "description": "Text to find"}
            }, "required": ["query"]}),
        ),
        (
            "edit_file",
            "Replace exactly one occurrence of old_string with new_string in a file. old_string must match the file exactly (including indentation) and be unique. The user reviews the change before it is applied.",
            json!({"type": "object", "properties": {
                "path": {"type": "string"},
                "old_string": {"type": "string", "description": "Exact text to replace (must occur once)"},
                "new_string": {"type": "string", "description": "Replacement text"}
            }, "required": ["path", "old_string", "new_string"]}),
        ),
        (
            "write_file",
            "Create a new file or overwrite a file with the given content. Prefer edit_file for changes to existing files. The user reviews the change before it is applied.",
            json!({"type": "object", "properties": {
                "path": {"type": "string"},
                "content": {"type": "string", "description": "Full file content"}
            }, "required": ["path", "content"]}),
        ),
        (
            "run_command",
            "Run a shell command in the project root (cmd on Windows, sh elsewhere), e.g. a build or tests. Output is truncated. The user approves each command.",
            json!({"type": "object", "properties": {
                "command": {"type": "string"}
            }, "required": ["command"]}),
        ),
        (
            "ide_project_info",
            "Get IDE project info: build system (Gradle/Maven/plain javac), Minecraft mod loader and version if any, required Java version, project JDK, the file open in the editor, and the available Gradle/Maven tasks.",
            json!({"type": "object", "properties": {}}),
        ),
        (
            "ide_run_build_task",
            "Run a Gradle or Maven task in the IDE's Run window with the project JDK (e.g. 'build', 'clean build', 'runClient', 'test', 'package'). Waits until it finishes and returns the exit status and the end of the output. The user approves each run.",
            json!({"type": "object", "properties": {
                "task": {"type": "string", "description": "Task name(s) as typed after gradlew/mvn, e.g. 'build' or 'clean build'"}
            }, "required": ["task"]}),
        ),
        (
            "ide_run_main",
            "Compile and run the program in the IDE like the Run button (▶). Optionally pass the fully qualified main class. Waits until it finishes and returns the output. Programs that read stdin wait for the user to type in the Run console.",
            json!({"type": "object", "properties": {
                "main_class": {"type": "string", "description": "Fully qualified main class, e.g. app.Main (optional)"}
            }}),
        ),
        (
            "ide_stop",
            "Stop the process currently running in the IDE's Run window.",
            json!({"type": "object", "properties": {}}),
        ),
        (
            "ide_open_file",
            "Open a project file in the IDE editor for the user, optionally at a line.",
            json!({"type": "object", "properties": {
                "path": {"type": "string"},
                "line": {"type": "integer", "description": "1-based line, optional"}
            }, "required": ["path"]}),
        ),
        (
            "ide_get_run_output",
            "Get the last lines of the IDE's Run window output (from the last build/run).",
            json!({"type": "object", "properties": {
                "lines": {"type": "integer", "description": "How many last lines (default 100)"}
            }}),
        ),
        (
            "ide_check_file",
            "Compile-check a Java file with javac (like the IDE's error highlighting) and return errors and warnings with line numbers. For Gradle/Maven projects whose libraries are not on the classpath, unresolved-symbol errors may be false.",
            json!({"type": "object", "properties": {
                "path": {"type": "string"}
            }, "required": ["path"]}),
        ),
    ]
}

/// Короткое описание вызова для карточки в чате: «read_file src/Main.java».
pub fn describe_call(name: &str, input: &Value) -> String {
    let s = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    match name {
        "list_files" => format!("Просмотр папки {}", if s("path").is_empty() { ".".into() } else { s("path") }),
        "read_file" => format!("Чтение {}", s("path")),
        "search" => format!("Поиск «{}»", s("query")),
        "edit_file" => format!("Правка {}", s("path")),
        "write_file" => format!("Запись {}", s("path")),
        "run_command" => format!("Команда: {}", s("command")),
        "ide_project_info" => "Сведения о проекте".into(),
        "ide_run_build_task" => format!("Задача сборки: {}", s("task")),
        "ide_run_main" => if s("main_class").is_empty() { "Запуск программы (▶)".into() } else { format!("Запуск {}", s("main_class")) },
        "ide_stop" => "Остановить запущенный процесс".into(),
        "ide_open_file" => format!("Открыть в редакторе {}", s("path")),
        "ide_get_run_output" => "Вывод окна Run".into(),
        "ide_check_file" => format!("Проверка ошибок {}", s("path")),
        other => other.to_string(),
    }
}

/// Путь внутри проекта; выход за корень (`..`, абсолютные пути вне проекта) запрещён.
fn resolve(root: &Path, rel: &str) -> Result<PathBuf, String> {
    let rel = rel.trim();
    let p = Path::new(rel);
    let joined = if p.is_absolute() { p.to_path_buf() } else { root.join(p) };
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            Component::ParentDir => {
                if !out.pop() {
                    return Err("путь выходит за пределы проекта".into());
                }
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    if !out.starts_with(root) {
        return Err(format!("путь вне проекта: {rel}"));
    }
    Ok(out)
}

const MAX_OUTPUT: usize = 30_000;

fn truncate(mut s: String) -> String {
    if s.len() > MAX_OUTPUT {
        let mut cut = MAX_OUTPUT;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
        s.push_str("\n… (вывод обрезан)");
    }
    s
}

/// Выполнить инструмент. `Ok` — текст результата для модели, `Err` — текст ошибки.
pub fn run_tool(root: &Path, name: &str, input: &Value) -> Result<String, String> {
    let s = |k: &str| input.get(k).and_then(Value::as_str).map(str::to_string);
    let req = |k: &str| s(k).ok_or_else(|| format!("нет параметра «{k}»"));
    match name {
        "list_files" => {
            let dir = resolve(root, &s("path").unwrap_or_else(|| ".".into()))?;
            let depth = input.get("depth").and_then(Value::as_u64).unwrap_or(2).clamp(1, 4) as usize;
            let mut out = String::new();
            let mut count = 0;
            list_dir(root, &dir, depth, 0, &mut out, &mut count);
            if out.is_empty() {
                return Err(format!("папка пуста или не существует: {}", dir.display()));
            }
            Ok(truncate(out))
        }
        "read_file" => {
            let path = resolve(root, &req("path")?)?;
            let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let start = input.get("start_line").and_then(Value::as_u64).unwrap_or(1).max(1) as usize;
            let end = input.get("end_line").and_then(Value::as_u64).map(|v| v as usize).unwrap_or(usize::MAX);
            let mut out = String::new();
            let total = text.lines().count();
            for (i, line) in text.lines().enumerate().skip(start - 1).take(end.saturating_sub(start - 1).min(2000)) {
                out.push_str(&format!("{:>5}\t{line}\n", i + 1));
            }
            if end == usize::MAX && total > start - 1 + 2000 {
                out.push_str(&format!("… всего строк: {total}; используйте start_line/end_line\n"));
            }
            Ok(truncate(out))
        }
        "search" => {
            let q = req("query")?.to_lowercase();
            if q.is_empty() {
                return Err("пустой запрос".into());
            }
            let mut out = String::new();
            let mut hits = 0;
            search_dir(root, root, &q, &mut out, &mut hits);
            if hits == 0 {
                Ok("ничего не найдено".into())
            } else {
                Ok(truncate(out))
            }
        }
        "edit_file" => {
            let path = resolve(root, &req("path")?)?;
            let old = req("old_string")?;
            let new = req("new_string")?;
            let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let n = text.matches(&old).count();
            if old.is_empty() || n == 0 {
                return Err("old_string не найден в файле — прочитайте файл и повторите".into());
            }
            if n > 1 {
                return Err(format!("old_string встречается {n} раз — добавьте больше контекста"));
            }
            std::fs::write(&path, text.replacen(&old, &new, 1)).map_err(|e| e.to_string())?;
            Ok(format!("файл изменён: {}", rel(root, &path)))
        }
        "write_file" => {
            let path = resolve(root, &req("path")?)?;
            let content = req("content")?;
            let existed = path.exists();
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            std::fs::write(&path, content).map_err(|e| e.to_string())?;
            Ok(format!("{}: {}", if existed { "файл перезаписан" } else { "файл создан" }, rel(root, &path)))
        }
        "run_command" => {
            let cmd = req("command")?;
            run_shell(root, &cmd, Duration::from_secs(180))
        }
        "ide_check_file" => {
            let path = resolve(root, &req("path")?)?;
            let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            // Синтаксис (быстрая проверка IDE) + javac по тексту файла.
            let mut diags = crate::check::check_syntax(&text);
            if let Ok(more) = crate::check::check_with_javac(root, &path, &text) {
                for d in more {
                    if !diags.iter().any(|x| x.start == d.start && x.message == d.message) {
                        diags.push(d);
                    }
                }
            }
            if diags.is_empty() {
                return Ok(format!("{}: ошибок и предупреждений нет", rel(root, &path)));
            }
            diags.sort_by_key(|d| d.start);
            let mut out = String::new();
            for d in diags.iter().take(100) {
                let line = text[..d.start.min(text.len())].matches('\n').count() + 1;
                let sev = if d.severity == crate::check::Severity::Error { "error" } else { "warning" };
                out.push_str(&format!("{}:{line}: {sev}: {}\n", rel(root, &path), d.message));
            }
            Ok(truncate(out))
        }
        other => Err(format!("неизвестный инструмент: {other}")),
    }
}

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

fn list_dir(root: &Path, dir: &Path, depth: usize, level: usize, out: &mut String, count: &mut usize) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| (!e.path().is_dir(), e.file_name()));
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        if is_ignored(&name) || name == ".ferrite" {
            continue;
        }
        *count += 1;
        if *count > 800 {
            out.push_str("…\n");
            return;
        }
        let p = e.path();
        let is_dir = p.is_dir();
        out.push_str(&format!("{}{}{}\n", "  ".repeat(level), rel(root, &p), if is_dir { "/" } else { "" }));
        if is_dir && level + 1 < depth {
            list_dir(root, &p, depth, level + 1, out, count);
        }
    }
}

fn search_dir(root: &Path, dir: &Path, q: &str, out: &mut String, hits: &mut usize) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if *hits >= 200 {
            return;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        if is_ignored(&name) || name == ".ferrite" {
            continue;
        }
        let p = e.path();
        if p.is_dir() {
            search_dir(root, &p, q, out, hits);
        } else if is_text_file(&p) {
            let Ok(text) = std::fs::read_to_string(&p) else { continue };
            for (i, line) in text.lines().enumerate() {
                if line.to_lowercase().contains(q) {
                    out.push_str(&format!("{}:{}: {}\n", rel(root, &p), i + 1, line.trim()));
                    *hits += 1;
                    if *hits >= 200 {
                        out.push_str("… (первые 200 совпадений)\n");
                        return;
                    }
                }
            }
        }
    }
}

fn run_shell(root: &Path, cmd: &str, timeout: Duration) -> Result<String, String> {
    let mut c = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", cmd]);
        c
    } else {
        let mut c = Command::new("sh");
        c.args(["-c", cmd]);
        c
    };
    c.current_dir(root).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    no_window(&mut c);
    let mut child = c.spawn().map_err(|e| format!("не удалось запустить: {e}"))?;
    let mut so = child.stdout.take().unwrap();
    let mut se = child.stderr.take().unwrap();
    let t1 = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = so.read_to_end(&mut v);
        v
    });
    let t2 = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = se.read_to_end(&mut v);
        v
    });
    let start = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            break Some(s);
        }
        if start.elapsed() > timeout {
            let _ = child.kill();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let mut out = String::from_utf8_lossy(&t1.join().unwrap_or_default()).into_owned();
    let err = String::from_utf8_lossy(&t2.join().unwrap_or_default()).into_owned();
    if !err.is_empty() {
        out.push_str(&err);
    }
    let code = match status {
        Some(s) => s.code().map(|c| c.to_string()).unwrap_or_else(|| "?".into()),
        None => "превышено время ожидания".into(),
    };
    Ok(truncate(format!("{out}\n[код завершения: {code}]")))
}

fn no_window(_c: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        _c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
}

// ---------------------------------------------------------------- HTTP через curl

/// Значение для файла конфигурации curl (`-K`): в кавычках, с экранированием.
fn curl_quote(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => o.push_str("\\\\"),
            '"' => o.push_str("\\\""),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

const STATUS_MARK: &str = "__FERRITE_HTTP_STATUS__:";

/// POST с потоковым ответом. Каждая строка тела передаётся в `on_line`.
/// Возвращает код HTTP и (при ошибке) тело ответа целиком.
fn post_stream(
    url: &str,
    headers: &[(String, String)],
    body: &Value,
    child_slot: &Arc<Mutex<Option<Child>>>,
    cancel: &AtomicBool,
    mut on_line: impl FnMut(&str),
) -> Result<(), String> {
    let tmp = std::env::temp_dir().join(format!("ferrite-agent-{}-{}.json", std::process::id(), rand_id()));
    std::fs::write(&tmp, serde_json::to_vec(body).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let mut cfg = String::new();
    cfg.push_str(&format!("url = {}\n", curl_quote(url)));
    cfg.push_str("request = \"POST\"\n");
    cfg.push_str("silent\nshow-error\nno-buffer\n");
    cfg.push_str("connect-timeout = 20\n");
    for (k, v) in headers {
        cfg.push_str(&format!("header = {}\n", curl_quote(&format!("{k}: {v}"))));
    }
    cfg.push_str(&format!("data-binary = {}\n", curl_quote(&format!("@{}", tmp.display()))));
    cfg.push_str(&format!("write-out = {}\n", curl_quote(&format!("\n{STATUS_MARK}%{{http_code}}\n"))));
    let mut cmd = Command::new(if cfg!(windows) { "curl.exe" } else { "curl" });
    cmd.args(["-K", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    no_window(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| format!("не найден curl: {e}"))?;
    {
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(cfg.as_bytes()).map_err(|e| e.to_string())?;
    }
    let stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    *child_slot.lock().unwrap() = Some(child);
    let mut status: Option<u16> = None;
    let mut raw = String::new();
    let reader = BufReader::new(stdout);
    for line in reader.lines() {
        let Ok(line) = line else { break };
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if let Some(code) = line.strip_prefix(STATUS_MARK) {
            status = code.trim().parse().ok();
            continue;
        }
        if raw.len() < 64 * 1024 {
            raw.push_str(&line);
            raw.push('\n');
        }
        on_line(&line);
    }
    let mut err = String::new();
    let _ = stderr.read_to_string(&mut err);
    if let Some(mut c) = child_slot.lock().unwrap().take() {
        let _ = c.wait();
    }
    let _ = std::fs::remove_file(&tmp);
    if cancel.load(Ordering::Relaxed) {
        return Err("остановлено".into());
    }
    match status {
        Some(code) if (200..300).contains(&code) => Ok(()),
        Some(code) => Err(format!("HTTP {code}: {}", api_error_text(&raw))),
        None => Err(if err.trim().is_empty() { "нет ответа от сервера".into() } else { err.trim().to_string() }),
    }
}

fn rand_id() -> u64 {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    (t as u64) ^ ((t >> 64) as u64)
}

/// Текст ошибки API из тела ответа (`{"error":{"message":…}}`), иначе тело как есть.
fn api_error_text(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        if let Some(m) = v.pointer("/error/message").and_then(Value::as_str) {
            return m.to_string();
        }
        if let Some(m) = v.get("error").and_then(Value::as_str) {
            return m.to_string();
        }
    }
    trimmed.chars().take(400).collect()
}

// ---------------------------------------------------------------- события и команды

#[derive(Debug, Clone)]
pub enum AgentEvent {
    /// Кусок ответа модели.
    Text(String),
    /// Модель хочет вызвать инструмент; агент ждёт [`AgentCmd::Decide`] с тем же `id`.
    ToolCall { id: String, name: String, input: Value },
    /// Результат инструмента (или отказ пользователя).
    ToolResult { id: String, ok: bool, output: String },
    /// Ход завершён — можно писать следующее сообщение.
    Done,
    Error(String),
}

pub enum AgentCmd {
    /// Сообщение пользователя (с контекстом IDE: открытый файл, выделение).
    User(String),
    /// Решение по вызову инструмента.
    /// `result` — для инструментов IDE ([`is_ide_tool`]): их выполняет интерфейс и присылает итог
    /// `(успех, текст)`; для остальных — `None`, агент выполняет инструмент сам.
    Decide { id: String, allow: bool, note: String, result: Option<(bool, String)> },
}

/// Запущенный агент: фоновый поток с историей диалога.
pub struct AgentSession {
    pub tx: Sender<AgentCmd>,
    pub rx: Receiver<AgentEvent>,
    cancel: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
}

impl AgentSession {
    pub fn start(cfg: AgentConfig, root: PathBuf, notify: Arc<dyn Fn() + Send + Sync>) -> AgentSession {
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<AgentCmd>();
        let (ev_tx, ev_rx) = std::sync::mpsc::channel::<AgentEvent>();
        let cancel = Arc::new(AtomicBool::new(false));
        let child: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));
        let (c2, ch2) = (cancel.clone(), child.clone());
        std::thread::spawn(move || {
            let mut agent = Agent { cfg, root, history: Vec::new(), cancel: c2, child: ch2, tx: ev_tx, notify };
            while let Ok(cmd) = cmd_rx.recv() {
                if let AgentCmd::User(text) = cmd {
                    agent.cancel.store(false, Ordering::Relaxed);
                    agent.turn(text, &cmd_rx);
                    agent.send(AgentEvent::Done);
                }
            }
        });
        AgentSession { tx: cmd_tx, rx: ev_rx, cancel, child }
    }

    /// Остановить текущий ход (запрос к API прерывается, ожидание подтверждения снимается).
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(c) = self.child.lock().unwrap().as_mut() {
            let _ = c.kill();
        }
        let _ = self.tx.send(AgentCmd::Decide { id: String::new(), allow: false, note: "остановлено пользователем".into(), result: None });
    }
}

struct Agent {
    cfg: AgentConfig,
    root: PathBuf,
    /// История в формате выбранного протокола.
    history: Vec<Value>,
    cancel: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
    tx: Sender<AgentEvent>,
    notify: Arc<dyn Fn() + Send + Sync>,
}

/// Вызов инструмента, разобранный из ответа модели.
struct Call {
    id: String,
    name: String,
    input: Value,
}

fn system_prompt(root: &Path) -> String {
    format!(
        "You are the coding agent built into Ferrite, a lightweight Java IDE. You help the user with the project at {root}.\n\
         OS: {os}. Tools work relative to the project root.\n\
         - Look before you change: read the relevant files first; do not guess file contents.\n\
         - Make focused, minimal edits with edit_file; use write_file only for new files or full rewrites.\n\
         - Every tool call is shown to the user, who may approve or deny it. If a call is denied, do not repeat it; ask or adapt.\n\
         - You can drive the IDE: ide_project_info (build system, Minecraft loader, tasks), ide_run_build_task (Gradle/Maven tasks such as build, runClient, test), ide_run_main (run like the ▶ button), ide_check_file (errors in a file), ide_get_run_output, ide_open_file, ide_stop. Prefer these over run_command for builds and runs.\n\
         - Reply in the user's language. Be concise; show code only when it helps.",
        root = root.display(),
        os = std::env::consts::OS
    )
}

impl Agent {
    fn send(&self, e: AgentEvent) {
        let _ = self.tx.send(e);
        (self.notify)();
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    fn turn(&mut self, text: String, cmd_rx: &Receiver<AgentCmd>) {
        self.history.push(json!({"role": "user", "content": text}));
        for _step in 0..40 {
            if self.cancelled() {
                return;
            }
            let calls = match self.cfg.provider {
                Provider::Anthropic => self.request_anthropic(),
                Provider::OpenAi => self.request_openai(),
            };
            let calls = match calls {
                Ok(c) => c,
                Err(e) => {
                    if !self.cancelled() {
                        self.send(AgentEvent::Error(e));
                    }
                    return;
                }
            };
            if calls.is_empty() {
                return;
            }
            // Каждый вызов — через IDE: подтверждение пользователя или авто-разрешение.
            let mut results: Vec<(String, bool, String)> = Vec::new();
            for call in calls {
                if self.cancelled() {
                    results.push((call.id, false, "остановлено пользователем".into()));
                    continue;
                }
                if call.name == "__invalid__" {
                    results.push((call.id, false, "INVALID_JSON: аргументы инструмента не являются корректным JSON-объектом — повторите вызов".into()));
                    continue;
                }
                self.send(AgentEvent::ToolCall { id: call.id.clone(), name: call.name.clone(), input: call.input.clone() });
                let decision = loop {
                    match cmd_rx.recv() {
                        Ok(AgentCmd::Decide { id, allow, note, result }) if id == call.id || id.is_empty() => break Some((allow, note, result)),
                        Ok(_) => continue,
                        Err(_) => break None,
                    }
                };
                let (ok, output) = match decision {
                    Some((true, _, Some((ok, out)))) => (ok, truncate(out)),
                    Some((true, _, None)) if is_ide_tool(&call.name) => (false, "инструмент IDE недоступен".into()),
                    Some((true, _, None)) => match run_tool(&self.root, &call.name, &call.input) {
                        Ok(o) => (true, o),
                        Err(e) => (false, e),
                    },
                    Some((false, note, _)) => (false, if note.is_empty() { "пользователь отклонил этот вызов".into() } else { format!("пользователь отклонил: {note}") }),
                    None => return,
                };
                self.send(AgentEvent::ToolResult { id: call.id.clone(), ok, output: output.clone() });
                results.push((call.id, ok, output));
            }
            self.push_tool_results(results);
        }
        self.send(AgentEvent::Error("слишком много шагов подряд — остановлено".into()));
    }

    fn push_tool_results(&mut self, results: Vec<(String, bool, String)>) {
        match self.cfg.provider {
            Provider::Anthropic => {
                // Все результаты — одним сообщением пользователя.
                let blocks: Vec<Value> = results
                    .into_iter()
                    .map(|(id, ok, out)| {
                        let mut b = json!({"type": "tool_result", "tool_use_id": id, "content": out});
                        if !ok {
                            b["is_error"] = json!(true);
                        }
                        b
                    })
                    .collect();
                self.history.push(json!({"role": "user", "content": blocks}));
            }
            Provider::OpenAi => {
                for (id, ok, out) in results {
                    let content = if ok { out } else { format!("ERROR: {out}") };
                    self.history.push(json!({"role": "tool", "tool_call_id": id, "content": content}));
                }
            }
        }
    }

    fn request_anthropic(&mut self) -> Result<Vec<Call>, String> {
        let key = self.cfg.key();
        if key.is_empty() {
            return Err("не задан ключ API (Settings → Tools → AI Agent или переменная ANTHROPIC_API_KEY)".into());
        }
        let tools: Vec<Value> = tool_specs().into_iter().map(|(n, d, s)| json!({"name": n, "description": d, "input_schema": s})).collect();
        let model = self.cfg.model.trim().to_string();
        let mut body = json!({
            "model": model,
            "max_tokens": 64000,
            "stream": true,
            "system": system_prompt(&self.root),
            "tools": tools,
            "messages": self.history,
        });
        let effort = self.cfg.effort.trim();
        if !effort.is_empty() && supports_effort(&model) {
            body["output_config"] = json!({"effort": effort});
        }
        let mut headers = vec![
            ("content-type".to_string(), "application/json".to_string()),
            ("x-api-key".to_string(), key),
            ("anthropic-version".to_string(), "2026-10-21".to_string()),
        ];
        // Запасная модель на стороне сервера при отказе по категории безопасности (только официальный API).
        if self.cfg.base_url.contains("api.anthropic.com") && supports_fallbacks(&model) {
            body["fallbacks"] = json!("default");
            headers.push(("anthropic-beta".to_string(), "server-side-fallback-2026-07-01".to_string()));
        }
        let mut blocks: Vec<Value> = Vec::new();
        let mut partial: Vec<String> = Vec::new();
        let mut stop_reason = String::new();
        let mut stream_err: Option<String> = None;
        let url = self.cfg.endpoint();
        let tx = self.tx.clone();
        let notify = self.notify.clone();
        post_stream(&url, &headers, &body, &self.child, &self.cancel, |line| {
            let Some(data) = line.strip_prefix("data:") else { return };
            let Ok(ev) = serde_json::from_str::<Value>(data.trim()) else { return };
            match ev["type"].as_str().unwrap_or("") {
                "content_block_start" => {
                    let i = ev["index"].as_u64().unwrap_or(0) as usize;
                    while blocks.len() <= i {
                        blocks.push(Value::Null);
                        partial.push(String::new());
                    }
                    blocks[i] = ev["content_block"].clone();
                }
                "content_block_delta" => {
                    let i = ev["index"].as_u64().unwrap_or(0) as usize;
                    let Some(b) = blocks.get_mut(i) else { return };
                    let d = &ev["delta"];
                    match d["type"].as_str().unwrap_or("") {
                        "text_delta" => {
                            let t = d["text"].as_str().unwrap_or("");
                            let cur = b["text"].as_str().unwrap_or("").to_string();
                            b["text"] = json!(cur + t);
                            let _ = tx.send(AgentEvent::Text(t.to_string()));
                            notify();
                        }
                        "thinking_delta" => {
                            let cur = b["thinking"].as_str().unwrap_or("").to_string();
                            b["thinking"] = json!(cur + d["thinking"].as_str().unwrap_or(""));
                        }
                        "signature_delta" => b["signature"] = d["signature"].clone(),
                        "input_json_delta" => partial[i].push_str(d["partial_json"].as_str().unwrap_or("")),
                        _ => {}
                    }
                }
                "content_block_stop" => {
                    let i = ev["index"].as_u64().unwrap_or(0) as usize;
                    if let Some(b) = blocks.get_mut(i) {
                        if b["type"] == "tool_use" {
                            let raw = partial[i].trim();
                            b["input"] = if raw.is_empty() { json!({}) } else { serde_json::from_str(raw).unwrap_or(Value::Null) };
                        }
                    }
                }
                "message_delta" => {
                    if let Some(s) = ev["delta"]["stop_reason"].as_str() {
                        stop_reason = s.to_string();
                    }
                }
                "error" => stream_err = Some(ev["error"]["message"].as_str().unwrap_or("ошибка потока").to_string()),
                _ => {}
            }
        })?;
        if let Some(e) = stream_err {
            return Err(e);
        }
        blocks.retain(|b| !b.is_null());
        // Блоки ответа (включая thinking с подписью) возвращаются в историю без изменений.
        self.history.push(json!({"role": "assistant", "content": blocks.clone()}));
        match stop_reason.as_str() {
            "refusal" => return Err("модель отказалась выполнять запрос (refusal)".into()),
            "max_tokens" => return Err("ответ обрезан по лимиту токенов — попросите продолжить".into()),
            _ => {}
        }
        let mut calls = Vec::new();
        for b in &blocks {
            if b["type"] == "tool_use" {
                if b["input"].is_null() || !b["input"].is_object() {
                    // Невалидный JSON аргументов — сообщим модели ошибкой, а не выполним.
                    calls.push(Call { id: b["id"].as_str().unwrap_or("").to_string(), name: "__invalid__".into(), input: json!({}) });
                    continue;
                }
                calls.push(Call { id: b["id"].as_str().unwrap_or("").to_string(), name: b["name"].as_str().unwrap_or("").to_string(), input: b["input"].clone() });
            }
        }
        Ok(calls)
    }

    fn request_openai(&mut self) -> Result<Vec<Call>, String> {
        let key = self.cfg.key();
        let tools: Vec<Value> = tool_specs()
            .into_iter()
            .map(|(n, d, s)| json!({"type": "function", "function": {"name": n, "description": d, "parameters": s}}))
            .collect();
        let mut messages = vec![json!({"role": "system", "content": system_prompt(&self.root)})];
        messages.extend(self.history.iter().cloned());
        let body = json!({"model": self.cfg.model.trim(), "stream": true, "tools": tools, "messages": messages});
        let mut headers = vec![("content-type".to_string(), "application/json".to_string())];
        if !key.is_empty() {
            headers.push(("authorization".to_string(), format!("Bearer {key}")));
        }
        let mut text = String::new();
        // index → (id, name, arguments)
        // index → (id, name, arguments, extra_content)
        let mut calls: Vec<(String, String, String, Value)> = Vec::new();
        let mut finish = String::new();
        let tx = self.tx.clone();
        let notify = self.notify.clone();
        let url = self.cfg.endpoint();
        post_stream(&url, &headers, &body, &self.child, &self.cancel, |line| {
            let Some(data) = line.strip_prefix("data:") else { return };
            let data = data.trim();
            if data == "[DONE]" {
                return;
            }
            let Ok(ev) = serde_json::from_str::<Value>(data) else { return };
            let Some(choice) = ev["choices"].get(0) else { return };
            let d = &choice["delta"];
            if let Some(t) = d["content"].as_str() {
                if !t.is_empty() {
                    text.push_str(t);
                    let _ = tx.send(AgentEvent::Text(t.to_string()));
                    notify();
                }
            }
            if let Some(tcs) = d["tool_calls"].as_array() {
                for tc in tcs {
                    let i = tc["index"].as_u64().unwrap_or(calls.len() as u64) as usize;
                    while calls.len() <= i {
                        calls.push(Default::default());
                    }
                    let c = &mut calls[i];
                    if let Some(id) = tc["id"].as_str() {
                        c.0 = id.to_string();
                    }
                    if let Some(n) = tc["function"]["name"].as_str() {
                        c.1.push_str(n);
                    }
                    if let Some(a) = tc["function"]["arguments"].as_str() {
                        c.2.push_str(a);
                    }
                    // Gemini (OpenAI-совместимый режим) присылает подпись рассуждения
                    // `extra_content.google.thought_signature` — её нужно вернуть в истории, иначе HTTP 400.
                    if let Some(extra) = tc.get("extra_content").filter(|v| !v.is_null()) {
                        merge_json(&mut c.3, extra);
                    }
                }
            }
            if let Some(f) = choice["finish_reason"].as_str() {
                finish = f.to_string();
            }
        })?;
        let mut msg = json!({"role": "assistant", "content": if text.is_empty() { Value::Null } else { json!(text) }});
        if !calls.is_empty() {
            for (i, c) in calls.iter_mut().enumerate() {
                if c.0.is_empty() {
                    c.0 = format!("call_{i}");
                }
            }
            msg["tool_calls"] = json!(calls
                .iter()
                .map(|(id, name, args, extra)| {
                    let mut tc = json!({"id": id, "type": "function", "function": {"name": name, "arguments": args}});
                    if !extra.is_null() {
                        tc["extra_content"] = extra.clone();
                    }
                    tc
                })
                .collect::<Vec<_>>());
        }
        self.history.push(msg);
        if finish == "length" {
            return Err("ответ обрезан по лимиту токенов — попросите продолжить".into());
        }
        Ok(calls
            .into_iter()
            .map(|(id, name, args, _)| {
                let input: Value = serde_json::from_str(if args.trim().is_empty() { "{}" } else { &args }).unwrap_or(Value::Null);
                if input.is_object() {
                    Call { id, name, input }
                } else {
                    Call { id, name: "__invalid__".into(), input: json!({}) }
                }
            })
            .collect())
    }
}

/// Слить JSON-объекты (кусками приходящие в потоке поля дописываются, а не теряются).
fn merge_json(dst: &mut Value, src: &Value) {
    match (dst, src) {
        (Value::Object(d), Value::Object(s)) => {
            for (k, v) in s {
                merge_json(d.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (d, s) => *d = s.clone(),
    }
}

/// Модели Claude, принимающие `output_config.effort`.
fn supports_effort(model: &str) -> bool {
    let m = model.to_ascii_lowercase();
    m.starts_with("claude-") && ["opus-4-6", "opus-4-7", "opus-4-8", "opus-5", "sonnet-4-6", "sonnet-5", "haiku-5", "fable", "mythos"].iter().any(|p| m.contains(p))
}

/// Модели, для которых включается серверный `fallbacks: "default"`.
fn supports_fallbacks(model: &str) -> bool {
    matches!(model, "claude-opus-5-5" | "claude-opus-5" | "claude-sonnet-5-5" | "claude-fable-5-1" | "claude-fable-5-2")
}

// ---------------------------------------------------------------- тесты

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    #[test]
    fn resolve_stays_in_project() {
        let root = std::env::temp_dir().join("ferrite-agent-root");
        assert_eq!(resolve(&root, "src/Main.java").unwrap(), root.join("src").join("Main.java"));
        assert!(resolve(&root, "../secret.txt").is_err());
        assert!(resolve(&root, "src/../../x").is_err());
        assert_eq!(resolve(&root, "./a/../b").unwrap(), root.join("b"));
    }

    #[test]
    fn tools_read_edit_write() {
        let root = std::env::temp_dir().join(format!("ferrite-agent-tools-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/A.java"), "class A {\n  int x = 1;\n}\n").unwrap();
        let out = run_tool(&root, "read_file", &json!({"path": "src/A.java"})).unwrap();
        assert!(out.contains("    2\t  int x = 1;"));
        assert!(run_tool(&root, "list_files", &json!({"path": "."})).unwrap().contains("src/A.java"));
        assert!(run_tool(&root, "search", &json!({"query": "INT X"})).unwrap().contains("src/A.java:2"));
        assert!(run_tool(&root, "edit_file", &json!({"path": "src/A.java", "old_string": "nope", "new_string": "y"})).is_err());
        run_tool(&root, "edit_file", &json!({"path": "src/A.java", "old_string": "int x = 1;", "new_string": "int x = 2;"})).unwrap();
        assert!(std::fs::read_to_string(root.join("src/A.java")).unwrap().contains("int x = 2;"));
        run_tool(&root, "write_file", &json!({"path": "src/b/B.java", "content": "class B {}"})).unwrap();
        assert_eq!(std::fs::read_to_string(root.join("src/b/B.java")).unwrap(), "class B {}");
        assert!(run_tool(&root, "write_file", &json!({"path": "../evil.txt", "content": "x"})).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Мини-сервер: на каждый запрос отдаёт следующий SSE-ответ из списка и запоминает тела запросов.
    fn mock_server(responses: Vec<String>) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen2 = seen.clone();
        std::thread::spawn(move || {
            for (resp, stream) in responses.into_iter().zip(listener.incoming()) {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut len = 0usize;
                loop {
                    let mut l = String::new();
                    reader.read_line(&mut l).unwrap();
                    if l == "\r\n" || l.is_empty() {
                        break;
                    }
                    if let Some(v) = l.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0u8; len];
                reader.read_exact(&mut body).unwrap();
                seen2.lock().unwrap().push(String::from_utf8_lossy(&body).into_owned());
                let http = format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", resp.len(), resp);
                stream.write_all(http.as_bytes()).unwrap();
            }
        });
        (addr, seen)
    }

    fn sse(events: &[Value]) -> String {
        events.iter().map(|e| format!("event: {}\ndata: {}\n\n", e["type"].as_str().unwrap_or("x"), e)).collect()
    }

    fn run_session(cfg: AgentConfig, root: &Path, approve: bool) -> Vec<AgentEvent> {
        let s = AgentSession::start(cfg, root.to_path_buf(), Arc::new(|| {}));
        s.tx.send(AgentCmd::User("прочитай файл".into())).unwrap();
        let mut events = Vec::new();
        loop {
            let e = s.rx.recv_timeout(Duration::from_secs(20)).expect("агент не ответил");
            if let AgentEvent::ToolCall { id, .. } = &e {
                s.tx.send(AgentCmd::Decide { id: id.clone(), allow: approve, note: String::new(), result: None }).unwrap();
            }
            let done = matches!(e, AgentEvent::Done);
            events.push(e);
            if done {
                break;
            }
        }
        events
    }

    fn test_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("ferrite-agent-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("Main.java"), "class Main {}\n").unwrap();
        root
    }

    #[test]
    fn anthropic_tool_loop() {
        let first = sse(&[
            json!({"type": "message_start", "message": {"id": "m1"}}),
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": "", "signature": ""}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "signature_delta", "signature": "sig1"}}),
            json!({"type": "content_block_stop", "index": 0}),
            json!({"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": ""}}),
            json!({"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": "Смотрю файл."}}),
            json!({"type": "content_block_stop", "index": 1}),
            json!({"type": "content_block_start", "index": 2, "content_block": {"type": "tool_use", "id": "toolu_1", "name": "read_file", "input": {}}}),
            json!({"type": "content_block_delta", "index": 2, "delta": {"type": "input_json_delta", "partial_json": "{\"path\": \"Ma"}}),
            json!({"type": "content_block_delta", "index": 2, "delta": {"type": "input_json_delta", "partial_json": "in.java\"}"}}),
            json!({"type": "content_block_stop", "index": 2}),
            json!({"type": "message_delta", "delta": {"stop_reason": "tool_use"}}),
            json!({"type": "message_stop"}),
        ]);
        let second = sse(&[
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Готово"}}),
            json!({"type": "content_block_stop", "index": 0}),
            json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}}),
        ]);
        let (url, seen) = mock_server(vec![first, second]);
        let root = test_root("anthropic");
        let cfg = AgentConfig { provider: Provider::Anthropic, base_url: url, api_key: "test-key".into(), model: "claude-opus-5-5".into(), effort: "high".into() };
        let events = run_session(cfg, &root, true);
        let text: String = events.iter().filter_map(|e| if let AgentEvent::Text(t) = e { Some(t.as_str()) } else { None }).collect();
        assert_eq!(text, "Смотрю файл.Готово");
        assert!(events.iter().any(|e| matches!(e, AgentEvent::ToolResult { ok: true, output, .. } if output.contains("class Main"))));
        let bodies = seen.lock().unwrap();
        assert_eq!(bodies.len(), 2);
        let b2: Value = serde_json::from_str(&bodies[1]).unwrap();
        // Блок thinking с подписью возвращается без изменений; результат — tool_result.
        assert_eq!(b2["messages"][1]["content"][0]["signature"], "sig1");
        assert_eq!(b2["messages"][2]["content"][0]["type"], "tool_result");
        assert_eq!(b2["messages"][2]["content"][0]["tool_use_id"], "toolu_1");
        assert_eq!(b2["output_config"]["effort"], "high");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ide_tool_result_comes_from_ui() {
        let chunk = |delta: Value, finish: Value| format!("data: {}\n\n", json!({"choices": [{"index": 0, "delta": delta, "finish_reason": finish}]}));
        let first = [
            chunk(json!({"tool_calls": [{"index": 0, "id": "call_g", "type": "function", "function": {"name": "ide_run_build_task", "arguments": "{\"task\":\"build\"}"}}]}), Value::Null),
            chunk(json!({}), json!("tool_calls")),
            "data: [DONE]\n\n".to_string(),
        ]
        .concat();
        let second = [chunk(json!({"content": "Сборка прошла."}), json!("stop")), "data: [DONE]\n\n".to_string()].concat();
        let (url, seen) = mock_server(vec![first, second]);
        let root = test_root("ide");
        let cfg = AgentConfig { provider: Provider::OpenAi, base_url: format!("{url}/v1"), api_key: String::new(), model: "local".into(), effort: String::new() };
        let s = AgentSession::start(cfg, root.clone(), Arc::new(|| {}));
        s.tx.send(AgentCmd::User("собери".into())).unwrap();
        loop {
            match s.rx.recv_timeout(Duration::from_secs(20)).expect("агент не ответил") {
                AgentEvent::ToolCall { id, name, .. } => {
                    assert!(is_ide_tool(&name) && tool_kind(&name) == ToolKind::Run);
                    // Интерфейс выполнил задачу сам и прислал результат.
                    s.tx.send(AgentCmd::Decide { id, allow: true, note: String::new(), result: Some((true, "BUILD SUCCESSFUL in 3s".into())) }).unwrap();
                }
                AgentEvent::Done => break,
                _ => {}
            }
        }
        let b2: Value = serde_json::from_str(&seen.lock().unwrap()[1]).unwrap();
        assert_eq!(b2["messages"][3]["role"], "tool");
        assert_eq!(b2["messages"][3]["content"], "BUILD SUCCESSFUL in 3s");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn openai_tool_loop_with_denial() {
        let chunk = |delta: Value, finish: Value| format!("data: {}\n\n", json!({"choices": [{"index": 0, "delta": delta, "finish_reason": finish}]}));
        let first = [
            chunk(json!({"role": "assistant", "content": "Правлю."}), Value::Null),
            chunk(json!({"tool_calls": [{"index": 0, "id": "call_a", "type": "function", "function": {"name": "write_file", "arguments": "{\"path\":\"X.java\","}, "extra_content": {"google": {"thought_signature": "sig-gemini"}}}]}), Value::Null),
            chunk(json!({"tool_calls": [{"index": 0, "function": {"arguments": "\"content\":\"class X {}\"}"}}]}), Value::Null),
            chunk(json!({}), json!("tool_calls")),
            "data: [DONE]\n\n".to_string(),
        ]
        .concat();
        let second = [chunk(json!({"content": "Понял, не буду."}), json!("stop")), "data: [DONE]\n\n".to_string()].concat();
        let (url, seen) = mock_server(vec![first, second]);
        let root = test_root("openai");
        let cfg = AgentConfig { provider: Provider::OpenAi, base_url: format!("{url}/v1"), api_key: String::new(), model: "local".into(), effort: String::new() };
        let events = run_session(cfg, &root, false);
        assert!(events.iter().any(|e| matches!(e, AgentEvent::ToolCall { name, .. } if name == "write_file")));
        assert!(events.iter().any(|e| matches!(e, AgentEvent::ToolResult { ok: false, .. })));
        // Отклонённая запись не выполнена.
        assert!(!root.join("X.java").exists());
        let b2: Value = serde_json::from_str(&seen.lock().unwrap()[1]).unwrap();
        assert_eq!(b2["messages"][2]["tool_calls"][0]["id"], "call_a");
        // Подпись рассуждения Gemini возвращается без изменений.
        assert_eq!(b2["messages"][2]["tool_calls"][0]["extra_content"]["google"]["thought_signature"], "sig-gemini");
        assert_eq!(b2["messages"][3]["role"], "tool");
        let _ = std::fs::remove_dir_all(&root);
    }
}
