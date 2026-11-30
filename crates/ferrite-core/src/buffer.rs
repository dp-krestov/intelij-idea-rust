//! Ядро текстового редактора: курсоры (в т.ч. мультикурсор), правки, отмена/повтор,
//! команды IntelliJ (Ctrl+D, Ctrl+/, Ctrl+W, Alt+Shift+↑↓, Alt+J …).
//!
//! Текст хранится снаружи (`&mut String`) — так его продолжают читать анализаторы (лексер,
//! outline, javac-проверка) без копирования. Все позиции — байтовые смещения на границах символов.

use std::ops::Range;

use crate::lexer::{tokenize, TokenKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Sel {
    pub anchor: usize,
    pub head: usize,
}

impl Sel {
    pub fn caret(p: usize) -> Sel {
        Sel { anchor: p, head: p }
    }
    pub fn new(anchor: usize, head: usize) -> Sel {
        Sel { anchor, head }
    }
    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Group {
    Typing,
    Delete,
    Other,
}

#[derive(Debug, Clone)]
struct Edit {
    pos: usize,
    removed: String,
    inserted: String,
}

#[derive(Debug, Clone)]
struct Change {
    /// Правки в порядке применения (от конца текста к началу).
    edits: Vec<Edit>,
    before: Vec<Sel>,
    after: Vec<Sel>,
    group: Group,
}

/// Состояние редактора одного файла.
#[derive(Debug, Clone)]
pub struct EditState {
    pub sels: Vec<Sel>,
    /// Индекс основного курсора в `sels`.
    pub primary: usize,
    /// Целевая колонка (в символах) для вертикального перемещения.
    goal: Vec<Option<usize>>,
    undo: Vec<Change>,
    redo: Vec<Change>,
    /// Увеличивается при каждом изменении текста.
    pub version: u64,
    line_starts: Vec<usize>,
    lines_version: u64,
    expand_stack: Vec<Vec<Sel>>,
    /// Не склеивать следующую правку с предыдущей (после перемещения курсора и т.п.).
    break_group: bool,
}

impl Default for EditState {
    fn default() -> Self {
        EditState {
            sels: vec![Sel::caret(0)],
            primary: 0,
            goal: vec![None],
            undo: Vec::new(),
            redo: Vec::new(),
            version: 0,
            line_starts: vec![0],
            lines_version: u64::MAX,
            expand_stack: Vec::new(),
            break_group: false,
        }
    }
}

const INDENT: &str = "    ";
const UNDO_LIMIT: usize = 2000;

fn prev_boundary(t: &str, p: usize) -> usize {
    t[..p].char_indices().next_back().map(|(i, _)| i).unwrap_or(0)
}
fn next_boundary(t: &str, p: usize) -> usize {
    t[p..].chars().next().map(|c| p + c.len_utf8()).unwrap_or(t.len())
}
fn is_word(c: char) -> bool {
    c == '_' || c == '$' || c.is_alphanumeric()
}

impl EditState {
    // ------------------------------------------------------------------
    // Строки
    // ------------------------------------------------------------------

    fn ensure_lines(&mut self, text: &str) {
        if self.lines_version == self.version && !self.line_starts.is_empty() {
            return;
        }
        self.line_starts.clear();
        self.line_starts.push(0);
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                self.line_starts.push(i + 1);
            }
        }
        self.lines_version = self.version;
    }

    /// Начала строк (байты). Пересчитываются лениво после правок.
    pub fn lines<'a>(&'a mut self, text: &str) -> &'a [usize] {
        self.ensure_lines(text);
        &self.line_starts
    }

    pub fn line_count(&mut self, text: &str) -> usize {
        self.lines(text).len()
    }

    pub fn line_of(&mut self, text: &str, pos: usize) -> usize {
        let ls = self.lines(text);
        match ls.binary_search(&pos) {
            Ok(i) => i,
            Err(i) => i - 1,
        }
    }

    /// Диапазон строки без `\n`.
    pub fn line_range(&mut self, text: &str, line: usize) -> Range<usize> {
        let ls = self.lines(text);
        let start = ls[line.min(ls.len() - 1)];
        let end = ls.get(line + 1).map(|e| e - 1).unwrap_or(text.len());
        start..end.max(start)
    }

    /// Колонка в символах.
    pub fn col_of(&mut self, text: &str, pos: usize) -> usize {
        let line = self.line_of(text, pos);
        let start = self.line_range(text, line).start;
        text[start..pos].chars().count()
    }

    fn pos_at(&mut self, text: &str, line: usize, col: usize) -> usize {
        let r = self.line_range(text, line);
        text[r.clone()].char_indices().nth(col).map(|(i, _)| r.start + i).unwrap_or(r.end)
    }

    pub fn primary_sel(&self) -> Sel {
        self.sels[self.primary.min(self.sels.len() - 1)]
    }

    pub fn cursor(&self) -> usize {
        self.primary_sel().head
    }

    // ------------------------------------------------------------------
    // Курсоры
    // ------------------------------------------------------------------

    pub fn set_cursor(&mut self, p: usize) {
        self.sels = vec![Sel::caret(p)];
        self.primary = 0;
        self.goal = vec![None];
        self.break_group = true;
        self.expand_stack.clear();
    }

    pub fn set_selection(&mut self, anchor: usize, head: usize) {
        self.sels = vec![Sel::new(anchor, head)];
        self.primary = 0;
        self.goal = vec![None];
        self.break_group = true;
    }

    /// Alt+клик: добавить курсор.
    pub fn add_cursor(&mut self, p: usize) {
        if let Some(i) = self.sels.iter().position(|s| s.is_empty() && s.head == p) {
            if self.sels.len() > 1 {
                self.sels.remove(i);
                self.goal.remove(i);
                self.primary = self.sels.len() - 1;
            }
            return;
        }
        self.sels.push(Sel::caret(p));
        self.goal.push(None);
        self.primary = self.sels.len() - 1;
        self.normalize();
        self.break_group = true;
    }

    /// Esc: оставить один основной курсор.
    pub fn single_cursor(&mut self) {
        let p = self.primary_sel();
        self.sels = vec![p];
        self.primary = 0;
        self.goal = vec![None];
    }

    /// Упорядочить курсоры и слить пересекающиеся выделения.
    fn normalize(&mut self) {
        if self.sels.is_empty() {
            self.sels.push(Sel::caret(0));
            self.primary = 0;
        }
        let primary = self.primary_sel();
        let mut v: Vec<Sel> = self.sels.clone();
        v.sort_by_key(|s| (s.range().start, s.range().end));
        let mut out: Vec<Sel> = Vec::with_capacity(v.len());
        for s in v {
            if let Some(last) = out.last_mut() {
                let (lr, sr) = (last.range(), s.range());
                if sr.start < lr.end || sr == lr {
                    let start = lr.start.min(sr.start);
                    let end = lr.end.max(sr.end);
                    *last = if last.anchor <= last.head { Sel::new(start, end) } else { Sel::new(end, start) };
                    continue;
                }
            }
            out.push(s);
        }
        self.primary = out.iter().position(|s| s.range().contains(&primary.head) || s.head == primary.head).unwrap_or(out.len() - 1);
        self.goal.resize(out.len(), None);
        self.sels = out;
    }

    fn map_sels(&mut self, text: &mut String, select: bool, f: impl Fn(&mut Self, &str, usize, Option<usize>) -> (usize, Option<usize>)) {
        let sels = self.sels.clone();
        let goals = self.goal.clone();
        let mut new = Vec::with_capacity(sels.len());
        let mut new_goal = Vec::with_capacity(sels.len());
        for (i, s) in sels.iter().enumerate() {
            let (h, g) = f(self, text, s.head, goals.get(i).copied().flatten());
            new.push(if select { Sel::new(s.anchor, h) } else { Sel::caret(h) });
            new_goal.push(g);
        }
        self.sels = new;
        self.goal = new_goal;
        self.normalize();
        self.break_group = true;
        self.expand_stack.clear();
    }

    pub fn move_left(&mut self, text: &mut String, select: bool, word: bool) {
        let collapse = !select && !word;
        if collapse && self.sels.iter().any(|s| !s.is_empty()) {
            self.sels = self.sels.iter().map(|s| Sel::caret(s.range().start)).collect();
            self.normalize();
            return;
        }
        self.map_sels(text, select, |_, t, p, _| (if word { word_left(t, p) } else { prev_boundary(t, p) }, None));
    }

    pub fn move_right(&mut self, text: &mut String, select: bool, word: bool) {
        let collapse = !select && !word;
        if collapse && self.sels.iter().any(|s| !s.is_empty()) {
            self.sels = self.sels.iter().map(|s| Sel::caret(s.range().end)).collect();
            self.normalize();
            return;
        }
        self.map_sels(text, select, |_, t, p, _| (if word { word_right(t, p) } else { next_boundary(t, p) }, None));
    }

    pub fn move_vertical(&mut self, text: &mut String, delta: isize, select: bool) {
        self.map_sels(text, select, |st, t, p, goal| {
            let line = st.line_of(t, p);
            let col = goal.unwrap_or_else(|| st.col_of(t, p));
            let last = st.line_count(t) - 1;
            let target = (line as isize + delta).clamp(0, last as isize) as usize;
            if target == line {
                let np = if delta < 0 { 0 } else { t.len() };
                return (if delta == 0 { p } else { np }, Some(col));
            }
            (st.pos_at(t, target, col), Some(col))
        });
    }

    /// Home: сначала к первому непробельному символу, повторно — к началу строки (как в IntelliJ).
    pub fn move_home(&mut self, text: &mut String, select: bool) {
        self.map_sels(text, select, |st, t, p, _| {
            let line = st.line_of(t, p);
            let r = st.line_range(t, line);
            let first = r.start + (t[r.clone()].len() - t[r.clone()].trim_start().len());
            (if p == first { r.start } else { first }, None)
        });
    }

    pub fn move_end(&mut self, text: &mut String, select: bool) {
        self.map_sels(text, select, |st, t, p, _| {
            let line = st.line_of(t, p);
            (st.line_range(t, line).end, None)
        });
    }

    pub fn move_doc(&mut self, text: &mut String, end: bool, select: bool) {
        let len = text.len();
        self.map_sels(text, select, |_, _, _, _| (if end { len } else { 0 }, None));
    }

    pub fn select_all(&mut self, text: &str) {
        self.set_selection(0, text.len());
    }

    /// Двойной клик: выделить слово.
    pub fn select_word_at(&mut self, text: &str, p: usize) {
        let r = word_range(text, p);
        self.set_selection(r.start, r.end);
    }

    /// Тройной клик: выделить строку целиком (с переводом строки).
    pub fn select_line_at(&mut self, text: &mut String, p: usize) {
        let line = self.line_of(text, p);
        let r = self.line_range(text, line);
        let end = if r.end < text.len() { r.end + 1 } else { r.end };
        self.set_selection(r.start, end);
    }

    /// Alt+J: добавить выделение следующего вхождения выделенного текста (или слова под курсором).
    pub fn add_next_occurrence(&mut self, text: &str) -> bool {
        let p = self.primary_sel();
        if p.is_empty() {
            let r = word_range(text, p.head);
            if r.is_empty() {
                return false;
            }
            self.sels[self.primary] = Sel::new(r.start, r.end);
            return true;
        }
        let needle = &text[p.range()];
        let from = self.sels.iter().map(|s| s.range().end).max().unwrap_or(0);
        let found = text[from..].find(needle).map(|i| from + i).or_else(|| text[..p.range().start].find(needle));
        match found {
            Some(i) if !self.sels.iter().any(|s| s.range().start == i) => {
                self.sels.push(Sel::new(i, i + needle.len()));
                self.goal.push(None);
                self.primary = self.sels.len() - 1;
                self.normalize();
                true
            }
            _ => false,
        }
    }

    /// Ctrl+Alt+Shift+J: выделить все вхождения.
    pub fn select_all_occurrences(&mut self, text: &str) {
        let p = self.primary_sel();
        let r = if p.is_empty() { word_range(text, p.head) } else { p.range() };
        if r.is_empty() {
            return;
        }
        let needle = text[r].to_string();
        let mut v = Vec::new();
        let mut from = 0;
        while let Some(i) = text[from..].find(&needle) {
            v.push(Sel::new(from + i, from + i + needle.len()));
            from += i + needle.len().max(1);
            if v.len() >= 10_000 {
                break;
            }
        }
        if !v.is_empty() {
            self.goal = vec![None; v.len()];
            self.primary = v.len() - 1;
            self.sels = v;
        }
    }

    /// Ctrl+W: расширить выделение — слово → строка/содержимое скобок → скобки → строка → весь файл.
    pub fn extend_selection(&mut self, text: &mut String) {
        let cur = self.primary_sel().range();
        let mut cands: Vec<Range<usize>> = Vec::new();
        cands.push(word_range(text, cur.start));
        let toks = tokenize(text);
        for t in &toks {
            let (a, b) = (t.start as usize, t.end as usize);
            if matches!(t.kind, TokenKind::String | TokenKind::TextBlock | TokenKind::Char | TokenKind::LineComment | TokenKind::BlockComment | TokenKind::DocComment)
                && a <= cur.start
                && cur.end <= b
            {
                let q = if t.kind == TokenKind::TextBlock { 3 } else if matches!(t.kind, TokenKind::String | TokenKind::Char) { 1 } else { 0 };
                if b - a >= 2 * q {
                    cands.push(a + q..b - q);
                }
                cands.push(a..b);
            }
        }
        // Пары скобок, охватывающие выделение.
        let mut stack: Vec<usize> = Vec::new();
        for t in toks.iter().filter(|t| t.kind == TokenKind::Punct) {
            match t.text(text) {
                "(" | "[" | "{" => stack.push(t.start as usize),
                ")" | "]" | "}" => {
                    if let Some(open) = stack.pop() {
                        let close = t.start as usize;
                        if open < cur.start.max(open + 1) && close >= cur.end {
                            let inner = open + 1..close;
                            let trimmed_start = inner.start + (text[inner.clone()].len() - text[inner.clone()].trim_start().len());
                            let trimmed_end = inner.start + text[inner.clone()].trim_end().len();
                            if trimmed_start <= trimmed_end {
                                cands.push(trimmed_start..trimmed_end);
                            }
                            cands.push(inner);
                            cands.push(open..close + 1);
                        }
                    }
                }
                _ => {}
            }
        }
        let l0 = self.line_of(text, cur.start);
        let l1 = self.line_of(text, cur.end);
        let r0 = self.line_range(text, l0);
        let r1 = self.line_range(text, l1);
        let first = r0.start + (text[r0.clone()].len() - text[r0.clone()].trim_start().len());
        cands.push(first..r1.end);
        cands.push(r0.start..(r1.end + 1).min(text.len()));
        cands.push(0..text.len());
        let best = cands
            .into_iter()
            .filter(|c| c.start <= cur.start && c.end >= cur.end && (c.end - c.start) > (cur.end - cur.start))
            .min_by_key(|c| c.end - c.start);
        if let Some(b) = best {
            self.expand_stack.push(self.sels.clone());
            self.sels = vec![Sel::new(b.start, b.end)];
            self.primary = 0;
            self.goal = vec![None];
        }
    }

    /// Ctrl+Shift+W: вернуть предыдущее выделение.
    pub fn shrink_selection(&mut self) {
        if let Some(prev) = self.expand_stack.pop() {
            self.goal = vec![None; prev.len()];
            self.primary = prev.len() - 1;
            self.sels = prev;
        }
    }

    // ------------------------------------------------------------------
    // Правки
    // ------------------------------------------------------------------

    /// Применить непересекающиеся правки (в любом порядке) и установить новые курсоры.
    fn apply(&mut self, text: &mut String, mut edits: Vec<(Range<usize>, String)>, after: Vec<Sel>, group: Group) {
        edits.sort_by_key(|e| e.0.start);
        edits.retain(|(r, s)| !(r.is_empty() && s.is_empty()));
        if edits.is_empty() {
            self.sels = after;
            self.goal = vec![None; self.sels.len()];
            self.normalize();
            return;
        }
        let before = self.sels.clone();
        let mut applied = Vec::with_capacity(edits.len());
        for (r, s) in edits.into_iter().rev() {
            let removed = text[r.clone()].to_string();
            text.replace_range(r.clone(), &s);
            applied.push(Edit { pos: r.start, removed, inserted: s });
        }
        self.version += 1;
        self.redo.clear();
        self.expand_stack.clear();
        // Склейка последовательного набора/удаления в одну отмену.
        let mergeable = !self.break_group
            && group != Group::Other
            && self.undo.last().is_some_and(|c| c.group == group && c.after == before)
            && applied.iter().all(|e| !e.inserted.contains('\n') && e.inserted.chars().count() <= 1 && e.removed.chars().count() <= 1);
        if mergeable {
            let last = self.undo.last_mut().unwrap();
            last.edits.extend(applied);
            last.after = after.clone();
        } else {
            self.undo.push(Change { edits: applied, before, after: after.clone(), group });
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
        }
        self.break_group = false;
        self.sels = after;
        self.goal = vec![None; self.sels.len()];
        self.normalize();
    }

    /// Заменить каждое выделение результатом `f`; `f` возвращает (вставка, смещение курсора в ней, длина выделения после).
    fn replace_each(&mut self, text: &mut String, group: Group, f: impl Fn(&str, Sel, &str) -> (Range<usize>, String, usize, usize)) {
        let mut sels = self.sels.clone();
        sels.sort_by_key(|s| s.range().start);
        let mut edits = Vec::new();
        let mut after = Vec::new();
        let mut delta: isize = 0;
        let mut last_end = 0usize;
        for s in sels {
            let (r, ins, caret, sel_len) = f(text, s, &text[s.range()]);
            if r.start < last_end {
                continue; // пересечение правок разных курсоров — пропускаем
            }
            last_end = r.end;
            let base = (r.start as isize + delta) as usize;
            let head = base + caret;
            after.push(if sel_len > 0 { Sel::new(head - sel_len, head) } else { Sel::caret(head) });
            delta += ins.len() as isize - (r.end - r.start) as isize;
            edits.push((r, ins));
        }
        self.apply(text, edits, after, group);
    }

    /// Набор текста (буква, вставка). Автозакрытие скобок и кавычек, "перешагивание" закрывающей.
    pub fn type_text(&mut self, text: &mut String, s: &str) {
        if s.is_empty() {
            return;
        }
        let single = s.chars().count() == 1;
        let ch = s.chars().next().unwrap();
        let group = if single && ch != '\n' { Group::Typing } else { Group::Other };
        self.replace_each(text, group, |t, sel, selected| {
            let r = sel.range();
            if single {
                // Обернуть выделение в скобки/кавычки.
                if !selected.is_empty() {
                    if let Some(close) = pair_of(ch) {
                        return (r, format!("{ch}{selected}{close}"), selected.len() + 2, 0);
                    }
                }
                let next = t[r.end..].chars().next();
                // Перешагнуть закрывающую скобку/кавычку, если она уже стоит.
                if selected.is_empty() && matches!(ch, ')' | ']' | '}' | '"' | '\'') && next == Some(ch) {
                    return (r.end..r.end, String::new(), ch.len_utf8(), 0);
                }
                // Автозакрытие.
                if let Some(close) = pair_of(ch) {
                    let prev = t[..r.start].chars().next_back();
                    let allow = match ch {
                        '"' | '\'' => !prev.is_some_and(is_word) && !next.is_some_and(is_word),
                        _ => next.is_none_or(|c| c.is_whitespace() || matches!(c, ')' | ']' | '}' | ';' | ',')),
                    };
                    if allow {
                        return (r, format!("{ch}{close}"), ch.len_utf8(), 0);
                    }
                }
                // `}` в пустой строке — сдвинуть на уровень влево.
                if ch == '}' {
                    let ls = t[..r.start].rfind('\n').map(|x| x + 1).unwrap_or(0);
                    let before = &t[ls..r.start];
                    if before.len() >= 4 && before.bytes().all(|b| b == b' ') {
                        let keep = before.len() - 4;
                        return (ls..r.end, format!("{}}}", " ".repeat(keep)), keep + 1, 0);
                    }
                }
            }
            (r, s.to_string(), s.len(), 0)
        });
    }

    /// Enter: перевод строки с автоотступом; между `{}` — раскрытие блока.
    pub fn newline(&mut self, text: &mut String) {
        self.replace_each(text, Group::Other, |t, sel, _| {
            let r = sel.range();
            let ls = t[..r.start].rfind('\n').map(|x| x + 1).unwrap_or(0);
            let line = &t[ls..r.start];
            let base: String = line.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
            let opens = matches!(line.trim_end().chars().last(), Some('{' | '(' | '['));
            let next = t[r.end..].chars().next();
            let closes = matches!(next, Some('}' | ')' | ']'));
            let mut ins = format!("\n{base}");
            if opens {
                ins.push_str(INDENT);
            }
            let caret = ins.len();
            if opens && closes {
                ins.push('\n');
                ins.push_str(&base);
            }
            (r, ins, caret, 0)
        });
    }

    pub fn backspace(&mut self, text: &mut String, word: bool) {
        self.replace_each(text, Group::Delete, |t, sel, _| {
            let r = sel.range();
            if !r.is_empty() {
                return (r, String::new(), 0, 0);
            }
            if r.start == 0 {
                return (r, String::new(), 0, 0);
            }
            if word {
                let w = word_left(t, r.start);
                return (w..r.start, String::new(), 0, 0);
            }
            let prev = prev_boundary(t, r.start);
            let pc = t[prev..r.start].chars().next();
            let nc = t[r.start..].chars().next();
            // Удалить пустую пару скобок/кавычек целиком.
            if let (Some(p), Some(n)) = (pc, nc) {
                if pair_of(p) == Some(n) {
                    return (prev..r.start + n.len_utf8(), String::new(), 0, 0);
                }
            }
            (prev..r.start, String::new(), 0, 0)
        });
    }

    pub fn delete(&mut self, text: &mut String, word: bool) {
        self.replace_each(text, Group::Delete, |t, sel, _| {
            let r = sel.range();
            if !r.is_empty() {
                return (r, String::new(), 0, 0);
            }
            let end = if word { word_right(t, r.start) } else { next_boundary(t, r.start) };
            (r.start..end, String::new(), 0, 0)
        });
    }

    /// Tab: отступ до следующей позиции, кратной 4; с многострочным выделением — сдвиг строк вправо.
    pub fn tab(&mut self, text: &mut String) {
        if self.sels.iter().any(|s| {
            let r = s.range();
            text[r].contains('\n')
        }) {
            return self.indent_lines(text, true);
        }
        let starts: Vec<usize> = self.sels.iter().map(|s| s.range().start).collect();
        let cols: Vec<(usize, usize)> = starts.into_iter().map(|p| (p, self.col_of(text, p))).collect();
        self.replace_each(text, Group::Other, |_, sel, _| {
            let col = cols.iter().find(|(p, _)| *p == sel.range().start).map(|x| x.1).unwrap_or(0);
            let n = 4 - col % 4;
            (sel.range(), " ".repeat(n), n, 0)
        });
    }

    /// Сдвиг выделенных строк на уровень вправо/влево (Tab / Shift+Tab).
    pub fn indent_lines(&mut self, text: &mut String, right: bool) {
        let lines = self.selected_lines(text);
        let mut edits = Vec::new();
        for &l in &lines {
            let r = self.line_range(text, l);
            if right {
                if r.start < r.end || lines.len() == 1 {
                    edits.push((r.start..r.start, INDENT.to_string()));
                }
            } else {
                let n = text[r.clone()].bytes().take(4).take_while(|b| *b == b' ').count();
                if n > 0 {
                    edits.push((r.start..r.start + n, String::new()));
                }
            }
        }
        let after = self.shift_sels(&edits);
        self.apply(text, edits, after, Group::Other);
    }

    /// Номера строк, затронутых выделениями (без дубликатов, по возрастанию).
    fn selected_lines(&mut self, text: &mut String) -> Vec<usize> {
        let mut v = Vec::new();
        for s in self.sels.clone() {
            let r = s.range();
            let l0 = self.line_of(text, r.start);
            let mut l1 = self.line_of(text, r.end);
            // Выделение, заканчивающееся в начале строки, эту строку не захватывает.
            if l1 > l0 && self.line_range(text, l1).start == r.end {
                l1 -= 1;
            }
            v.extend(l0..=l1);
        }
        v.sort_unstable();
        v.dedup();
        v
    }

    /// Пересчитать курсоры с учётом списка правок (для операций над строками).
    fn shift_sels(&self, edits: &[(Range<usize>, String)]) -> Vec<Sel> {
        let map = |p: usize| -> usize {
            let mut d: isize = 0;
            for (r, s) in edits {
                if r.is_empty() {
                    // Вставка в позиции курсора или раньше сдвигает его вправо.
                    if r.start <= p {
                        d += s.len() as isize;
                    }
                } else if r.end <= p {
                    d += s.len() as isize - (r.end - r.start) as isize;
                } else if r.start < p {
                    // Курсор внутри удалённого куска — к его началу.
                    d += r.start as isize - p as isize;
                }
            }
            (p as isize + d).max(0) as usize
        };
        self.sels.iter().map(|s| Sel::new(map(s.anchor), map(s.head))).collect()
    }

    /// Ctrl+D: дублировать строку (или выделение).
    pub fn duplicate(&mut self, text: &mut String) {
        if self.sels.iter().all(|s| s.is_empty()) {
            let lines = self.selected_lines(text);
            let mut edits = Vec::new();
            for &l in &lines {
                let r = self.line_range(text, l);
                edits.push((r.end..r.end, format!("\n{}", &text[r.clone()])));
            }
            // Курсоры переходят на копии строк в той же колонке.
            let mut after = Vec::new();
            for s in self.sels.clone() {
                let l = self.line_of(text, s.head);
                let r = self.line_range(text, l);
                let col_b = s.head - r.start;
                let before: usize = edits.iter().filter(|(er, _)| er.start < r.end).map(|(_, ins)| ins.len()).sum();
                after.push(Sel::caret(r.end + before + 1 + col_b));
            }
            self.apply(text, edits, after, Group::Other);
        } else {
            self.replace_each(text, Group::Other, |_, sel, selected| {
                let r = sel.range();
                (r.end..r.end, selected.to_string(), selected.len(), selected.len())
            });
        }
    }

    /// Ctrl+Y: удалить строку.
    pub fn delete_lines(&mut self, text: &mut String) {
        let lines = self.selected_lines(text);
        let mut edits: Vec<(Range<usize>, String)> = Vec::new();
        for &l in &lines {
            let r = self.line_range(text, l);
            let range = if r.end < text.len() { r.start..r.end + 1 } else if r.start > 0 { r.start - 1..r.end } else { r };
            if edits.last().is_some_and(|(p, _)| p.end > range.start) {
                continue;
            }
            edits.push((range, String::new()));
        }
        let first = edits.first().map(|e| e.0.start).unwrap_or(0);
        self.apply(text, edits, vec![Sel::caret(first)], Group::Other);
        let p = first.min(text.len());
        self.set_cursor(p);
    }

    /// Alt+Shift+↑/↓: переместить строки.
    pub fn move_lines(&mut self, text: &mut String, up: bool) {
        let lines = self.selected_lines(text);
        let (Some(&l0), Some(&l1)) = (lines.first(), lines.last()) else { return };
        let total = self.line_count(text);
        if (up && l0 == 0) || (!up && l1 + 1 >= total) {
            return;
        }
        let block = self.line_range(text, l0).start..self.line_range(text, l1).end;
        let other_line = if up { l0 - 1 } else { l1 + 1 };
        let other = self.line_range(text, other_line);
        let block_text = text[block.clone()].to_string();
        let other_text = text[other.clone()].to_string();
        let (range, new) = if up {
            (other.start..block.end, format!("{block_text}\n{other_text}"))
        } else {
            (block.start..other.end, format!("{other_text}\n{block_text}"))
        };
        let shift: isize = if up { -(other_text.len() as isize + 1) } else { other_text.len() as isize + 1 };
        let after: Vec<Sel> = self.sels.iter().map(|s| Sel::new((s.anchor as isize + shift) as usize, (s.head as isize + shift) as usize)).collect();
        self.apply(text, vec![(range, new)], after, Group::Other);
    }

    /// Ctrl+/: закомментировать/раскомментировать строки `//`.
    pub fn toggle_line_comment(&mut self, text: &mut String) {
        let lines = self.selected_lines(text);
        let ranges: Vec<Range<usize>> = lines.iter().map(|&l| self.line_range(text, l)).collect();
        let non_empty: Vec<&Range<usize>> = ranges.iter().filter(|r| !text[(*r).clone()].trim().is_empty()).collect();
        if non_empty.is_empty() {
            return;
        }
        let all_commented = non_empty.iter().all(|r| text[(*r).clone()].trim_start().starts_with("//"));
        let mut edits = Vec::new();
        if all_commented {
            for r in non_empty {
                let s = &text[r.clone()];
                let at = r.start + (s.len() - s.trim_start().len());
                let len = if text[at..].starts_with("// ") { 3 } else { 2 };
                edits.push((at..at + len, String::new()));
            }
        } else {
            let indent = non_empty.iter().map(|r| text[(*r).clone()].len() - text[(*r).clone()].trim_start().len()).min().unwrap_or(0);
            for r in non_empty {
                edits.push((r.start + indent..r.start + indent, "// ".to_string()));
            }
        }
        let after = self.shift_sels(&edits);
        self.apply(text, edits, after, Group::Other);
        // Как в IntelliJ: после Ctrl+/ без выделения курсор уходит на следующую строку.
        if lines.len() == 1 && self.sels.len() == 1 && self.sels[0].is_empty() {
            self.move_vertical(text, 1, false);
        }
    }

    /// Ctrl+Shift+/: обернуть выделение в `/* */` или снять обёртку.
    pub fn toggle_block_comment(&mut self, text: &mut String) {
        self.replace_each(text, Group::Other, |_, sel, selected| {
            let r = sel.range();
            if selected.starts_with("/*") && selected.ends_with("*/") && selected.len() >= 4 {
                let inner = selected[2..selected.len() - 2].to_string();
                let n = inner.len();
                (r, inner, n, n)
            } else {
                let s = format!("/*{selected}*/");
                let n = s.len();
                (r, s, n, if selected.is_empty() { 0 } else { n })
            }
        });
        if self.sels.iter().all(|s| s.is_empty()) {
            // Курсор между /* и */.
            let ps: Vec<usize> = self.sels.iter().map(|s| s.head.saturating_sub(2)).collect();
            self.sels = ps.into_iter().map(Sel::caret).collect();
        }
    }

    /// Заменить диапазон (для автодополнения и т.п.), курсор — в позицию `caret` внутри вставки.
    pub fn replace_range(&mut self, text: &mut String, r: Range<usize>, s: &str, caret: usize) {
        let head = r.start + caret.min(s.len());
        self.sels = vec![Sel::caret(r.start)];
        self.primary = 0;
        self.apply(text, vec![(r, s.to_string())], vec![Sel::caret(head)], Group::Other);
    }

    /// Заменить все диапазоны одной правкой (Replace All).
    pub fn replace_ranges(&mut self, text: &mut String, ranges: &[(Range<usize>, String)]) {
        if ranges.is_empty() {
            return;
        }
        let mut delta: isize = 0;
        let mut after = Vec::new();
        let mut sorted = ranges.to_vec();
        sorted.sort_by_key(|r| r.0.start);
        for (r, s) in &sorted {
            let start = (r.start as isize + delta) as usize;
            after.push(Sel::caret(start + s.len()));
            delta += s.len() as isize - (r.end - r.start) as isize;
        }
        let last = *after.last().unwrap();
        self.apply(text, sorted, vec![last], Group::Other);
    }

    pub fn undo(&mut self, text: &mut String) -> bool {
        let Some(c) = self.undo.pop() else { return false };
        for e in c.edits.iter().rev() {
            text.replace_range(e.pos..e.pos + e.inserted.len(), &e.removed);
        }
        self.version += 1;
        self.sels = c.before.clone();
        self.goal = vec![None; self.sels.len()];
        self.normalize();
        self.redo.push(c);
        self.break_group = true;
        true
    }

    pub fn redo(&mut self, text: &mut String) -> bool {
        let Some(c) = self.redo.pop() else { return false };
        for e in &c.edits {
            text.replace_range(e.pos..e.pos + e.removed.len(), &e.inserted);
        }
        self.version += 1;
        self.sels = c.after.clone();
        self.goal = vec![None; self.sels.len()];
        self.normalize();
        self.undo.push(c);
        self.break_group = true;
        true
    }

    /// Текст выделений для копирования (несколько курсоров — построчно). Без выделения — вся строка.
    pub fn copy_text(&mut self, text: &mut String) -> (String, bool) {
        if self.sels.iter().all(|s| s.is_empty()) {
            let lines = self.selected_lines(text);
            let s: Vec<String> = lines.iter().map(|&l| text[self.line_range(text, l)].to_string()).collect();
            return (s.join("\n") + "\n", true);
        }
        let parts: Vec<&str> = self.sels.iter().map(|s| &text[s.range()]).collect();
        (parts.join("\n"), false)
    }

    /// Ctrl+X: вырезать (без выделения — всю строку, как в IntelliJ).
    pub fn cut(&mut self, text: &mut String) -> String {
        let (s, whole_line) = self.copy_text(text);
        if whole_line {
            self.delete_lines(text);
        } else {
            self.replace_each(text, Group::Other, |_, sel, _| (sel.range(), String::new(), 0, 0));
        }
        s
    }

    /// Ctrl+V: вставить. Если строк в буфере столько же, сколько курсоров, — по строке на курсор.
    pub fn paste(&mut self, text: &mut String, s: &str) {
        let s = s.replace("\r\n", "\n");
        let parts: Vec<&str> = s.split('\n').collect();
        if self.sels.len() > 1 && parts.len() == self.sels.len() {
            let mut sorted: Vec<(usize, Sel)> = self.sels.iter().copied().enumerate().collect();
            sorted.sort_by_key(|(_, s)| s.range().start);
            let order: Vec<usize> = sorted.iter().map(|(i, _)| *i).collect();
            let parts_sorted: Vec<String> = order.iter().map(|&i| parts[i.min(parts.len() - 1)].to_string()).collect();
            let starts: Vec<usize> = sorted.iter().map(|(_, s)| s.range().start).collect();
            self.replace_each(text, Group::Other, |_, sel, _| {
                let idx = starts.iter().position(|&p| p == sel.range().start).unwrap_or(0);
                let p = parts_sorted[idx].clone();
                let n = p.len();
                (sel.range(), p, n, 0)
            });
        } else {
            self.replace_each(text, Group::Other, |_, sel, _| (sel.range(), s.clone(), s.len(), 0));
        }
    }
}

