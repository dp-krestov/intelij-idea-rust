//! Сборка и запуск во внешних процессах. Компилятор не живёт в памяти IDE:
//! процессы стартуют по требованию, их вывод построчно стримится в канал.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;

use crate::project::{source_root, walk_files, BuildSystem};

#[derive(Debug, Clone)]
pub enum RunEvent {
    /// Служебная строка IDE (команда, статус).
    Info(String),
    /// Кусок вывода (может содержать несколько строк или неполную строку).
    Stdout(String),
    Stderr(String),
    /// Шаг завершён с кодом.
    StepDone(Option<i32>),
    /// Весь конвейер завершён; `true` — успешно.
    Finished(bool),
}

pub struct Step {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
}

impl Step {
    fn display(&self) -> String {
        let mut s = self.program.clone();
        for a in &self.args {
            s.push(' ');
            if a.contains(' ') {
                s.push('"');
                s.push_str(a);
                s.push('"');
            } else {
                s.push_str(a);
            }
        }
        s
    }
}

/// Хэндл запущенного конвейера: остановка и ввод в stdin.
#[derive(Clone)]
pub struct JobHandle {
    child: Arc<Mutex<Option<Child>>>,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    cancel: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
}

impl JobHandle {
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        if let Some(c) = self.child.lock().unwrap().as_mut() {
            let _ = c.kill();
        }
    }
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }
    pub fn send_input(&self, line: &str) -> bool {
        if let Some(s) = self.stdin.lock().unwrap().as_mut() {
            return writeln!(s, "{line}").and_then(|_| s.flush()).is_ok();
        }
        false
    }
}

type Notify = Arc<dyn Fn() + Send + Sync>;

pub fn spawn(steps: Vec<Step>, tx: Sender<RunEvent>, notify: Notify) -> JobHandle {
    let h = JobHandle {
        child: Arc::new(Mutex::new(None)),
        stdin: Arc::new(Mutex::new(None)),
        cancel: Arc::new(AtomicBool::new(false)),
        running: Arc::new(AtomicBool::new(true)),
    };
    let hh = h.clone();
    thread::spawn(move || {
        let send = |e: RunEvent| {
            let _ = tx.send(e);
            notify();
        };
        let mut ok = true;
        for step in steps {
            if hh.cancel.load(Ordering::SeqCst) {
                ok = false;
                break;
            }
            send(RunEvent::Info(format!("> {}", step.display())));
            let mut cmd = Command::new(&step.program);
            // JDK проекта (Project Structure → SDK) — для Gradle/Maven/команд: JAVA_HOME и первым в PATH.
            if let Some(home) = options().jdk_home {
                let mut path = std::ffi::OsString::from(home.join("bin"));
                if let Some(old) = std::env::var_os("PATH") {
                    path.push(if cfg!(windows) { ";" } else { ":" });
                    path.push(old);
                }
                cmd.env("JAVA_HOME", &home).env("PATH", path);
            }
            cmd.args(&step.args)
                .current_dir(&step.cwd)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                cmd.creation_flags(CREATE_NO_WINDOW);
            }
            let mut child = match cmd.spawn() {
                Ok(c) => c,
                Err(e) => {
                    send(RunEvent::Stderr(format!("Не удалось запустить `{}`: {e}", step.program)));
                    ok = false;
                    break;
                }
            };
            let out = child.stdout.take().map(|o| pump(o, tx.clone(), notify.clone(), false));
            let err = child.stderr.take().map(|o| pump(o, tx.clone(), notify.clone(), true));
            *hh.stdin.lock().unwrap() = child.stdin.take();
            *hh.child.lock().unwrap() = Some(child);

            // Ждём завершения, не удерживая мьютекс (чтобы stop() мог убить процесс).
            let code = loop {
                let st = hh.child.lock().unwrap().as_mut().map(|c| c.try_wait());
                match st {
                    Some(Ok(Some(s))) => break s.code(),
                    Some(Ok(None)) => thread::sleep(std::time::Duration::from_millis(30)),
                    _ => break None,
                }
            };
            for t in [out, err].into_iter().flatten() {
                let _ = t.join();
            }
            *hh.stdin.lock().unwrap() = None;
            *hh.child.lock().unwrap() = None;
            send(RunEvent::StepDone(code));
            if code != Some(0) {
                ok = false;
                break;
            }
        }
        hh.running.store(false, Ordering::SeqCst);
        send(RunEvent::Finished(ok && !hh.cancel.load(Ordering::SeqCst)));
    });
    h
}

