//! Автодополнение без JVM: ключевые слова, популярные классы JDK, идентификаторы файла, шаблоны.

use crate::lexer::{tokenize, TokenKind, KEYWORDS, PRIMITIVES};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ItemKind {
    Snippet,
    Local,
    Type,
    Keyword,
}

#[derive(Debug, Clone)]
pub struct Item {
    pub label: String,
    /// Текст для вставки (для шаблонов отличается от label).
    pub insert: String,
    pub kind: ItemKind,
    pub detail: &'static str,
}

pub const JDK_TYPES: &[&str] = &[
    "ArrayList", "Arrays", "ArrayDeque", "BigDecimal", "BigInteger", "Boolean", "BufferedReader",
    "BufferedWriter", "Byte", "Character", "Class", "Collections", "Collectors", "Comparator",
    "CompletableFuture", "ConcurrentHashMap", "Deque", "Double", "Duration", "Exception", "ExecutorService",
    "Executors", "File", "Files", "Float", "Function", "HashMap", "HashSet", "IllegalArgumentException",
    "IllegalStateException", "InputStream", "Instant", "Integer", "IOException", "Iterable", "Iterator",
    "LinkedHashMap", "LinkedHashSet", "LinkedList", "List", "LocalDate", "LocalDateTime", "Long", "Map",
    "Math", "Object", "Objects", "Optional", "OutputStream", "Path", "Paths", "Pattern", "PrintStream",
    "Queue", "Random", "Record", "Runnable", "RuntimeException", "Scanner", "Set", "Short", "Stream",
    "String", "StringBuilder", "Supplier", "Consumer", "Predicate", "BiFunction", "System", "Thread",
    "Throwable", "TimeUnit", "TreeMap", "TreeSet", "UUID", "Override", "Deprecated", "FunctionalInterface",
    "SuppressWarnings", "AtomicInteger", "AtomicLong", "ReentrantLock", "NullPointerException",
    "UnsupportedOperationException", "IndexOutOfBoundsException", "Iterable", "Comparable", "Cloneable",
    "AutoCloseable", "CharSequence", "Number", "Enum", "Void",
];

/// Шаблоны (live templates). `$0` — позиция курсора после вставки.
const SNIPPETS: &[(&str, &str, &str)] = &[
    ("psvm", "public static void main(String[] args) {\n    $0\n}", "main method"),
    ("main", "public static void main(String[] args) {\n    $0\n}", "main method"),
    ("sout", "System.out.println($0);", "print line"),
    ("souf", "System.out.printf(\"$0%n\");", "printf"),
    ("serr", "System.err.println($0);", "print to stderr"),
    ("fori", "for (int i = 0; i < $0; i++) {\n    \n}", "for loop"),
    ("iter", "for (var item : $0) {\n    \n}", "for-each loop"),
    ("ifn", "if ($0 == null) {\n    \n}", "if null"),
    ("inn", "if ($0 != null) {\n    \n}", "if not null"),
    ("try", "try {\n    $0\n} catch (Exception e) {\n    throw new RuntimeException(e);\n}", "try/catch"),
    ("thr", "throw new $0", "throw"),
];

/// Префикс идентификатора, заканчивающийся в `byte_pos`. Возвращает (начало, префикс).
pub fn prefix_at(src: &str, byte_pos: usize) -> (usize, &str) {
    let pos = crate::floor_char_boundary(src, byte_pos.min(src.len()));
    let mut start = pos;
    for (i, c) in src[..pos].char_indices().rev() {
        if c == '_' || c == '$' || c.is_alphanumeric() {
            start = i;
        } else {
            break;
        }
    }
    (start, &src[start..pos])
}

/// Подходит ли `cand` под `prefix`: начало строки или "camel hump" (aL → ArrayList).
pub fn matches(cand: &str, prefix: &str) -> Option<u32> {
    if prefix.is_empty() {
        return Some(3);
    }
    if cand.starts_with(prefix) {
        return Some(0);
    }
    if cand.to_lowercase().starts_with(&prefix.to_lowercase()) {
        return Some(1);
    }
    // CamelHumps: каждая буква префикса — продолжение текущего "горба" или начало следующего.
    let c: Vec<char> = cand.chars().collect();
    let p: Vec<char> = prefix.chars().collect();
    if p.len() > 32 || c.is_empty() || !eq(c[0], p[0]) {
        return None;
    }
    camel(&c, 1, &p[1..]).then_some(2)
}

