//! Структура Java-файла (классы, методы, поля) на основе потока токенов.
//! Это эвристический парсер: не строит AST, работает за O(n) и не аллоцирует лишнего.

use crate::lexer::{tokenize, Token, TokenKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolKind {
    Class,
    Interface,
    Enum,
    Record,
    Annotation,
    Method,
    Constructor,
    Field,
}

impl SymbolKind {
    pub fn icon(self) -> &'static str {
        match self {
            SymbolKind::Class => "C",
            SymbolKind::Interface => "I",
            SymbolKind::Enum => "E",
            SymbolKind::Record => "R",
            SymbolKind::Annotation => "@",
            SymbolKind::Method => "m",
            SymbolKind::Constructor => "c",
            SymbolKind::Field => "f",
        }
    }
    pub fn is_type(self) -> bool {
        matches!(
            self,
            SymbolKind::Class | SymbolKind::Interface | SymbolKind::Enum | SymbolKind::Record | SymbolKind::Annotation
        )
    }
}

#[derive(Debug, Clone)]
pub struct Symbol {
    pub name: String,
    pub kind: SymbolKind,
    /// Байтовое смещение имени.
    pub offset: usize,
    /// Глубина вложенности (0 — верхний уровень).
    pub depth: usize,
}

#[derive(Debug, Clone, Default)]
pub struct Outline {
    pub package: Option<String>,
    pub symbols: Vec<Symbol>,
    pub has_main: bool,
}

impl Outline {
    /// Полное имя главного (первого верхнеуровневого) типа файла.
    pub fn main_type_fqn(&self) -> Option<String> {
        let ty = self.symbols.iter().find(|s| s.kind.is_type() && s.depth == 0)?;
        Some(match &self.package {
            Some(p) => format!("{p}.{}", ty.name),
            None => ty.name.clone(),
        })
    }
}