fn pump<R: Read + Send + 'static>(r: R, tx: Sender<RunEvent>, notify: Notify, is_err: bool) -> thread::JoinHandle<()> {
    // Читаем кусками, а не строками: `System.out.print("Введите: ")` без перевода строки
    // должен появиться в консоли сразу. Неполные UTF-8 последовательности переносим в следующий кусок.
    thread::spawn(move || {
        let mut r = r;
        let mut buf = [0u8; 8192];
        let mut pending: Vec<u8> = Vec::new();
        loop {
            match r.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    pending.extend_from_slice(&buf[..n]);
                    let valid = match std::str::from_utf8(&pending) {
                        Ok(_) => pending.len(),
                        Err(e) if e.error_len().is_none() => e.valid_up_to(), // обрезанный хвост
                        Err(_) => pending.len(),                              // мусор — заменим lossy
                    };
                    let s = String::from_utf8_lossy(&pending[..valid]).replace('\r', "");
                    pending.drain(..valid);
                    if !s.is_empty() {
                        let _ = tx.send(if is_err { RunEvent::Stderr(s) } else { RunEvent::Stdout(s) });
                        notify();
                    }
                }
            }
        }
        if !pending.is_empty() {
            let s = String::from_utf8_lossy(&pending).into_owned();
            let _ = tx.send(if is_err { RunEvent::Stderr(s) } else { RunEvent::Stdout(s) });
            notify();
        }
    })
}

/// Параметры сборки из настроек проекта (Project Structure).
#[derive(Clone, Debug, Default)]
pub struct BuildOptions {
    /// JDK проекта; `None` — JAVA_HOME / PATH.
    pub jdk_home: Option<PathBuf>,
    /// Версия этого JDK (для выбора `--release` или `-source/-target`).
    pub jdk_major: Option<u32>,
    /// Уровень языка; `None` — по умолчанию JDK.
    pub release: Option<u32>,
    /// Папка для .class; `None` — `.ferrite/out`.
    pub out_dir: Option<PathBuf>,
    /// Отмеченные папки исходников; пусто — определить автоматически.
    pub sources: Vec<PathBuf>,
    /// Исключённые папки.
    pub excluded: Vec<PathBuf>,
    /// JAR-библиотеки проекта вне папки lib/ (например, перенесённые из IntelliJ IDEA).
    pub classpath: Vec<PathBuf>,
}

/// Classpath библиотек: `lib/*` и библиотеки из настроек проекта.
pub fn library_classpath(root: &Path) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if root.join("lib").is_dir() {
        v.push(root.join("lib").join("*"));
    }
    v.extend(options().classpath);
    v
}

fn join_cp(parts: &[PathBuf]) -> String {
    let sep = if cfg!(windows) { ";" } else { ":" };
    parts.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>().join(sep)
}

fn opts() -> &'static std::sync::RwLock<BuildOptions> {
    static O: std::sync::OnceLock<std::sync::RwLock<BuildOptions>> = std::sync::OnceLock::new();
    O.get_or_init(Default::default)
}

pub fn set_options(o: BuildOptions) {
    *opts().write().unwrap() = o;
}

pub fn options() -> BuildOptions {
    opts().read().unwrap().clone()
}

/// Флаги уровня языка для javac (`--release N`, у JDK 8 — `-source/-target`).
pub fn release_args() -> Vec<String> {
    let o = opts().read().unwrap();
    let Some(level) = o.release else { return Vec::new() };
    if o.jdk_major.unwrap_or(9) >= 9 {
        vec!["--release".into(), level.to_string()]
    } else {
        let v = if level <= 8 { format!("1.{level}") } else { level.to_string() };
        vec!["-source".into(), v.clone(), "-target".into(), v]
    }
}

/// JDK по умолчанию (без настроек проекта): JAVA_HOME или javac из PATH.
pub fn default_jdk() -> Option<crate::jdk::Jdk> {
    if let Some(h) = std::env::var_os("JAVA_HOME") {
        if let Some(j) = crate::jdk::read_jdk(Path::new(&h)) {
            return Some(j);
        }
    }
    let exe = if cfg!(windows) { "javac.exe" } else { "javac" };
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).find_map(|dir| {
        let p = dir.join(exe);
        if !p.is_file() {
            return None;
        }
        let real = p.canonicalize().unwrap_or(p);
        crate::jdk::read_jdk(real.parent()?.parent()?)
    })
}

/// Путь к инструменту JDK: JDK проекта, `$JAVA_HOME/bin/<tool>` или просто `<tool>` из PATH.
pub fn jdk_tool(tool: &str) -> String {
    if let Some(home) = opts().read().unwrap().jdk_home.clone() {
        let exe = if cfg!(windows) { format!("{tool}.exe") } else { tool.to_string() };
        let p = home.join("bin").join(exe);
        if p.is_file() {
            return p.to_string_lossy().into_owned();
        }
    }
    if let Ok(home) = std::env::var("JAVA_HOME") {
        let exe = if cfg!(windows) { format!("{tool}.exe") } else { tool.to_string() };
        let p = Path::new(&home).join("bin").join(exe);
        if p.is_file() {
            return p.to_string_lossy().into_owned();
        }
    }
    tool.to_string()
}