fn eq(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase())
}

fn is_hump(c: &[char], j: usize) -> bool {
    j == 0 || (c[j].is_uppercase() && !c[j - 1].is_uppercase()) || c[j - 1] == '_'
}

fn camel(c: &[char], ci: usize, p: &[char]) -> bool {
    if p.is_empty() {
        return true;
    }
    if ci >= c.len() {
        return false;
    }
    if eq(c[ci], p[0]) && camel(c, ci + 1, &p[1..]) {
        return true;
    }
    (ci + 1..c.len()).any(|j| is_hump(c, j) && eq(c[j], p[0]) && camel(c, j + 1, &p[1..]))
}

pub fn complete(src: &str, byte_pos: usize, limit: usize) -> (usize, Vec<Item>) {
    let (start, prefix) = prefix_at(src, byte_pos);
    let after_dot = src[..start].trim_end().ends_with('.');
    let mut scored: Vec<(u32, Item)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut push = |score: u32, item: Item, seen: &mut std::collections::HashSet<String>| {
        if item.label != prefix && seen.insert(item.label.clone()) {
            scored.push((score, item));
        }
    };

    if !after_dot {
        for (k, body, d) in SNIPPETS {
            if !prefix.is_empty() && k.starts_with(prefix) {
                push(0, Item { label: k.to_string(), insert: body.to_string(), kind: ItemKind::Snippet, detail: d }, &mut seen);
            }
        }
    }

    // Идентификаторы текущего файла (кроме слова под курсором).
    for t in tokenize(src) {
        if !matches!(t.kind, TokenKind::Identifier | TokenKind::TypeName) {
            continue;
        }
        if t.start as usize == start {
            continue;
        }
        let w = t.text(src);
        if let Some(s) = matches(w, prefix) {
            let kind = if t.kind == TokenKind::TypeName { ItemKind::Type } else { ItemKind::Local };
            push(s * 10 + 1, Item { label: w.into(), insert: w.into(), kind, detail: "file" }, &mut seen);
        }
    }

    if !after_dot {
        for ty in JDK_TYPES {
            if let Some(s) = matches(ty, prefix) {
                push(s * 10 + 2, Item { label: ty.to_string(), insert: ty.to_string(), kind: ItemKind::Type, detail: "java" }, &mut seen);
            }
        }
        for kw in KEYWORDS.iter().chain(PRIMITIVES).chain(&["true", "false", "null"]) {
            if let Some(s) = matches(kw, prefix) {
                push(s * 10 + 3, Item { label: kw.to_string(), insert: kw.to_string(), kind: ItemKind::Keyword, detail: "keyword" }, &mut seen);
            }
        }
    }

    scored.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.label.len().cmp(&b.1.label.len())).then(a.1.label.cmp(&b.1.label)));
    scored.truncate(limit);
    (start, scored.into_iter().map(|x| x.1).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix() {
        assert_eq!(prefix_at("foo.ba", 6), (4, "ba"));
        assert_eq!(prefix_at("x = привет", 16), (4, "привет"));
    }

    #[test]
    fn camel() {
        assert!(matches("ArrayList", "AL").is_some());
        assert!(matches("ArrayList", "arrL").is_some());
        assert!(matches("HashMap", "hm").is_some());
        assert!(matches("HashMap", "xyz").is_none());
    }

    #[test]
    fn completes() {
        let src = "class A { int counter; void f() { cou } }";
        let pos = src.find("cou }").unwrap() + 3;
        let (start, items) = complete(src, pos, 20);
        assert_eq!(&src[start..pos], "cou");
        assert_eq!(items[0].label, "counter");

        let (_, items) = complete("sou", 3, 20);
        assert_eq!(items[0].kind, ItemKind::Snippet);
        assert!(items.iter().any(|i| i.insert == "System.out.println($0);"));
    }
}