pub fn outline(src: &str) -> Outline {
    let toks: Vec<Token> = tokenize(src).into_iter().filter(|t| !t.is_trivia()).collect();
    let text = |i: usize| toks.get(i).map(|t| t.text(src)).unwrap_or("");
    let mut out = Outline::default();

    // Стек: для каждого открытого `{` — является ли он телом типа.
    let mut braces: Vec<bool> = Vec::new();
    // Ожидается ли, что следующий `{` откроет тело типа.
    let mut pending_type = false;
    // Глубина в круглых скобках (внутри аргументов ничего не ищем).
    let mut parens = 0usize;
    let type_depth = |b: &Vec<bool>| b.iter().filter(|x| **x).count();

    let mut i = 0;
    while i < toks.len() {
        let t = toks[i];
        let s = t.text(src);
        match (t.kind, s) {
            (TokenKind::Keyword, "package") if braces.is_empty() => {
                let mut name = String::new();
                let mut j = i + 1;
                while j < toks.len() && text(j) != ";" {
                    name.push_str(text(j));
                    j += 1;
                }
                out.package = Some(name);
                i = j;
            }
            (TokenKind::Keyword, "import") => {
                while i < toks.len() && text(i) != ";" {
                    i += 1;
                }
            }
            (TokenKind::Keyword, kw @ ("class" | "interface" | "enum" | "record"))
                if parens == 0 && text(i.wrapping_sub(1)) != "." =>
            {
                let kind = match kw {
                    "class" => SymbolKind::Class,
                    "interface" if text(i.wrapping_sub(1)) == "@" => SymbolKind::Annotation,
                    "interface" => SymbolKind::Interface,
                    "enum" => SymbolKind::Enum,
                    _ => SymbolKind::Record,
                };
                if let Some(nt) = toks.get(i + 1) {
                    if matches!(nt.kind, TokenKind::TypeName | TokenKind::Identifier) {
                        out.symbols.push(Symbol {
                            name: nt.text(src).to_string(),
                            kind,
                            offset: nt.start as usize,
                            depth: type_depth(&braces),
                        });
                        pending_type = true;
                        i += 1;
                    }
                }
            }
            (TokenKind::Punct, "(") => parens += 1,
            (TokenKind::Punct, ")") => parens = parens.saturating_sub(1),
            (TokenKind::Punct, "{") => {
                braces.push(pending_type);
                pending_type = false;
            }
            (TokenKind::Punct, "}") => {
                braces.pop();
            }
            (TokenKind::Identifier | TokenKind::TypeName, name)
                if parens == 0 && braces.last() == Some(&true) =>
            {
                // Мы непосредственно в теле типа: ищем методы и поля.
                let prev = toks.get(i.wrapping_sub(1));
                let next = text(i + 1);
                let prev_is_type = prev.is_some_and(|p| {
                    matches!(p.kind, TokenKind::TypeName | TokenKind::Identifier | TokenKind::PrimitiveType)
                        || matches!(p.text(src), ">" | "]")
                });
                let prev_txt = prev.map(|p| p.text(src)).unwrap_or("");
                let depth = type_depth(&braces);
                let enclosing = out.symbols.iter().rev().find(|s| s.kind.is_type() && s.depth < depth);
                if next == "(" && prev_txt != "new" && prev_txt != "." {
                    let is_ctor = enclosing.is_some_and(|e| e.name == name) && !prev_is_type;
                    if prev_is_type || is_ctor {
                        let kind = if is_ctor { SymbolKind::Constructor } else { SymbolKind::Method };
                        if name == "main" && toks[..i].iter().rev().take(6).any(|t| t.text(src) == "static") {
                            out.has_main = true;
                        }
                        out.symbols.push(Symbol { name: name.to_string(), kind, offset: t.start as usize, depth });
                    }
                } else if prev_is_type && matches!(next, "=" | ";" | ",") && prev_txt != "." {
                    out.symbols.push(Symbol {
                        name: name.to_string(),
                        kind: SymbolKind::Field,
                        offset: t.start as usize,
                        depth,
                    });
                    // Пропускаем инициализатор до `;`, чтобы не принять его содержимое за поля.
                    if next == "=" {
                        let mut d = 0i32;
                        while i + 1 < toks.len() {
                            let x = text(i + 1);
                            if d == 0 && (x == ";" || x == ",") {
                                break;
                            }
                            match x {
                                "(" | "{" | "[" => d += 1,
                                ")" | "}" | "]" => d -= 1,
                                _ => {}
                            }
                            i += 1;
                        }
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_structure() {
        let src = r#"
package com.example.app;
import java.util.*;

/** Main */
public class Main {
    private final List<String> names = new ArrayList<>();
    static int counter;

    public Main() { }

    public static void main(String[] args) {
        if (args.length > 0) { System.out.println(args[0]); }
        Runnable r = new Runnable() { public void run() {} };
    }

    private <T> Map<String, T> build(int x) { return null; }

    interface Listener { void onEvent(String e); }
    enum Color { RED, GREEN }
    record Point(int x, int y) {}
}
"#;
        let o = outline(src);
        assert_eq!(o.package.as_deref(), Some("com.example.app"));
        assert!(o.has_main);
        assert_eq!(o.main_type_fqn().as_deref(), Some("com.example.app.Main"));
        let names: Vec<_> = o.symbols.iter().map(|s| (s.kind, s.name.as_str())).collect();
        assert!(names.contains(&(SymbolKind::Class, "Main")));
        assert!(names.contains(&(SymbolKind::Field, "names")));
        assert!(names.contains(&(SymbolKind::Field, "counter")));
        assert!(names.contains(&(SymbolKind::Constructor, "Main")));
        assert!(names.contains(&(SymbolKind::Method, "main")));
        assert!(names.contains(&(SymbolKind::Method, "build")));
        assert!(names.contains(&(SymbolKind::Interface, "Listener")));
        assert!(names.contains(&(SymbolKind::Method, "onEvent")));
        assert!(names.contains(&(SymbolKind::Enum, "Color")));
        assert!(names.contains(&(SymbolKind::Record, "Point")));
        // Метод анонимного класса и вызовы не должны попадать в outline.
        assert!(!names.iter().any(|(_, n)| *n == "println" || *n == "run"));
    }
}