fn pair_of(c: char) -> Option<char> {
    match c {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '"' => Some('"'),
        '\'' => Some('\''),
        _ => None,
    }
}

/// Граница слова слева (Ctrl+←): пропускаем пробелы, затем слово или серию знаков.
/// Работает в пределах строки; в начале строки переходит в конец предыдущей.
pub fn word_left(t: &str, p: usize) -> usize {
    let ls = t[..p].rfind('\n').map(|x| x + 1).unwrap_or(0);
    if p == ls {
        return p.saturating_sub(1);
    }
    let chars: Vec<(usize, char)> = t[ls..p].char_indices().collect();
    let mut i = chars.len();
    while i > 0 && chars[i - 1].1.is_whitespace() {
        i -= 1;
    }
    if i > 0 {
        let w = is_word(chars[i - 1].1);
        while i > 0 && !chars[i - 1].1.is_whitespace() && is_word(chars[i - 1].1) == w {
            i -= 1;
        }
    }
    ls + chars.get(i).map(|c| c.0).unwrap_or(0)
}

/// Граница слова справа (Ctrl+→): пробелы, затем конец слова или серии знаков.
pub fn word_right(t: &str, p: usize) -> usize {
    let le = t[p..].find('\n').map(|x| p + x).unwrap_or(t.len());
    if p == le {
        return next_boundary(t, p);
    }
    let s = &t[p..le];
    let mut it = s.char_indices().peekable();
    let mut end = 0;
    while let Some(&(j, c)) = it.peek() {
        if !c.is_whitespace() {
            break;
        }
        end = j + c.len_utf8();
        it.next();
    }
    if let Some(&(_, c0)) = it.peek() {
        let w = is_word(c0);
        while let Some(&(j, c)) = it.peek() {
            if c.is_whitespace() || is_word(c) != w {
                break;
            }
            end = j + c.len_utf8();
            it.next();
        }
    }
    p + end
}

