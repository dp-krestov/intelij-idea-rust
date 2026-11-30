//! Ferrite IDE core — всё, что не зависит от GUI.
//!
//! Модули спроектированы так, чтобы не держать в памяти копии исходников:
//! лексер возвращает диапазоны байт, поиск идёт потоково, дерево проекта ленивое.

pub mod agent;
pub mod buffer;
pub mod buildtool;
pub mod check;
pub mod completion;
pub mod diagnostics;
pub mod find;
pub mod idea;
pub mod jdk;
pub mod lexer;
pub mod newproject;
pub mod outline;
pub mod project;
pub mod runner;
pub mod search;
pub mod settings;

/// Перевод байтового смещения в индекс символа (egui работает с char-индексами).
pub fn byte_to_char(text: &str, byte: usize) -> usize {
    let byte = byte.min(text.len());
    text[..floor_char_boundary(text, byte)].chars().count()
}

/// Перевод индекса символа в байтовое смещение.
pub fn char_to_byte(text: &str, ch: usize) -> usize {
    text.char_indices().nth(ch).map(|(b, _)| b).unwrap_or(text.len())
}

/// Байтовое смещение начала строки `line` (0-based).
pub fn line_start_byte(text: &str, line: usize) -> usize {
    if line == 0 {
        return 0;
    }
    let mut seen = 0;
    for (i, b) in text.bytes().enumerate() {
        if b == b'\n' {
            seen += 1;
            if seen == line {
                return i + 1;
            }
        }
    }
    text.len()
}

/// Номер строки (0-based) для байтового смещения.
pub fn line_of_byte(text: &str, byte: usize) -> usize {
    text.as_bytes()[..byte.min(text.len())]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
}

pub fn floor_char_boundary(text: &str, mut i: usize) -> usize {
    while i > 0 && !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions() {
        let s = "аб\ncd";
        assert_eq!(char_to_byte(s, 2), 4);
        assert_eq!(byte_to_char(s, 4), 2);
        assert_eq!(line_start_byte(s, 1), 5);
        assert_eq!(line_of_byte(s, 6), 1);
    }
}
