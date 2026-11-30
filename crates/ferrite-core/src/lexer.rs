//! Однопроходный лексер Java. Не аллоцирует строки: токен — это вид + диапазон байт.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenKind {
    Whitespace,
    LineComment,
    BlockComment,
    DocComment,
    Keyword,
    /// Примитивные типы и `var`/`void`.
    PrimitiveType,
    /// Идентификатор, начинающийся с заглавной буквы (эвристически — тип).
    TypeName,
    Identifier,
    Annotation,
    String,
    TextBlock,
    Char,
    Number,
    Literal, // true / false / null
    Operator,
    Punct,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub start: u32,
    pub end: u32,
}

impl Token {
    #[inline]
    pub fn text<'a>(&self, src: &'a str) -> &'a str {
        &src[self.start as usize..self.end as usize]
    }
    #[inline]
    pub fn is_trivia(&self) -> bool {
        matches!(
            self.kind,
            TokenKind::Whitespace | TokenKind::LineComment | TokenKind::BlockComment | TokenKind::DocComment
        )
    }
}

pub const KEYWORDS: &[&str] = &[
    "abstract", "assert", "break", "case", "catch", "class", "const", "continue", "default", "do",
    "else", "enum", "exports", "extends", "final", "finally", "for", "goto", "if", "implements",
    "import", "instanceof", "interface", "module", "native", "new", "non-sealed", "open", "opens",
    "package", "permits", "private", "protected", "provides", "public", "record", "requires",
    "return", "sealed", "static", "strictfp", "super", "switch", "synchronized", "this", "throw",
    "throws", "to", "transient", "transitive", "try", "uses", "volatile", "while", "with", "yield",
];

pub const PRIMITIVES: &[&str] = &[
    "boolean", "byte", "char", "double", "float", "int", "long", "short", "void", "var",
];

/// Контекстные ключевые слова, которые подсвечиваем только как ключевые
/// (в реальном коде они почти никогда не используются как имена).
fn is_keyword(s: &str) -> bool {
    // Контекстные слова модулей подсвечиваются как идентификаторы, чтобы не путать `to`, `with` и т.п.
    const SOFT: &[&str] = &["exports", "module", "open", "opens", "provides", "requires", "to", "transitive", "uses", "with"];
    KEYWORDS.contains(&s) && !SOFT.contains(&s)
}

