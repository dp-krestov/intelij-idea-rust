//! Поиск по файлам проекта: построчно, в фоновом потоке, с отменой и лимитом результатов.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

use crate::project::{is_text_file, walk_files};

#[derive(Debug, Clone)]
pub struct Hit {
    pub path: PathBuf,
    /// 0-based.
    pub line: usize,
    pub text: String,
}

pub enum SearchMsg {
    Hit(Hit),
    Done { files: usize, truncated: bool },
}

pub const MAX_HITS: usize = 2000;
const MAX_FILE: u64 = 4 * 1024 * 1024;

/// Синхронный поиск; результаты отправляются в канал по мере нахождения.
pub fn search(root: &Path, query: &str, case_sensitive: bool, cancel: Arc<AtomicBool>, tx: Sender<SearchMsg>) {
    let q = if case_sensitive { query.to_string() } else { query.to_lowercase() };
    let mut hits = 0usize;
    let mut files = 0usize;
    let mut truncated = false;
    walk_files(root, &[], &mut |p| {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        if !is_text_file(p) || std::fs::metadata(p).map(|m| m.len() > MAX_FILE).unwrap_or(true) {
            return true;
        }
        let Ok(f) = std::fs::File::open(p) else { return true };
        files += 1;
        for (i, line) in BufReader::new(f).lines().enumerate() {
            let Ok(line) = line else { break }; // бинарный/не-UTF8 файл — пропускаем
            let found = if case_sensitive { line.contains(&q) } else { line.to_lowercase().contains(&q) };
            if found {
                let text: String = line.trim().chars().take(200).collect();
                if tx.send(SearchMsg::Hit(Hit { path: p.to_path_buf(), line: i, text })).is_err() {
                    return false;
                }
                hits += 1;
                if hits >= MAX_HITS {
                    truncated = true;
                    return false;
                }
            }
        }
        true
    });
    let _ = tx.send(SearchMsg::Done { files, truncated });
}