/// Слово под позицией (для двойного клика, Alt+J, Ctrl+W).
pub fn word_range(t: &str, p: usize) -> Range<usize> {
    let p = crate::floor_char_boundary(t, p.min(t.len()));
    let start = t[..p].char_indices().rev().take_while(|(_, c)| is_word(*c)).last().map(|(i, _)| i).unwrap_or(p);
    let end = t[p..].char_indices().find(|(_, c)| !is_word(*c)).map(|(i, _)| p + i).unwrap_or(t.len());
    if start == end && end < t.len() {
        // Не слово — выделяем один символ.
        return p..next_boundary(t, p);
    }
    start..end
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(text: &str, cur: usize) -> (String, EditState) {
        let mut s = EditState::default();
        s.set_cursor(cur);
        (text.to_string(), s)
    }

    #[test]
    fn typing_and_undo_grouping() {
        let (mut t, mut s) = st("", 0);
        for c in "hello".chars() {
            s.type_text(&mut t, &c.to_string());
        }
        assert_eq!(t, "hello");
        s.undo(&mut t);
        assert_eq!(t, "", "набор одного слова отменяется одним шагом");
        s.redo(&mut t);
        assert_eq!(t, "hello");
        assert_eq!(s.cursor(), 5);
    }

    #[test]
    fn auto_pairs() {
        let (mut t, mut s) = st("", 0);
        s.type_text(&mut t, "(");
        assert_eq!(t, "()");
        assert_eq!(s.cursor(), 1);
        s.type_text(&mut t, ")");
        assert_eq!(t, "()", "закрывающая перешагивается");
        assert_eq!(s.cursor(), 2);
        let (mut t, mut s) = st("()", 1);
        s.backspace(&mut t, false);
        assert_eq!(t, "", "пустая пара удаляется целиком");
        // Обернуть выделение.
        let (mut t, mut s) = st("abc", 0);
        s.set_selection(0, 3);
        s.type_text(&mut t, "\"");
        assert_eq!(t, "\"abc\"");
    }

    #[test]
    fn newline_indent_between_braces() {
        let (mut t, mut s) = st("void f() {}", 10);
        s.newline(&mut t);
        assert_eq!(t, "void f() {\n    \n}");
        assert_eq!(s.cursor(), 15);
        // Закрывающая `}` в пустой строке сдвигается влево.
        let (mut t, mut s) = st("{\n        ", 10);
        s.type_text(&mut t, "}");
        assert_eq!(t, "{\n    }");
    }

    #[test]
    fn multicursor_typing() {
        let (mut t, mut s) = st("a\nb\nc", 1);
        s.add_cursor(3);
        s.add_cursor(5);
        s.type_text(&mut t, ";");
        assert_eq!(t, "a;\nb;\nc;");
        assert_eq!(s.sels.len(), 3);
        s.undo(&mut t);
        assert_eq!(t, "a\nb\nc");
    }

    #[test]
    fn duplicate_and_delete_line() {
        let (mut t, mut s) = st("one\ntwo", 1);
        s.duplicate(&mut t);
        assert_eq!(t, "one\none\ntwo");
        assert_eq!(s.cursor(), 5);
        s.delete_lines(&mut t);
        assert_eq!(t, "one\ntwo");
    }

    #[test]
    fn move_lines_up_down() {
        let (mut t, mut s) = st("a\nb\nc", 2);
        s.move_lines(&mut t, true);
        assert_eq!(t, "b\na\nc");
        assert_eq!(s.cursor(), 0);
        s.move_lines(&mut t, false);
        s.move_lines(&mut t, false);
        assert_eq!(t, "a\nc\nb");
    }

    #[test]
    fn line_comments() {
        let (mut t, mut s) = st("    int a;\n    int b;", 0);
        s.set_selection(0, t.len());
        s.toggle_line_comment(&mut t);
        assert_eq!(t, "    // int a;\n    // int b;");
        s.toggle_line_comment(&mut t);
        assert_eq!(t, "    int a;\n    int b;");
    }

    #[test]
    fn extend_selection_stages() {
        let src = "f(alpha, beta)";
        let (mut t, mut s) = st(src, 3);
        s.extend_selection(&mut t);
        assert_eq!(&t[s.primary_sel().range()], "alpha");
        s.extend_selection(&mut t);
        assert_eq!(&t[s.primary_sel().range()], "alpha, beta");
        s.extend_selection(&mut t);
        assert_eq!(&t[s.primary_sel().range()], "(alpha, beta)");
        s.shrink_selection();
        assert_eq!(&t[s.primary_sel().range()], "alpha, beta");
    }

    #[test]
    fn next_occurrence() {
        let (t, mut s) = st("foo bar foo foo", 1);
        assert!(s.add_next_occurrence(&t)); // выделить слово
        assert!(s.add_next_occurrence(&t));
        assert!(s.add_next_occurrence(&t));
        assert_eq!(s.sels.len(), 3);
        let mut t2 = t.clone();
        s.type_text(&mut t2, "x");
        assert_eq!(t2, "x bar x x");
    }

    #[test]
    fn word_moves_and_vertical_goal() {
        let t0 = "int value = 42;";
        assert_eq!(word_right(t0, 0), 3);
        assert_eq!(word_right(t0, 3), 9);
        assert_eq!(word_left(t0, 9), 4);
        let (mut t, mut s) = st("abcdef\nab\nabcdef", 5);
        s.move_vertical(&mut t, 1, false);
        assert_eq!(s.cursor(), 9);
        s.move_vertical(&mut t, 1, false);
        assert_eq!(s.cursor(), 15, "целевая колонка сохраняется");
    }

    #[test]
    fn tab_indent_and_unindent() {
        let (mut t, mut s) = st("a\nb", 0);
        s.set_selection(0, 3);
        s.tab(&mut t);
        assert_eq!(t, "    a\n    b");
        s.indent_lines(&mut t, false);
        assert_eq!(t, "a\nb");
        let (mut t, mut s) = st("ab", 1);
        s.tab(&mut t);
        assert_eq!(t, "a   b");
    }

    #[test]
    fn cut_copy_paste() {
        let (mut t, mut s) = st("one\ntwo\n", 1);
        let c = s.cut(&mut t);
        assert_eq!(c, "one\n");
        assert_eq!(t, "two\n");
        let (mut t, mut s) = st("a\nb", 1);
        s.add_cursor(3);
        s.paste(&mut t, "X\nY");
        assert_eq!(t, "aX\nbY");
    }

    #[test]
    fn utf8_safety() {
        let (mut t, mut s) = st("привет", 0);
        s.move_right(&mut t, false, false);
        assert_eq!(s.cursor(), 2);
        s.move_right(&mut t, true, true);
        assert_eq!(s.cursor(), t.len());
        s.backspace(&mut t, false);
        assert_eq!(t, "п");
    }
}
