//! Поиск и замена в файле (Ctrl+F / Ctrl+R): учёт регистра, слово целиком, регулярные выражения.

use std::ops::Range;

use regex::{Regex, RegexBuilder};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FindOpts {
    pub case: bool,
    pub whole_word: bool,
    pub regex: bool,
}

pub const MAX_MATCHES: usize = 10_000;

fn build(query: &str, o: FindOpts) -> Result<Regex, String> {
    let mut pat = if o.regex { query.to_string() } else { regex::escape(query) };
    if o.whole_word {
        pat = format!(r"\b(?:{pat})\b");
    }
    RegexBuilder::new(&pat)
        .case_insensitive(!o.case)
        .multi_line(true)
        .size_limit(1 << 22)
        .build()
        .map_err(|e| e.to_string().lines().last().unwrap_or("неверное выражение").trim().to_string())
}

/// Все совпадения (не больше `MAX_MATCHES`). Пустой запрос — пусто; ошибка regex — текст ошибки.
pub fn find_all(text: &str, query: &str, o: FindOpts) -> Result<Vec<Range<usize>>, String> {
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let re = build(query, o)?;
    Ok(re.find_iter(text).filter(|m| !m.range().is_empty()).map(|m| m.range()).take(MAX_MATCHES).collect())
}

/// Текст замены для совпадения: в режиме regex поддерживаются группы `$1`, `${name}`.
pub fn replacement_for(text: &str, m: Range<usize>, query: &str, replacement: &str, o: FindOpts) -> String {
    if !o.regex {
        return replacement.to_string();
    }
    match build(query, o) {
        Ok(re) => re.replace(&text[m], java_style_groups(replacement).as_str()).into_owned(),
        Err(_) => replacement.to_string(),
    }
}

/// `$2L` в Java (и IntelliJ) — группа 2 и буква L; в крейте regex это имя `2L`. Приводим к `${2}L`.
fn java_style_groups(r: &str) -> String {
    let mut out = String::with_capacity(r.len() + 4);
    let mut it = r.chars().peekable();
    while let Some(c) = it.next() {
        if c == '$' && it.peek().is_some_and(|d| d.is_ascii_digit()) {
            out.push_str("${");
            while let Some(d) = it.peek().copied().filter(|d| d.is_ascii_digit()) {
                out.push(d);
                it.next();
            }
            out.push('}');
        } else {
            out.push(c);
        }
    }
    out
}

/// Индекс совпадения, ближайшего к позиции (первое, начинающееся не раньше `pos`).
pub fn nearest(matches: &[Range<usize>], pos: usize) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    Some(matches.iter().position(|m| m.start >= pos).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_case_word() {
        let t = "Foo foo food FOO";
        assert_eq!(find_all(t, "foo", FindOpts::default()).unwrap().len(), 4);
        assert_eq!(find_all(t, "foo", FindOpts { case: true, ..Default::default() }).unwrap().len(), 2);
        assert_eq!(find_all(t, "foo", FindOpts { whole_word: true, ..Default::default() }).unwrap().len(), 3);
        assert_eq!(find_all(t, "a.b", FindOpts::default()).unwrap().len(), 0, "без regex точка — просто точка");
    }

    #[test]
    fn regex_and_groups() {
        let t = "int a = 1; int bb = 22;";
        let o = FindOpts { regex: true, ..Default::default() };
        let m = find_all(t, r"int (\w+) = (\d+)", o).unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!(replacement_for(t, m[1].clone(), r"int (\w+) = (\d+)", "long $1 = $2L", o), "long bb = 22L");
        assert!(find_all(t, "(", o).is_err());
        assert_eq!(nearest(&m, 5), Some(1));
    }
}