fn wrapper(root: &Path, unix: &str, win: &str, global: &str) -> String {
    let local = root.join(if cfg!(windows) { win } else { unix });
    if local.is_file() {
        return local.to_string_lossy().into_owned();
    }
    if cfg!(windows) { format!("{global}.cmd") } else { global.to_string() }
}

/// Шаги сборки проекта.
pub fn build_steps(root: &Path) -> std::io::Result<Vec<Step>> {
    let cwd = root.to_path_buf();
    Ok(match BuildSystem::detect(root) {
        BuildSystem::Maven => vec![Step {
            program: wrapper(root, "mvnw", "mvnw.cmd", "mvn"),
            args: vec!["-q".into(), "-B".into(), "compile".into()],
            cwd,
        }],
        BuildSystem::Gradle => vec![Step {
            program: wrapper(root, "gradlew", "gradlew.bat", "gradle"),
            args: vec!["build".into(), "-x".into(), "test".into(), "--console=plain".into()],
            cwd,
        }],
        BuildSystem::Plain => vec![plain_javac(root)?],
    })
}

/// Шаги "собрать и запустить" для главного класса `main_class` (FQN).
pub fn run_steps(root: &Path, main_class: &str) -> std::io::Result<Vec<Step>> {
    let cwd = root.to_path_buf();
    Ok(match BuildSystem::detect(root) {
        BuildSystem::Maven => vec![Step {
            program: wrapper(root, "mvnw", "mvnw.cmd", "mvn"),
            args: vec!["-q".into(), "-B".into(), "compile".into(), "exec:java".into(), format!("-Dexec.mainClass={main_class}")],
            cwd,
        }],
        BuildSystem::Gradle => vec![Step {
            program: wrapper(root, "gradlew", "gradlew.bat", "gradle"),
            args: vec!["run".into(), "--console=plain".into()],
            cwd,
        }],
        BuildSystem::Plain => {
            let javac = plain_javac(root)?;
            let mut parts = vec![out_dir(root)];
            parts.extend(library_classpath(root));
            let cp = join_cp(&parts);
            vec![
                javac,
                Step {
                    program: jdk_tool("java"),
                    args: vec![
                        "-Dstdout.encoding=UTF-8".into(),
                        "-Dstderr.encoding=UTF-8".into(),
                        "-XX:+UseSerialGC".into(),
                        "-cp".into(),
                        cp,
                        main_class.into(),
                    ],
                    cwd,
                },
            ]
        }
    })
}

fn out_dir(root: &Path) -> PathBuf {
    opts().read().unwrap().out_dir.clone().unwrap_or_else(|| root.join(".ferrite").join("out"))
}

fn plain_javac(root: &Path) -> std::io::Result<Step> {
    let o = options();
    let src_dirs = if o.sources.is_empty() { vec![source_root(root)] } else { o.sources.clone() };
    let meta = root.join(".ferrite");
    let out = out_dir(root);
    std::fs::create_dir_all(&meta)?;
    std::fs::create_dir_all(&out)?;
    let mut list = String::new();
    let mut count = 0;
    for src in &src_dirs {
        walk_files(src, &["java"], &mut |p| {
            if o.excluded.iter().any(|e| p.starts_with(e)) || p.starts_with(&out) {
                return true;
            }
            // В @argfile пути с пробелами нужно брать в кавычки, обратные слэши — экранировать.
            list.push('"');
            list.push_str(&p.to_string_lossy().replace('\\', "\\\\"));
            list.push_str("\"\n");
            count += 1;
            true
        });
    }
    if count == 0 {
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "в проекте нет .java файлов"));
    }
    let argfile = meta.join("sources.txt");
    std::fs::write(&argfile, list)?;
    let mut args = vec![
        "-J-Duser.language=en".into(),
        "-J-Dstdout.encoding=UTF-8".into(),
        "-J-Dstderr.encoding=UTF-8".into(),
        "-encoding".into(),
        "UTF-8".into(),
        "-g".into(),
        "-d".into(),
        out.to_string_lossy().into_owned(),
    ];
    args.extend(release_args());
    let libs = library_classpath(root);
    if !libs.is_empty() {
        args.push("-cp".into());
        args.push(join_cp(&libs));
    }
    args.push(format!("@{}", argfile.to_string_lossy()));
    Ok(Step { program: jdk_tool("javac"), args, cwd: root.to_path_buf() })
}