pub fn tokenize(src: &str) -> Vec<Token> {
    let bytes = src.as_bytes();
    let n = bytes.len();
    let mut out = Vec::with_capacity(n / 4);
    let mut i = 0usize;

    while i < n {
        let start = i;
        let c = bytes[i];
        let kind = match c {
            b' ' | b'\t' | b'\r' | b'\n' | 0x0c => {
                while i < n && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n' | 0x0c) {
                    i += 1;
                }
                TokenKind::Whitespace
            }
            b'/' if i + 1 < n && bytes[i + 1] == b'/' => {
                while i < n && bytes[i] != b'\n' {
                    i += 1;
                }
                TokenKind::LineComment
            }
            b'/' if i + 1 < n && bytes[i + 1] == b'*' => {
                let doc = i + 2 < n && bytes[i + 2] == b'*' && !(i + 3 < n && bytes[i + 3] == b'/');
                i += 2;
                while i < n && !(bytes[i] == b'*' && i + 1 < n && bytes[i + 1] == b'/') {
                    i += 1;
                }
                i = (i + 2).min(n);
                if doc { TokenKind::DocComment } else { TokenKind::BlockComment }
            }
            b'"' if src[i..].starts_with("\"\"\"") => {
                i += 3;
                loop {
                    if i >= n {
                        break;
                    }
                    if bytes[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if bytes[i..].starts_with(b"\"\"\"") {
                        i += 3;
                        break;
                    }
                    i += 1;
                }
                i = i.min(n);
                TokenKind::TextBlock
            }
            b'"' | b'\'' => {
                let q = c;
                i += 1;
                while i < n && bytes[i] != q && bytes[i] != b'\n' {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i = (i + 1).min(n);
                if q == b'"' { TokenKind::String } else { TokenKind::Char }
            }
            b'0'..=b'9' => {
                i = scan_number(bytes, i);
                TokenKind::Number
            }
            b'.' if i + 1 < n && bytes[i + 1].is_ascii_digit() => {
                i = scan_number(bytes, i);
                TokenKind::Number
            }
            b'@' if i + 1 < n && is_ident_start(src, i + 1) && !src[i + 1..].starts_with("interface") => {
                i += 1;
                i = scan_ident(src, i);
                // @a.b.Annotation
                while i + 1 < n && bytes[i] == b'.' && is_ident_start(src, i + 1) {
                    i = scan_ident(src, i + 1);
                }
                TokenKind::Annotation
            }
            _ if is_ident_start(src, i) => {
                i = scan_ident(src, i);
                // non-sealed
                if &src[start..i] == "non" && src[i..].starts_with("-sealed") {
                    i += 7;
                }
                let word = &src[start..i];
                if is_keyword(word) {
                    TokenKind::Keyword
                } else if PRIMITIVES.contains(&word) {
                    TokenKind::PrimitiveType
                } else if matches!(word, "true" | "false" | "null") {
                    TokenKind::Literal
                } else if word.chars().next().is_some_and(|ch| ch.is_uppercase()) {
                    TokenKind::TypeName
                } else {
                    TokenKind::Identifier
                }
            }
            b'(' | b')' | b'{' | b'}' | b'[' | b']' | b';' | b',' | b'.' | b'@' => {
                i += 1;
                if c == b'.' && src[i..].starts_with("..") {
                    i += 2;
                }
                TokenKind::Punct
            }
            b'=' | b'>' | b'<' | b'!' | b'~' | b'?' | b':' | b'+' | b'-' | b'*' | b'/' | b'&' | b'|'
            | b'^' | b'%' => {
                i += 1;
                // Склеиваем составные операторы, кроме '>' (чтобы `List<List<A>>` не ломал дженерики).
                if c != b'>' {
                    while i < n
                        && matches!(bytes[i], b'=' | b'<' | b'&' | b'|' | b'+' | b'-' | b':')
                        && i - start < 3
                    {
                        i += 1;
                    }
                } else if i < n && bytes[i] == b'=' {
                    i += 1;
                }
                TokenKind::Operator
            }
            _ => {
                // Пропускаем один символ (с учётом UTF-8).
                i += src[i..].chars().next().map(|ch| ch.len_utf8()).unwrap_or(1);
                TokenKind::Unknown
            }
        };
        out.push(Token { kind, start: start as u32, end: i as u32 });
    }
    out
}

#[inline]
fn is_ident_start(src: &str, i: usize) -> bool {
    src[i..]
        .chars()
        .next()
        .is_some_and(|c| c == '_' || c == '$' || c.is_alphabetic())
}

#[inline]
fn scan_ident(src: &str, mut i: usize) -> usize {
    for c in src[i..].chars() {
        if c == '_' || c == '$' || c.is_alphanumeric() {
            i += c.len_utf8();
        } else {
            break;
        }
    }
    i
}

fn scan_number(b: &[u8], mut i: usize) -> usize {
    let n = b.len();
    if i + 1 < n && b[i] == b'0' && matches!(b[i + 1], b'x' | b'X' | b'b' | b'B') {
        i += 2;
        while i < n && (b[i].is_ascii_hexdigit() || b[i] == b'_') {
            i += 1;
        }
    } else {
        while i < n && (b[i].is_ascii_digit() || b[i] == b'_' || b[i] == b'.') {
            i += 1;
        }
        if i < n && matches!(b[i], b'e' | b'E') {
            i += 1;
            if i < n && matches!(b[i], b'+' | b'-') {
                i += 1;
            }
            while i < n && b[i].is_ascii_digit() {
                i += 1;
            }
        }
    }
    if i < n && matches!(b[i], b'l' | b'L' | b'f' | b'F' | b'd' | b'D') {
        i += 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<(TokenKind, &str)> {
        tokenize(src)
            .into_iter()
            .filter(|t| t.kind != TokenKind::Whitespace)
            .map(|t| (t.kind, t.text(src)))
            .collect()
    }

    #[test]
    fn basic() {
        let k = kinds("public class A { int x = 0x1F; String s = \"hi\\\"\"; }");
        assert_eq!(k[0], (TokenKind::Keyword, "public"));
        assert_eq!(k[2], (TokenKind::TypeName, "A"));
        assert!(k.contains(&(TokenKind::Number, "0x1F")));
        assert!(k.contains(&(TokenKind::String, "\"hi\\\"\"")));
    }

    #[test]
    fn comments_and_annotations() {
        let k = kinds("/** doc */ @Override // hi\n/* b */");
        assert_eq!(k[0].0, TokenKind::DocComment);
        assert_eq!(k[1], (TokenKind::Annotation, "@Override"));
        assert_eq!(k[2].0, TokenKind::LineComment);
        assert_eq!(k[3].0, TokenKind::BlockComment);
    }

    #[test]
    fn text_block_and_generics() {
        let k = kinds("String t = \"\"\"\n  a \"q\"\n\"\"\"; List<List<A>> x;");
        assert!(k.iter().any(|t| t.0 == TokenKind::TextBlock));
        assert_eq!(k.iter().filter(|t| t.1 == ">").count(), 2);
    }

    #[test]
    fn unterminated_is_safe() {
        for s in ["\"abc", "/* x", "\"\"\"abc", "'a", "@", "0x", "ж"] {
            let t = tokenize(s);
            assert_eq!(t.last().unwrap().end as usize, s.len());
        }
    }
}
