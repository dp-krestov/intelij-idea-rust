//! Интеграционный тест: компиляция и запуск простого Java-проекта через runner.
//! Пропускается, если в системе нет JDK.

use std::sync::mpsc::channel;
use std::sync::Arc;
use std::time::Duration;

use ferrite_core::runner::{run_steps, spawn, RunEvent};

#[test]
fn javac_finds_errors_before_run() {
    if std::process::Command::new(ferrite_core::runner::jdk_tool("javac")).arg("-version").output().is_err() {
        return;
    }
    let root = std::env::temp_dir().join(format!("ferrite check {}", std::process::id()));
    let pkg = root.join("src").join("app");
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(pkg.join("Helper.java"), "package app;\npublic class Helper { public static int twice(int x) { return 2 * x; } }\n").unwrap();
    let file = pkg.join("Main.java");
    // На диске — корректная версия, в редакторе — несохранённая с ошибками.
    std::fs::write(&file, "package app;\npublic class Main {}\n").unwrap();
    // Пропущенная `;` не должна скрывать остальные (семантические) ошибки.
    let unsaved = "package app;\npublic class Main {\n    public static void main(String[] args) {\n        int y = Helper.twice(2);\n        Strin s = \"x\";\n        System.out.println(y + undefinedVar);\n        int z = 1\n        int w = Helper.thrice(3);\n    }\n}\n";
    let d = ferrite_core::check::check_with_javac(&root, &file, unsaved).unwrap();
    // Проект открыт "не с того уровня" (папка пакета) — Helper всё равно должен находиться.
    let d2 = ferrite_core::check::check_with_javac(&pkg, &file, unsaved).unwrap();
    assert_eq!(ferrite_core::project::find_project_root(&file).as_deref(), Some(root.as_path()));
    let _ = std::fs::remove_dir_all(&root);
    assert!(!d2.iter().any(|d| &unsaved[d.start..d.end] == "Helper"), "{d2:?}");
    let words: Vec<&str> = d.iter().map(|d| &unsaved[d.start..d.end]).collect();
    assert!(words.contains(&"Strin"), "{d:?}");
    assert!(words.contains(&"undefinedVar"), "{d:?}");
    assert!(words.contains(&"thrice"), "{d:?}");
    // Helper берётся из -sourcepath — ложной ошибки быть не должно.
    assert!(!words.contains(&"Helper"), "{d:?}");
}

#[test]
fn compile_and_run_plain_project() {
    if std::process::Command::new(ferrite_core::runner::jdk_tool("javac")).arg("-version").output().is_err() {
        eprintln!("JDK не найден — тест пропущен");
        return;
    }
    let root = std::env::temp_dir().join(format!("ferrite it {}", std::process::id()));
    let pkg = root.join("src").join("com").join("demo");
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(
        pkg.join("App.java"),
        "package com.demo;\npublic class App {\n  public static void main(String[] a) {\n    System.out.println(\"Привет, \" + Util.name());\n  }\n}\n",
    )
    .unwrap();
    std::fs::write(pkg.join("Util.java"), "package com.demo;\nclass Util { static String name() { return \"Ferrite\"; } }\n").unwrap();

    let steps = run_steps(&root, "com.demo.App").unwrap();
    let (tx, rx) = channel();
    let _h = spawn(steps, tx, Arc::new(|| {}));
    let mut out = String::new();
    let ok = loop {
        match rx.recv_timeout(Duration::from_secs(120)).expect("timeout") {
            RunEvent::Stdout(s) | RunEvent::Stderr(s) => out.push_str(&s),
            RunEvent::Finished(ok) => break ok,
            _ => {}
        }
    };
    let _ = std::fs::remove_dir_all(&root);
    assert!(ok, "run failed: {out}");
    assert!(out.lines().any(|l| l == "Привет, Ferrite"), "output: {out}");
}
