//! Редактор кода. Собственный виджет вместо `egui::TextEdit`:
//! * рисуются **только видимые строки** — файл на 50 000 строк стоит столько же, сколько на 50;
//! * мультикурсор, отмена/повтор, команды IntelliJ — в `ferrite_core::buffer`;
//! * поиск/замена (Ctrl+F / Ctrl+R) с регулярными выражениями;
//! * подсветка по цветовой схеме IntelliJ, радужные скобки и отступы, ошибки, миникарта.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::{
    self, text::CCursor, text::LayoutJob, Color32, CursorIcon, FontId, Galley, Key, Modifiers, Pos2, Rect, Sense, Stroke, TextFormat, Vec2,
};
use ferrite_core::buffer::EditState;
use ferrite_core::check::{check_syntax, Diagnostic, Severity};
use ferrite_core::completion::{self, Item, ItemKind};
use ferrite_core::find::{self, FindOpts};
use ferrite_core::lexer::{tokenize, TokenKind};
use ferrite_core::outline::{outline, Outline};
use ferrite_core::{byte_to_char, char_to_byte};

use crate::theme;

/// Файлы больше этого размера открываются без подсветки/анализа.
pub const LARGE_FILE: usize = 8 * 1024 * 1024;
/// Для файлов больше этого размера не считаем автодополнение/вхождения по каждому символу.
const COMPLETION_LIMIT: usize = 1024 * 1024;

/// Стиль участка текста (токена) — считается один раз на версию текста.
#[derive(Clone, Copy)]
struct Span {
    start: u32,
    end: u32,
    color: Color32,
    italic: bool,
}

struct Completion {
    start_byte: usize,
    items: Vec<Item>,
    selected: usize,
}

/// Панель поиска/замены.
struct FindBar {
    query: String,
    replace: String,
    opts: FindOpts,
    show_replace: bool,
    matches: Vec<Range<usize>>,
    current: Option<usize>,
    error: Option<String>,
    key: Option<(u64, String, FindOpts)>,
    focus: bool,
}

pub struct Tab {
    pub path: PathBuf,
    pub title: String,
    pub text: String,
    pub dirty: bool,
    pub id: egui::Id,
    pub outline: Outline,
    pub is_java: bool,
    pub large: bool,
    /// Позиция основного курсора в символах (для навигации/структуры).
    pub cursor: usize,
    pub line_col: (usize, usize),
    pub ed: EditState,
    outline_stale_since: Option<f64>,
    jump: Option<usize>,
    completion: Option<Completion>,
    /// Номер версии текста: растёт при каждом изменении (для отбрасывания устаревших проверок).
    pub version: u64,
    pub syntax_diags: Vec<Diagnostic>,
    pub javac_diags: Vec<Diagnostic>,
    pub javac_version: Option<u64>,
    pub check_due: Option<f64>,
    /// Запрос запуска из значка в gutter (FQN главного класса).
    pub run_request: Option<String>,
    /// Ctrl+клик — перейти к определению (обрабатывает окно IDE).
    pub goto_request: bool,
    spans: Option<(u64, Vec<Span>)>,
    indents: Option<(u64, Vec<u16>)>,
    bracket_pair: Option<(usize, usize)>,
    bracket_key: Option<(usize, u64)>,
    under: Vec<Range<usize>>,
    under_key: Option<(usize, u64)>,
    flash_born: Option<f64>,
    caret_moved: f64,
    minimap: Option<(u64, egui::epaint::Mesh)>,
    scroll_y: f32,
    pending_scroll: Option<f32>,
    h_scroll: f32,
    ensure_visible: bool,
    max_cols: Option<(u64, usize)>,
    find: Option<FindBar>,
    drag_anchor: Option<usize>,
}

impl Tab {
    pub fn open(path: PathBuf) -> std::io::Result<Tab> {
        let bytes = std::fs::read(&path)?;
        let text = String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
        // Нормализуем CRLF → LF при открытии (при сохранении пишем LF).
        let text = if text.contains('\r') { text.replace("\r\n", "\n") } else { text };
        let is_java = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("java"));
        let large = text.len() > LARGE_FILE;
        let outline = if is_java && !large { outline(&text) } else { Outline::default() };
        let syntax_diags = if is_java && !large { check_syntax(&text) } else { Vec::new() };
        let title = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        Ok(Tab {
            id: egui::Id::new(("editor", &path)),
            path,
            title,
            text,
            dirty: false,
            outline,
            is_java,
            large,
            cursor: 0,
            line_col: (1, 1),
            ed: EditState::default(),
            outline_stale_since: None,
            jump: None,
            completion: None,
            version: 0,
            syntax_diags,
            javac_diags: Vec::new(),
            javac_version: None,
            check_due: (is_java && !large).then_some(f64::NEG_INFINITY),
            run_request: None,
            goto_request: false,
            spans: None,
            indents: None,
            bracket_pair: None,
            bracket_key: None,
            under: Vec::new(),
            under_key: None,
            flash_born: None,
            caret_moved: 0.0,
            minimap: None,
            scroll_y: 0.0,
            pending_scroll: None,
            h_scroll: 0.0,
            ensure_visible: false,
            max_cols: None,
            find: None,
            drag_anchor: None,
        })
    }

    /// Все проблемы файла: ошибки javac + синтаксические (без дублей на одной строке), по позиции.
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        let len = self.text.len();
        let line = |b: usize| ferrite_core::line_of_byte(&self.text, b.min(len));
        let javac_lines: Vec<usize> = self.javac_diags.iter().map(|d| line(d.start)).collect();
        let mut all: Vec<Diagnostic> = self.javac_diags.clone();
        all.extend(self.syntax_diags.iter().filter(|d| !javac_lines.contains(&line(d.start))).cloned());
        for d in &mut all {
            d.start = ferrite_core::floor_char_boundary(&self.text, d.start.min(len));
            d.end = ferrite_core::floor_char_boundary(&self.text, d.end.clamp(d.start, len));
        }
        all.sort_by_key(|d| (d.start, d.severity));
        all.truncate(300);
        all
    }

    pub fn problem_counts(&self) -> (usize, usize) {
        let d = self.diagnostics();
        let e = d.iter().filter(|d| d.severity == Severity::Error).count();
        (e, d.len() - e)
    }

    /// Перейти к следующей/предыдущей проблеме относительно курсора (F2 / Shift+F2).
    pub fn goto_problem(&mut self, forward: bool) -> Option<String> {
        let d = self.diagnostics();
        if d.is_empty() {
            return None;
        }
        let cur = self.ed.cursor();
        let pick = if forward { d.iter().find(|x| x.start > cur).or(d.first()) } else { d.iter().rev().find(|x| x.start < cur).or(d.last()) }?;
        self.jump = Some(byte_to_char(&self.text, pick.start));
        Some(pick.message.lines().next().unwrap_or("").to_string())
    }

    /// Сдвиг позиций старых ошибок javac после правки, чтобы подчёркивания "ехали" вместе с текстом.
    fn shift_diags(&mut self, at: usize, delta: isize) {
        for d in &mut self.javac_diags {
            if d.start >= at {
                d.start = (d.start as isize + delta).max(at as isize) as usize;
                d.end = (d.end as isize + delta).max(d.start as isize) as usize;
            } else if d.end > at {
                d.end = (d.end as isize + delta).max(d.start as isize) as usize;
            }
        }
    }

    pub fn save(&mut self) -> std::io::Result<()> {
        std::fs::write(&self.path, &self.text)?;
        self.dirty = false;
        Ok(())
    }

    /// Переместить курсор (символьный индекс) и прокрутить к нему.
    pub fn jump_to_char(&mut self, ch: usize) {
        self.jump = Some(ch);
    }

    pub fn jump_to_line(&mut self, line0: usize) {
        let b = ferrite_core::line_start_byte(&self.text, line0);
        self.jump = Some(byte_to_char(&self.text, b));
    }

    pub fn word_at_cursor(&self) -> Option<String> {
        let r = ferrite_core::buffer::word_range(&self.text, self.ed.cursor());
        let w = &self.text[r];
        (!w.is_empty() && w.chars().all(|c| c == '_' || c == '$' || c.is_alphanumeric())).then(|| w.to_string())
    }

    /// Открыть панель поиска (Ctrl+F) или поиска с заменой (Ctrl+R).
    pub fn open_find(&mut self, replace: bool) {
        let sel = self.ed.primary_sel();
        let selected = &self.text[sel.range()];
        let seed = (!selected.is_empty() && !selected.contains('\n')).then(|| selected.to_string());
        match &mut self.find {
            Some(f) => {
                f.show_replace |= replace;
                f.focus = true;
                if let Some(s) = seed {
                    f.query = s;
                }
            }
            None => {
                self.find = Some(FindBar {
                    query: seed.unwrap_or_default(),
                    replace: String::new(),
                    opts: FindOpts::default(),
                    show_replace: replace,
                    matches: Vec::new(),
                    current: None,
                    error: None,
                    key: None,
                    focus: true,
                });
            }
        }
    }

    // ------------------------------------------------------------------
    // Отрисовка
    // ------------------------------------------------------------------

    pub fn ui(&mut self, ui: &mut egui::Ui, font: &FontId, _dark: bool) {
        let ctx = ui.ctx().clone();
        let th = theme::current();
        let now = ctx.input(|i| i.time);

        // Отложенный пересчёт структуры файла и синтаксических ошибок (debounce 300 мс).
        if let Some(t) = self.outline_stale_since {
            if now - t > 0.3 {
                self.outline = outline(&self.text);
                self.syntax_diags = check_syntax(&self.text);
                self.outline_stale_since = None;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(320));
            }
        }
        if let Some(ch) = self.jump.take() {
            let b = char_to_byte(&self.text, ch);
            self.ed.set_cursor(b);
            ctx.memory_mut(|m| m.request_focus(self.id));
            self.ensure_visible = true;
            self.flash_born = Some(now);
        }

        // Панель поиска/замены над текстом.
        if self.find.is_some() {
            self.find_bar(ui, &th);
        }

        // Клавиши всплывающего окна дополнения перехватываем первыми.
        let mut accept = false;
        if let Some(c) = self.completion.as_mut() {
            ctx.input_mut(|i| {
                let n = c.items.len();
                if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                    c.selected = (c.selected + 1) % n;
                }
                if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                    c.selected = (c.selected + n - 1) % n;
                }
                if i.consume_key(Modifiers::NONE, Key::Enter) || i.consume_key(Modifiers::NONE, Key::Tab) {
                    accept = true;
                }
                if i.consume_key(Modifiers::NONE, Key::Escape) {
                    c.items.clear();
                }
            });
            if c.items.is_empty() {
                self.completion = None;
            }
        }
        if accept {
            self.accept_completion(now);
        }

        // Метрики.
        let row_font_h = ui.fonts(|f| f.row_height(font));
        // Межстрочный интервал как в IntelliJ (JetBrains Mono 13 px → 22 px на строку).
        let row_h = (row_font_h * 1.28).round();
        let cw = ui.fonts(|f| f.glyph_width(font, ' ')).max(1.0);
        let lines = self.ed.line_count(&self.text);
        let digits = lines.to_string().len().max(2) as f32;
        // Номера строк, значки запуска, тонкий разделитель — код начинается как в IntelliJ (~67 px).
        let gutter_w = 12.0 + digits * cw + 40.0;
        // Номера строк у IntelliJ на 1 px мельче шрифта кода.
        let num_font = egui::FontId::new((font.size - 1.0).max(8.0), font.family.clone());

        // Ввод с клавиатуры (если редактор в фокусе).
        let focused = ctx.memory(|m| m.has_focus(self.id));
        if focused {
            ctx.memory_mut(|m| {
                m.set_focus_lock_filter(self.id, egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true })
            });
            let force_complete = ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Space));
            let view_lines = ((ui.available_height() / row_h) as isize - 2).max(1);
            self.handle_keys(&ctx, now, view_lines);
            if force_complete {
                self.update_completion(true);
            }
        }

        // Подготовка данных для отрисовки (кэши по версии текста).
        let diags = if self.is_java { self.diagnostics() } else { Vec::new() };
        self.prepare(&th, &diags);
        if self.ed.cursor() != char_to_byte(&self.text, self.cursor) || self.version != self.ed.version {
            self.sync_cursor_info(now);
        }

        let flash = self.flash_born.map(|t| (now - t) as f32).filter(|a| *a < 0.9);
        if flash.is_some() {
            ctx.request_repaint();
        }

        // Прокрутка: вертикальная — через ScrollArea, горизонтальная — своя (номера строк не уезжают).
        let mut sa = egui::ScrollArea::vertical().id_salt(self.id).auto_shrink([false, false]);
        if let Some(off) = self.pending_scroll.take() {
            sa = sa.vertical_scroll_offset(off.max(0.0));
        }
        let content_h = lines as f32 * row_h + ui.available_height() * 0.5;
        let mut hovered_diag: Option<Diagnostic> = None;
        let mut caret_screen: Option<Rect> = None;
        let mut text_area = Rect::NOTHING;
        let mut click: Option<(Pos2, egui::Response)> = None;
        let id = self.id;

        let out = sa.show_viewport(ui, |ui, viewport| {
            ui.set_height(content_h);
            ui.set_width(ui.available_width());
            let origin = ui.min_rect().min; // экранные координаты начала содержимого
            let full = Rect::from_min_size(Pos2::new(origin.x, origin.y + viewport.min.y), viewport.size());
            let text_left = full.left() + gutter_w;
            text_area = Rect::from_min_max(Pos2::new(text_left, full.top()), full.max);
            let resp = ui.interact(full, id, Sense::click_and_drag());
            let first = (viewport.min.y / row_h).floor().max(0.0) as usize;
            let last = ((viewport.max.y / row_h).ceil() as usize + 1).min(lines);
            let painter = ui.painter_at(full);
            let text_painter = ui.painter_at(text_area);
            let text_x = text_left - self.h_scroll;
            let primary = self.ed.primary_sel();
            let primary_line = self.ed.line_of(&self.text, primary.head);
            let sels = self.ed.sels.clone();
            let spans = self.spans.as_ref().map(|s| s.1.as_slice()).unwrap_or(&[]);
            let rainbow = th.rainbow();
            let rainbow_on = theme::rainbow_enabled();
            let search_bg = th.attr("SEARCH_RESULT_ATTRIBUTES").bg.unwrap_or(Color32::from_rgb(0x2D, 0x54, 0x3F));
            let hover = ctx.input(|i| i.pointer.hover_pos());
            let mut galleys: Vec<(usize, usize, Arc<Galley>, f32)> = Vec::with_capacity(last.saturating_sub(first));

            for line in first..last {
                let lr = self.ed.line_range(&self.text, line);
                let y = origin.y + line as f32 * row_h;
                let row = Rect::from_min_max(Pos2::new(text_area.left(), y), Pos2::new(text_area.right(), y + row_h));
                let job = line_job(&self.text, lr.clone(), spans, font, th.text);
                let galley = ui.fonts(|f| f.layout_job(job));
                let gy = y + (row_h - galley.size().y) / 2.0;
                let x_of = |pos: usize| -> f32 {
                    let col = self.text[lr.start..pos.clamp(lr.start, lr.end)].chars().count();
                    text_x + galley.pos_from_cursor(&galley.from_ccursor(CCursor::new(col))).min.x
                };
                // Фон строки с курсором и вспышка после перехода.
                if line == primary_line && primary.is_empty() {
                    // Как в IntelliJ: подсвечивается вся строка, включая номер.
                    painter.rect_filled(Rect::from_min_max(Pos2::new(full.left(), y), Pos2::new(full.right(), y + row_h)), 0.0_f32, th.caret_row);
                    if let Some(age) = flash {
                        let k = 1.0 - crate::fx::ease_out(age / 0.9);
                        crate::fx::gradient_rect(&text_painter, row, 3.0, th.accent.gamma_multiply(0.45 * k), th.accent2.gamma_multiply(0.05 * k), 0.0);
                    }
                }
                let paint_range = |r: &Range<usize>, color: Color32, round: f32| {
                    if r.end < lr.start || r.start > lr.end || (r.end == lr.start && r.start < r.end) {
                        return;
                    }
                    let a = x_of(r.start.max(lr.start));
                    let mut b = x_of(r.end.min(lr.end));
                    if r.end > lr.end {
                        b += cw * 0.6; // выделение захватывает перевод строки
                    }
                    if b > a {
                        text_painter.rect_filled(Rect::from_min_max(Pos2::new(a, y + 1.0), Pos2::new(b, y + row_h - 1.0)), round, color);
                    }
                };
                // Совпадения поиска.
                if let Some(fb) = &self.find {
                    let i0 = fb.matches.partition_point(|m| m.end <= lr.start);
                    for (k, m) in fb.matches[i0..].iter().enumerate() {
                        if m.start > lr.end {
                            break;
                        }
                        let current = fb.current == Some(i0 + k);
                        paint_range(m, if current { th.accent.gamma_multiply(0.55) } else { search_bg }, 2.0);
                    }
                }
                // Вхождения слова под курсором.
                let u0 = self.under.partition_point(|m| m.end <= lr.start);
                for m in self.under[u0..].iter().take_while(|m| m.start <= lr.end) {
                    paint_range(m, th.under_caret_bg, 2.0);
                }
                // Выделения.
                for s in &sels {
                    if !s.is_empty() {
                        paint_range(&s.range(), th.selection, 2.0);
                    }
                }
                // Текст.
                text_painter.galley(Pos2::new(text_x, gy), galley.clone(), th.text);
                // Радужные направляющие отступов.
                if let Some((_, ind)) = &self.indents {
                    let lvl = (ind.get(line).copied().unwrap_or(0) / 4).min(16) as usize;
                    for k in 1..=lvl {
                        let x = text_x + ((k - 1) * 4) as f32 * cw + 0.5;
                        let c = if rainbow_on { rainbow[(k - 1) % rainbow.len()].gamma_multiply(if th.dark { 0.30 } else { 0.40 }) } else { th.indent_guide };
                        text_painter.line_segment([Pos2::new(x, y), Pos2::new(x, y + row_h)], Stroke::new(1.0_f32, c));
                    }
                }
                // Парная скобка.
                if let Some((a, b)) = self.bracket_pair {
                    for off in [a, b] {
                        if off >= lr.start && off < lr.end {
                            let r = Rect::from_min_max(Pos2::new(x_of(off), y + 1.0), Pos2::new(x_of(off + 1).max(x_of(off) + cw), y + row_h - 1.0));
                            text_painter.rect_filled(r, 3.0_f32, th.accent.gamma_multiply(0.18));
                            text_painter.rect_stroke(r, 3.0_f32, Stroke::new(1.0_f32, th.accent.gamma_multiply(0.75)));
                        }
                    }
                }
                // Ошибки: волнистое подчёркивание + подсказка при наведении.
                for d in diags.iter().filter(|d| d.start >= lr.start && d.start <= lr.end) {
                    let color = if d.severity == Severity::Error { th.error } else { th.warning };
                    let a = x_of(d.start);
                    let b = if d.end > d.start { x_of(d.end.min(lr.end)) } else { a + cw };
                    let b = b.max(a + cw * 0.8);
                    let wy = y + row_h - 3.0;
                    let mut pts = Vec::new();
                    let mut x = a;
                    let mut up = true;
                    while x <= b {
                        pts.push(Pos2::new(x, if up { wy - 1.5 } else { wy + 1.0 }));
                        x += 2.5;
                        up = !up;
                    }
                    if pts.len() >= 2 {
                        text_painter.add(egui::Shape::line(pts, Stroke::new(1.0_f32, color)));
                    }
                    if hover.is_some_and(|p| Rect::from_min_max(Pos2::new(a, y), Pos2::new(b, y + row_h)).contains(p)) {
                        hovered_diag = Some(d.clone());
                    }
                }
                // Курсоры (основной рисуется ниже плавно).
                for (i, s) in sels.iter().enumerate() {
                    let on_line = s.head >= lr.start && s.head <= lr.end && self.ed.line_of(&self.text, s.head) == line;
                    if !on_line {
                        continue;
                    }
                    let x = x_of(s.head);
                    let r = Rect::from_min_size(Pos2::new(x - 1.0, y + 2.0), Vec2::new(2.0, row_h - 4.0));
                    if i == self.ed.primary {
                        caret_screen = Some(r);
                    } else if focused {
                        text_painter.rect_filled(r, 1.0_f32, th.caret.gamma_multiply(0.8));
                    }
                }
                // Номер строки.
                let num_color = if line == primary_line { th.gutter_caret_fg } else { th.gutter_fg };
                painter.text(
                    Pos2::new(full.left() + 12.0 + digits * cw, y + row_h / 2.0),
                    egui::Align2::RIGHT_CENTER,
                    (line + 1).to_string(),
                    num_font.clone(),
                    num_color,
                );
                galleys.push((line, lr.start, galley, gy));
            }

            // Тонкий разделитель между номерами строк и кодом (как в IntelliJ).
            painter.line_segment([Pos2::new(text_left - 4.5, full.top()), Pos2::new(text_left - 4.5, full.bottom())], Stroke::new(1.0_f32, th.indent_guide));

            // Значки запуска в gutter (у главного класса и метода main).
            if self.outline.has_main {
                if let Some(fqn) = self.outline.main_type_fqn() {
                    let short = fqn.rsplit('.').next().unwrap_or(&fqn).to_string();
                    let marks: Vec<(usize, String)> = self
                        .outline
                        .symbols
                        .iter()
                        .filter(|s| (s.kind.is_type() && s.depth == 0) || (s.name == "main" && s.kind == ferrite_core::outline::SymbolKind::Method))
                        .map(|s| (s.offset, if s.kind.is_type() { format!("Run '{short}'") } else { format!("Run '{short}.main()'") }))
                        .collect();
                    for (off, tip) in marks {
                        let line = self.ed.line_of(&self.text, off);
                        if line < first || line >= last {
                            continue;
                        }
                        let y = origin.y + line as f32 * row_h;
                        let r = Rect::from_min_size(Pos2::new(full.left() + 16.0 + digits * cw, y + (row_h - 16.0) / 2.0), Vec2::splat(16.0));
                        let mresp = ui.interact(r.expand(2.0), id.with(("run-mark", off)), Sense::click());
                        if mresp.hovered() {
                            painter.rect_filled(r.expand(2.0), 4.0_f32, th.hover_bg);
                        }
                        crate::icons::paint(ui, "gutter_run", r, 16.0);
                        if mresp.on_hover_text(tip).clicked() {
                            self.run_request = Some(fqn.clone());
                        }
                    }
                }
            }

            // Плавный курсор: скользит к новой позиции, мигает в покое.
            if focused {
                if let Some(r) = caret_screen {
                    let x = crate::fx::smooth(&ctx, id.with("caret-x"), r.min.x, 0.07);
                    let y = crate::fx::smooth(&ctx, id.with("caret-y"), r.min.y, 0.07);
                    let moving = (x - r.min.x).abs() > 0.5 || (y - r.min.y).abs() > 0.5;
                    let phase = ((now - self.caret_moved).max(0.0) % 1.0) as f32;
                    if moving || phase < 0.55 {
                        text_painter.rect_filled(Rect::from_min_size(Pos2::new(x, y), r.size()), 1.0_f32, th.caret);
                    }
                    if !moving {
                        let next = if phase < 0.55 { 0.55 - phase } else { 1.0 - phase };
                        ctx.request_repaint_after(std::time::Duration::from_secs_f32(next.max(0.016)));
                    }
                }
            }

            if resp.hovered() && hover.is_some_and(|p| p.x >= text_left) {
                ctx.set_cursor_icon(CursorIcon::Text);
            }
            // Горизонтальная прокрутка колесом (Shift+колесо / тачпад).
            if resp.hovered() {
                let d = ctx.input(|i| i.smooth_scroll_delta.x);
                if d != 0.0 {
                    self.h_scroll = (self.h_scroll - d).max(0.0);
                }
            }
            if let Some(p) = ctx.input(|i| i.pointer.interact_pos()) {
                click = Some((p, resp.clone()));
            }
            // Сохраняем видимые строки для попадания мышью.
            self.handle_mouse(&ctx, &resp, &galleys, origin, row_h, text_x, text_left, lines, now);
            resp
        });

        // Прокрутка и границы видимой области.
        self.scroll_y = out.state.offset.y;
        let vr = out.inner_rect;
        let _ = click;

        // Ограничение горизонтальной прокрутки по самой длинной строке.
        let max_cols = self.max_line_cols();
        self.h_scroll = self.h_scroll.min((max_cols as f32 * cw - (text_area.width() - 40.0)).max(0.0));

        // Держать основной курсор в поле зрения.
        if self.ensure_visible {
            self.ensure_visible = false;
            let line = self.ed.line_of(&self.text, self.ed.cursor());
            let y = line as f32 * row_h;
            let view_h = vr.height();
            if y < self.scroll_y + row_h {
                self.pending_scroll = Some((y - row_h * 2.0).max(0.0));
            } else if y + row_h > self.scroll_y + view_h - row_h {
                self.pending_scroll = Some(y + row_h * 3.0 - view_h);
            }
            let col = self.ed.col_of(&self.text, self.ed.cursor()) as f32 * cw;
            let tw = text_area.width().max(100.0);
            if col < self.h_scroll {
                self.h_scroll = (col - cw * 4.0).max(0.0);
            } else if col > self.h_scroll + tw - cw * 6.0 {
                self.h_scroll = col - tw + cw * 8.0;
            }
            ctx.request_repaint();
        }

        // Подсказка с текстом ошибки.
        if let Some(d) = hovered_diag {
            egui::show_tooltip_at_pointer(&ctx, ui.layer_id(), self.id.with("diag-tip"), |ui| {
                ui.set_max_width(560.0);
                ui.horizontal_top(|ui| {
                    ui.add(crate::icons::image(if d.severity == Severity::Error { "status_error" } else { "status_warning" }, 16.0));
                    ui.label(egui::RichText::new(&d.message).color(th.tooltip_fg));
                });
            });
        }

        self.paint_minimap_and_stripe(ui, &th, &diags, vr, row_h, lines, now);
        self.paint_completion(&ctx, &th, font, caret_screen);
    }

    /// Пересчёт кэшей (стили, отступы, парные скобки, вхождения) — только при изменениях.
    fn prepare(&mut self, th: &theme::Theme, diags: &[Diagnostic]) {
        let plain = self.large || !self.is_java;
        let fields: Vec<String> =
            self.outline.symbols.iter().filter(|s| s.kind == ferrite_core::outline::SymbolKind::Field).map(|s| s.name.clone()).collect();
        let red: Vec<(usize, usize)> =
            diags.iter().filter(|d| d.message.starts_with("cannot find symbol") && d.end > d.start).map(|d| (d.start, d.end)).collect();
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (self.ed.version, &th.name, th.accent_index, plain, &fields, &red, theme::rainbow_enabled()).hash(&mut h);
            h.finish()
        };
        if self.spans.as_ref().map(|s| s.0) != Some(key) {
            self.spans = Some((key, compute_spans(&self.text, th, plain, &fields, &red)));
        }
        if self.is_java && !self.large && self.indents.as_ref().map(|c| c.0) != Some(self.ed.version) {
            self.indents = Some((self.ed.version, compute_indents(&self.text)));
        }
        let cur = self.ed.cursor();
        let bkey = (cur, self.ed.version);
        if self.bracket_key != Some(bkey) {
            self.bracket_key = Some(bkey);
            self.bracket_pair = if self.is_java && self.text.len() < COMPLETION_LIMIT { find_bracket_pair(&self.text, cur) } else { None };
        }
        if self.under_key != Some(bkey) {
            self.under_key = Some(bkey);
            self.under.clear();
            if self.is_java && self.text.len() < COMPLETION_LIMIT && self.ed.primary_sel().is_empty() {
                if let Some(word) = self.word_at_cursor() {
                    let occ: Vec<Range<usize>> = tokenize(&self.text)
                        .iter()
                        .filter(|t| matches!(t.kind, TokenKind::Identifier | TokenKind::TypeName) && t.text(&self.text) == word)
                        .map(|t| t.start as usize..t.end as usize)
                        .take(2000)
                        .collect();
                    if occ.len() > 1 {
                        self.under = occ;
                    }
                }
            }
        }
        if let Some(fb) = &mut self.find {
            let fkey = (self.ed.version, fb.query.clone(), fb.opts);
            if fb.key.as_ref() != Some(&fkey) {
                match find::find_all(&self.text, &fb.query, fb.opts) {
                    Ok(m) => {
                        fb.current = find::nearest(&m, self.ed.primary_sel().range().start);
                        fb.matches = m;
                        fb.error = None;
                    }
                    Err(e) => {
                        fb.matches.clear();
                        fb.current = None;
                        fb.error = Some(e);
                    }
                }
                fb.key = Some(fkey);
            }
        }
    }

    fn max_line_cols(&mut self) -> usize {
        if let Some((v, n)) = self.max_cols {
            if v == self.ed.version {
                return n;
            }
        }
        let n = self.text.split('\n').map(|l| l.chars().count()).max().unwrap_or(0);
        self.max_cols = Some((self.ed.version, n));
        n
    }

    /// Обновить позицию курсора для строки состояния/навигации; реакция на правки.
    fn sync_cursor_info(&mut self, now: f64) {
        let b = self.ed.cursor().min(self.text.len());
        self.cursor = byte_to_char(&self.text, b);
        let line = self.ed.line_of(&self.text, b);
        let ls = self.ed.line_range(&self.text, line).start;
        self.line_col = (line + 1, self.text[ls..b].chars().count() + 1);
        self.caret_moved = now;
        if self.version != self.ed.version {
            self.version = self.ed.version;
            self.dirty = true;
            if self.is_java && !self.large {
                self.outline_stale_since = Some(now);
                self.check_due = Some(now);
            }
        }
    }

    // ------------------------------------------------------------------
    // Клавиатура и мышь
    // ------------------------------------------------------------------

    fn handle_keys(&mut self, ctx: &egui::Context, now: f64, page: isize) {
        let events = ctx.input(|i| i.events.clone());
        let before_version = self.ed.version;
        let before_cursor = self.ed.cursor();
        let old_len = self.text.len();
        let mut typed: Option<char> = None;
        let mut moved = false;
        let mut find_req: Option<bool> = None;
        let mut f3: Option<bool> = None;
        let t = &mut self.text;
        for e in events {
            match e {
                egui::Event::Text(s) => {
                    if s.chars().any(|c| c.is_control()) {
                        continue;
                    }
                    self.ed.type_text(t, &s);
                    typed = s.chars().last();
                }
                egui::Event::Ime(egui::ImeEvent::Commit(s)) => {
                    self.ed.type_text(t, &s);
                    typed = s.chars().last();
                }
                egui::Event::Copy => {
                    let (s, _) = self.ed.copy_text(t);
                    ctx.output_mut(|o| o.copied_text = s);
                }
                egui::Event::Cut => {
                    let s = self.ed.cut(t);
                    ctx.output_mut(|o| o.copied_text = s);
                }
                egui::Event::Paste(s) => self.ed.paste(t, &s),
                egui::Event::Key { key, pressed: true, modifiers: m, .. } => {
                    let (ctrl, shift, alt) = (m.command, m.shift, m.alt);
                    match key {
                        Key::ArrowLeft => {
                            self.ed.move_left(t, shift, ctrl);
                            moved = true;
                        }
                        Key::ArrowRight => {
                            self.ed.move_right(t, shift, ctrl);
                            moved = true;
                        }
                        Key::ArrowUp if alt && shift => self.ed.move_lines(t, true),
                        Key::ArrowDown if alt && shift => self.ed.move_lines(t, false),
                        Key::ArrowUp if ctrl => self.pending_scroll = Some((self.scroll_y - 20.0).max(0.0)),
                        Key::ArrowDown if ctrl => self.pending_scroll = Some(self.scroll_y + 20.0),
                        Key::ArrowUp => {
                            self.ed.move_vertical(t, -1, shift);
                            moved = true;
                        }
                        Key::ArrowDown => {
                            self.ed.move_vertical(t, 1, shift);
                            moved = true;
                        }
                        Key::PageUp => {
                            self.ed.move_vertical(t, -page, shift);
                            moved = true;
                        }
                        Key::PageDown => {
                            self.ed.move_vertical(t, page, shift);
                            moved = true;
                        }
                        Key::Home if ctrl => {
                            self.ed.move_doc(t, false, shift);
                            moved = true;
                        }
                        Key::End if ctrl => {
                            self.ed.move_doc(t, true, shift);
                            moved = true;
                        }
                        Key::Home => {
                            self.ed.move_home(t, shift);
                            moved = true;
                        }
                        Key::End => {
                            self.ed.move_end(t, shift);
                            moved = true;
                        }
                        Key::Backspace => self.ed.backspace(t, ctrl),
                        Key::Delete => self.ed.delete(t, ctrl),
                        Key::Enter if shift => {
                            // Shift+Enter: новая строка ниже, не разрывая текущую.
                            self.ed.move_end(t, false);
                            self.ed.newline(t);
                        }
                        Key::Enter => self.ed.newline(t),
                        Key::Tab if shift => self.ed.indent_lines(t, false),
                        Key::Tab => self.ed.tab(t),
                        Key::Escape => {
                            if self.find.is_some() {
                                self.find = None;
                            } else {
                                self.ed.single_cursor();
                            }
                        }
                        Key::A if ctrl => self.ed.select_all(t),
                        Key::D if ctrl => self.ed.duplicate(t),
                        Key::Y if ctrl => self.ed.delete_lines(t),
                        Key::Z if ctrl && shift => {
                            self.ed.redo(t);
                        }
                        Key::Z if ctrl => {
                            self.ed.undo(t);
                        }
                        Key::Slash if ctrl && shift => self.ed.toggle_block_comment(t),
                        Key::Slash if ctrl => self.ed.toggle_line_comment(t),
                        Key::W if ctrl && shift => self.ed.shrink_selection(),
                        Key::W if ctrl => self.ed.extend_selection(t),
                        Key::J if ctrl && alt && shift => self.ed.select_all_occurrences(t),
                        Key::J if alt => {
                            self.ed.add_next_occurrence(t);
                        }
                        Key::F if ctrl => find_req = Some(false),
                        Key::R if ctrl => find_req = Some(true),
                        Key::F3 => f3 = Some(!shift),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        if let Some(replace) = find_req {
            self.open_find(replace);
            return;
        }
        if let Some(fwd) = f3 {
            self.find_step(fwd);
        }
        let edited = self.ed.version != before_version;
        if edited {
            let at = before_cursor.min(self.ed.cursor());
            self.shift_diags(at, self.text.len() as isize - old_len as isize);
            match typed {
                Some(c) if c == '_' || c.is_alphanumeric() => self.update_completion(false),
                Some('.') => self.update_completion(false),
                _ if self.completion.is_some() => self.update_completion(false),
                _ => self.completion = None,
            }
            if typed.is_none() && !matches!(self.completion, Some(_)) {
                self.completion = None;
            }
        } else if moved {
            self.completion = None;
        }
        if edited || moved || self.ed.cursor() != before_cursor {
            self.ensure_visible = true;
            self.caret_moved = now;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_mouse(
        &mut self,
        ctx: &egui::Context,
        resp: &egui::Response,
        galleys: &[(usize, usize, Arc<Galley>, f32)],
        origin: Pos2,
        row_h: f32,
        text_x: f32,
        text_left: f32,
        lines: usize,
        now: f64,
    ) {
        let (pressed, down, mods, pos) = ctx.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.modifiers, i.pointer.interact_pos()));
        let Some(p) = pos else { return };
        let hit = |this: &mut Self, p: Pos2| -> usize {
            let line = (((p.y - origin.y) / row_h).floor().max(0.0) as usize).min(lines.saturating_sub(1));
            let lr = this.ed.line_range(&this.text, line);
            let col = match galleys.iter().find(|g| g.0 == line) {
                Some((_, _, g, _)) => g.cursor_from_pos(Vec2::new(p.x - text_x, g.size().y / 2.0)).ccursor.index,
                None => 0,
            };
            this.text[lr.clone()].char_indices().nth(col).map(|(i, _)| lr.start + i).unwrap_or(lr.end)
        };
        if pressed && resp.hovered() {
            ctx.memory_mut(|m| m.request_focus(self.id));
            self.completion = None;
            if p.x < text_left {
                // Клик по номеру строки — выделить строку.
                let pos = hit(self, Pos2::new(text_left, p.y));
                self.ed.select_line_at(&mut self.text, pos);
                self.drag_anchor = None;
            } else {
                let pos = hit(self, p);
                if mods.alt {
                    self.ed.add_cursor(pos);
                } else if mods.shift {
                    let a = self.ed.primary_sel().anchor;
                    self.ed.set_selection(a, pos);
                } else {
                    self.ed.set_cursor(pos);
                    if mods.command {
                        self.goto_request = true;
                    }
                }
                self.drag_anchor = Some(self.ed.primary_sel().anchor);
            }
            self.caret_moved = now;
        }
        if resp.double_clicked() && p.x >= text_left {
            let pos = hit(self, p);
            self.ed.select_word_at(&self.text, pos);
            self.drag_anchor = None;
        }
        if resp.triple_clicked() && p.x >= text_left {
            let pos = hit(self, p);
            self.ed.select_line_at(&mut self.text, pos);
            self.drag_anchor = None;
        }
        if down && resp.dragged() && !mods.alt {
            if let Some(a) = self.drag_anchor {
                let pos = hit(self, Pos2::new(p.x.max(text_left), p.y));
                self.ed.set_selection(a, pos);
                // Автопрокрутка при выделении за краем.
                let r = resp.rect;
                if p.y < r.top() {
                    self.pending_scroll = Some((self.scroll_y - (r.top() - p.y).min(40.0)).max(0.0));
                } else if p.y > r.bottom() {
                    self.pending_scroll = Some(self.scroll_y + (p.y - r.bottom()).min(40.0));
                }
                ctx.request_repaint();
            }
        }
        if !down {
            self.drag_anchor = None;
        }
        resp.clone().context_menu(|ui| {
            if ui.button("Вырезать        Ctrl+X").clicked() {
                let s = self.ed.cut(&mut self.text);
                ui.ctx().output_mut(|o| o.copied_text = s);
                ui.close_menu();
            }
            if ui.button("Копировать      Ctrl+C").clicked() {
                let (s, _) = self.ed.copy_text(&mut self.text);
                ui.ctx().output_mut(|o| o.copied_text = s);
                ui.close_menu();
            }
            if ui.button("Выделить всё    Ctrl+A").clicked() {
                self.ed.select_all(&self.text);
                ui.close_menu();
            }
            ui.separator();
            if ui.button("Закомментировать   Ctrl+/").clicked() {
                self.ed.toggle_line_comment(&mut self.text);
                ui.close_menu();
            }
            if ui.button("Перейти к определению   Ctrl+B").clicked() {
                self.goto_request = true;
                ui.close_menu();
            }
            if ui.button("Найти   Ctrl+F").clicked() {
                self.open_find(false);
                ui.close_menu();
            }
        });
    }

    // ------------------------------------------------------------------
    // Поиск/замена
    // ------------------------------------------------------------------

    fn find_step(&mut self, forward: bool) {
        let Some(fb) = &mut self.find else { return };
        if fb.matches.is_empty() {
            return;
        }
        let n = fb.matches.len();
        let cur = self.ed.primary_sel().range();
        let idx = match fb.current {
            Some(i) if fb.matches[i] == cur => {
                if forward {
                    (i + 1) % n
                } else {
                    (i + n - 1) % n
                }
            }
            _ => {
                if forward {
                    fb.matches.iter().position(|m| m.start >= cur.end).unwrap_or(0)
                } else {
                    fb.matches.iter().rposition(|m| m.end <= cur.start).unwrap_or(n - 1)
                }
            }
        };
        fb.current = Some(idx);
        let m = fb.matches[idx].clone();
        self.ed.set_selection(m.start, m.end);
        self.ensure_visible = true;
    }

    fn find_bar(&mut self, ui: &mut egui::Ui, th: &theme::Theme) {
        let mut close = false;
        let mut step: Option<bool> = None;
        let mut replace_one = false;
        let mut replace_all = false;
        let fb = self.find.as_mut().unwrap();
        egui::Frame::none().fill(th.island_bg).inner_margin(egui::Margin::symmetric(10.0, 6.0)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add(crate::icons::image("general_search", 16.0));
                let r = ui.add(egui::TextEdit::singleline(&mut fb.query).hint_text("Поиск").desired_width(280.0).font(egui::TextStyle::Monospace));
                if fb.focus {
                    r.request_focus();
                    fb.focus = false;
                }
                if r.has_focus() {
                    ui.input_mut(|i| {
                        if i.consume_key(Modifiers::SHIFT, Key::Enter) {
                            step = Some(false);
                        } else if i.consume_key(Modifiers::NONE, Key::Enter) {
                            step = Some(true);
                        }
                        if i.consume_key(Modifiers::NONE, Key::Escape) {
                            close = true;
                        }
                    });
                }
                ui.toggle_value(&mut fb.opts.case, "Cc").on_hover_text("Учитывать регистр");
                ui.toggle_value(&mut fb.opts.whole_word, "W").on_hover_text("Слово целиком");
                ui.toggle_value(&mut fb.opts.regex, ".*").on_hover_text("Регулярное выражение");
                let label = match (&fb.error, fb.matches.len(), fb.current) {
                    (Some(e), _, _) => egui::RichText::new(e.as_str()).color(th.error),
                    (_, 0, _) if !fb.query.is_empty() => egui::RichText::new("Нет совпадений").color(th.error),
                    (_, 0, _) => egui::RichText::new("").color(th.info_fg),
                    (_, n, Some(c)) => egui::RichText::new(format!("{}/{}", c + 1, n)).color(th.info_fg),
                    (_, n, None) => egui::RichText::new(format!("{n} совпадений")).color(th.info_fg),
                };
                ui.label(label);
                if ui.add(egui::Button::image(crate::icons::image("general_chevronUp", 16.0)).frame(false)).on_hover_text("Предыдущее  Shift+F3").clicked() {
                    step = Some(false);
                }
                if ui.add(egui::Button::image(crate::icons::image("general_chevronDown", 16.0)).frame(false)).on_hover_text("Следующее  F3").clicked() {
                    step = Some(true);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(egui::Button::image(crate::icons::image("general_closeSmall", 16.0)).frame(false)).on_hover_text("Закрыть  Esc").clicked() {
                        close = true;
                    }
                    if !fb.show_replace && ui.small_button("Заменить…").clicked() {
                        fb.show_replace = true;
                    }
                });
            });
            if fb.show_replace {
                ui.horizontal(|ui| {
                    ui.add_space(22.0);
                    ui.add(egui::TextEdit::singleline(&mut fb.replace).hint_text("Заменить на").desired_width(280.0).font(egui::TextStyle::Monospace));
                    if ui.button("Заменить").clicked() {
                        replace_one = true;
                    }
                    if ui.button("Заменить все").clicked() {
                        replace_all = true;
                    }
                    if fb.opts.regex {
                        ui.label(egui::RichText::new("группы: $1, $2…").color(th.info_fg).small());
                    }
                });
            }
        });
        let opts = fb.opts;
        let query = fb.query.clone();
        let repl = fb.replace.clone();
        if close {
            self.find = None;
            ui.ctx().memory_mut(|m| m.request_focus(self.id));
            return;
        }
        if replace_all {
            let ms = self.find.as_ref().map(|f| f.matches.clone()).unwrap_or_default();
            let edits: Vec<(Range<usize>, String)> = ms.iter().map(|m| (m.clone(), find::replacement_for(&self.text, m.clone(), &query, &repl, opts))).collect();
            self.ed.replace_ranges(&mut self.text, &edits);
        } else if replace_one {
            let cur = self.ed.primary_sel().range();
            let is_match = self.find.as_ref().is_some_and(|f| f.matches.contains(&cur));
            if is_match {
                let r = find::replacement_for(&self.text, cur.clone(), &query, &repl, opts);
                let n = r.len();
                self.ed.replace_range(&mut self.text, cur, &r, n);
                // Пересчитать совпадения и перейти к следующему.
                if let Some(f) = &mut self.find {
                    f.key = None;
                }
                let th2 = theme::current();
                self.prepare(&th2, &[]);
            }
            self.find_step(true);
        } else if let Some(fwd) = step {
            self.find_step(fwd);
        }
    }

    // ------------------------------------------------------------------
    // Миникарта, полоса ошибок, автодополнение
    // ------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn paint_minimap_and_stripe(&mut self, ui: &mut egui::Ui, th: &theme::Theme, diags: &[Diagnostic], vr: Rect, row_h: f32, lines: usize, _now: f64) {
        let ctx = ui.ctx().clone();
        if self.is_java && !self.large && vr.width() > 560.0 && lines < 50_000 && lines as f32 * row_h > vr.height() {
            let mm = Rect::from_min_max(Pos2::new(vr.right() - 104.0, vr.top() + 36.0), Pos2::new(vr.right() - 14.0, vr.bottom() - 4.0));
            let line_h = (mm.height() / lines.max(1) as f32).clamp(0.3, 3.0);
            let mkey = {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                (self.ed.version, line_h.to_bits(), &th.name, th.accent_index).hash(&mut h);
                h.finish()
            };
            if self.minimap.as_ref().map(|m| m.0) != Some(mkey) {
                self.minimap = Some((mkey, build_minimap(&self.text, th, line_h)));
            }
            let painter = ui.painter_at(mm.expand2(Vec2::new(14.0, 0.0)));
            let fade = Rect::from_min_max(Pos2::new(mm.left() - 14.0, mm.top()), Pos2::new(mm.left(), mm.bottom()));
            crate::fx::gradient_rect(&painter, fade, 0.0, Color32::TRANSPARENT, th.editor_bg.gamma_multiply(0.9), 0.0);
            painter.rect_filled(mm, 0.0_f32, th.editor_bg.gamma_multiply(0.9));
            if let Some((_, mesh)) = &self.minimap {
                let mut m = mesh.clone();
                m.translate(mm.min.to_vec2());
                painter.add(egui::Shape::mesh(m));
            }
            let first = self.scroll_y / row_h;
            let vis = vr.height() / row_h;
            let view = Rect::from_min_size(Pos2::new(mm.left() - 2.0, mm.top() + first * line_h), Vec2::new(mm.width() + 4.0, (vis * line_h).max(8.0)));
            let resp = ui.interact(mm, self.id.with("minimap"), Sense::click_and_drag());
            let hov = crate::fx::hover_t(&ctx, resp.id, resp.hovered() || resp.dragged());
            painter.rect_filled(view, 4.0_f32, th.accent.gamma_multiply(0.06 + 0.08 * hov));
            painter.rect_stroke(view, 4.0_f32, Stroke::new(1.0_f32, th.accent.gamma_multiply(0.35 + 0.4 * hov)));
            for d in diags.iter().take(200) {
                let line = self.ed.line_of(&self.text, d.start) as f32;
                let color = if d.severity == Severity::Error { th.error_stripe } else { th.warning_stripe };
                painter.rect_filled(Rect::from_min_size(Pos2::new(mm.left(), mm.top() + line * line_h - 1.0), Vec2::new(mm.width(), 2.0)), 0.0_f32, color.gamma_multiply(0.7));
            }
            if resp.is_pointer_button_down_on() || resp.dragged() {
                if let Some(p) = resp.interact_pointer_pos() {
                    let line = ((p.y - mm.top()) / line_h).max(0.0);
                    self.pending_scroll = Some((line * row_h - vr.height() / 2.0).max(0.0));
                    ctx.request_repaint();
                }
            }
        }
        // Полоса ошибок справа (error stripe).
        let mut jump = None;
        for d in diags.iter().take(200) {
            let line = self.ed.line_of(&self.text, d.start);
            let y = vr.top() + (line as f32 / lines.max(1) as f32) * (vr.height() - 4.0);
            let mark = Rect::from_min_size(Pos2::new(vr.right() - 9.0, y), Vec2::new(7.0, 3.0));
            let color = if d.severity == Severity::Error { th.error_stripe } else { th.warning_stripe };
            ui.painter().rect_filled(mark, 1.0_f32, color);
            let resp = ui.interact(mark.expand2(Vec2::new(2.0, 2.0)), self.id.with(("stripe", d.start)), Sense::click());
            if resp.on_hover_text(d.message.lines().next().unwrap_or("")).clicked() {
                jump = Some(d.start);
            }
        }
        if let Some(b) = jump {
            self.jump = Some(byte_to_char(&self.text, b));
            ctx.request_repaint();
        }
    }

    fn update_completion(&mut self, forced: bool) {
        if self.large || self.text.len() > COMPLETION_LIMIT || !self.is_java || self.ed.sels.len() > 1 {
            self.completion = None;
            return;
        }
        let b = self.ed.cursor();
        let (start, prefix) = completion::prefix_at(&self.text, b);
        if !forced && prefix.is_empty() && !self.text[..start].ends_with('.') {
            self.completion = None;
            return;
        }
        // Не дополняем внутри строк и комментариев.
        let in_trivia = tokenize(&self.text).iter().any(|t| {
            (t.start as usize) < b
                && b < t.end as usize
                && matches!(t.kind, TokenKind::String | TokenKind::TextBlock | TokenKind::LineComment | TokenKind::BlockComment | TokenKind::DocComment)
        });
        if in_trivia {
            self.completion = None;
            return;
        }
        let (start, items) = completion::complete(&self.text, b, 50);
        self.completion = (!items.is_empty()).then_some(Completion { start_byte: start, items, selected: 0 });
    }

    fn accept_completion(&mut self, now: f64) {
        let Some(c) = self.completion.take() else { return };
        let Some(item) = c.items.get(c.selected) else { return };
        let cur = self.ed.cursor();
        let start = c.start_byte.min(cur);
        let ls = self.text[..start].rfind('\n').map(|x| x + 1).unwrap_or(0);
        let indent: String = self.text[ls..].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
        let ins = item.insert.replace('\n', &format!("\n{indent}"));
        let (ins, rel) = match ins.find("$0") {
            Some(p) => (ins.replacen("$0", "", 1), p),
            None => {
                let l = ins.len();
                (ins, l)
            }
        };
        let old_len = self.text.len();
        self.ed.replace_range(&mut self.text, start..cur, &ins, rel);
        self.shift_diags(start, self.text.len() as isize - old_len as isize);
        self.sync_cursor_info(now);
        self.ensure_visible = true;
    }

    fn paint_completion(&mut self, ctx: &egui::Context, th: &theme::Theme, font: &FontId, caret: Option<Rect>) {
        let (Some(c), Some(caret)) = (&self.completion, caret) else { return };
        let pos = caret.left_bottom() + Vec2::new(-28.0, 4.0);
        let cur_b = self.ed.cursor().max(c.start_byte).min(self.text.len());
        let typed = self.text[c.start_byte.min(cur_b)..cur_b].to_string();
        let mut clicked = None;
        egui::Area::new(self.id.with("completion")).order(egui::Order::Foreground).fixed_pos(pos).show(ctx, |ui| {
            egui::Frame::popup(ui.style())
                .fill(th.popup_bg)
                .stroke(Stroke::new(1.0_f32, th.popup_border))
                .rounding(8.0_f32)
                .inner_margin(egui::Margin::same(4.0))
                .show(ui, |ui| {
                    ui.set_min_width(340.0);
                    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for (i, it) in c.items.iter().enumerate() {
                            let icon = match it.kind {
                                ItemKind::Snippet => Some("nodes_template"),
                                ItemKind::Local => Some("nodes_field"),
                                ItemKind::Type => Some("nodes_class"),
                                ItemKind::Keyword => None,
                            };
                            let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::click());
                            if i == c.selected {
                                ui.painter().rect_filled(rect, 4.0_f32, th.sel_bg);
                                resp.scroll_to_me(None);
                            } else if resp.hovered() {
                                ui.painter().rect_filled(rect, 4.0_f32, th.list_hover_bg);
                            }
                            if let Some(ic) = icon {
                                crate::icons::paint(ui, ic, Rect::from_min_size(Pos2::new(rect.left() + 6.0, rect.top()), Vec2::new(16.0, 24.0)), 16.0);
                            }
                            let (m, rest) = if !typed.is_empty() && it.label.starts_with(typed.as_str()) { it.label.split_at(typed.len()) } else { ("", it.label.as_str()) };
                            let base = if it.kind == ItemKind::Keyword { th.attr("DEFAULT_KEYWORD").fg.unwrap_or(th.text) } else { th.text };
                            let mut job = LayoutJob::default();
                            job.append(m, 0.0, TextFormat::simple(font.clone(), th.link));
                            job.append(rest, 0.0, TextFormat::simple(font.clone(), base));
                            let g = ui.fonts(|f| f.layout_job(job));
                            ui.painter().galley(Pos2::new(rect.left() + 28.0, rect.center().y - g.size().y / 2.0), g, th.text);
                            ui.painter().text(Pos2::new(rect.right() - 8.0, rect.center().y), egui::Align2::RIGHT_CENTER, it.detail, FontId::proportional(12.0), th.info_fg);
                            if resp.clicked() {
                                clicked = Some(i);
                            }
                        }
                    });
                });
        });
        if let Some(i) = clicked {
            if let Some(c) = self.completion.as_mut() {
                c.selected = i;
            }
            let now = ctx.input(|i| i.time);
            self.accept_completion(now);
        }
    }
}

/// LayoutJob одной строки из заранее посчитанных стилей токенов.
fn line_job(text: &str, range: Range<usize>, spans: &[Span], font: &FontId, default: Color32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    let mut i = spans.partition_point(|s| (s.end as usize) <= range.start);
    let mut pos = range.start;
    while pos < range.end {
        let Some(s) = spans.get(i) else {
            job.append(&text[pos..range.end], 0.0, TextFormat::simple(font.clone(), default));
            break;
        };
        let (a, b) = (s.start as usize, s.end as usize);
        if a > pos {
            let e = a.min(range.end);
            job.append(&text[pos..e], 0.0, TextFormat::simple(font.clone(), default));
            pos = e;
            continue;
        }
        let e = b.min(range.end);
        let mut f = TextFormat::simple(font.clone(), s.color);
        f.italics = s.italic;
        job.append(&text[pos..e], 0.0, f);
        pos = e;
        i += 1;
    }
    job
}

/// Стили всех токенов файла по ключам цветовой схемы IntelliJ: ключевые слова, строки, комментарии,
/// объявления методов, поля, константы, радужные скобки, неразрешённые символы (красным).
fn compute_spans(text: &str, th: &theme::Theme, plain: bool, fields: &[String], red: &[(usize, usize)]) -> Vec<Span> {
    if plain {
        return vec![Span { start: 0, end: text.len() as u32, color: th.text, italic: false }];
    }
    let decl = th.attr("DEFAULT_FUNCTION_DECLARATION");
    let field = th.attr("DEFAULT_INSTANCE_FIELD");
    let constant = th.attr("DEFAULT_CONSTANT");
    let static_field = th.attr("DEFAULT_STATIC_FIELD");
    let toks = tokenize(text);
    let rainbow = th.rainbow();
    let rainbow_on = theme::rainbow_enabled();
    let mut depth = 0usize;
    let mut prev: Option<ferrite_core::lexer::Token> = None;
    let mut prev2: Option<ferrite_core::lexer::Token> = None;
    let mut out = Vec::with_capacity(toks.len());
    for (i, t) in toks.iter().enumerate() {
        let (mut color, mut italic) = th.token(t.kind);
        let s = t.text(text);
        if matches!(t.kind, TokenKind::Identifier | TokenKind::TypeName) {
            let next = toks[i + 1..].iter().find(|x| !x.is_trivia()).map(|n| n.text(text));
            let prev_txt = prev.map(|p| p.text(text)).unwrap_or("");
            let prev_is_type =
                prev.is_some_and(|p| matches!(p.kind, TokenKind::TypeName | TokenKind::Identifier | TokenKind::PrimitiveType) || matches!(p.text(text), ">" | "]"));
            let all_caps = s.len() > 1 && s.chars().any(|c| c.is_alphabetic()) && s.chars().all(|c| c.is_uppercase() || c.is_ascii_digit() || c == '_');
            // `Type.member` — обращение к статическому члену (как в IntelliJ: курсив, поле — фиолетовым).
            let static_access = prev_txt == "." && prev2.is_some_and(|p| p.kind == TokenKind::TypeName) && t.kind == TokenKind::Identifier;
            if next == Some("(") && prev_is_type && prev_txt != "new" && t.kind == TokenKind::Identifier {
                color = decl.fg.unwrap_or(color);
            } else if all_caps && prev_txt != "@" {
                color = constant.fg.unwrap_or(color);
                italic = constant.italic;
            } else if static_access && next == Some("(") {
                italic = true;
            } else if static_access {
                color = static_field.fg.unwrap_or(color);
                italic = true;
            } else if t.kind == TokenKind::Identifier && next != Some("(") && fields.iter().any(|f| f == s) {
                color = field.fg.unwrap_or(color);
            }
        }
        if t.kind == TokenKind::Punct && rainbow_on {
            match s {
                "(" | "[" | "{" => {
                    color = rainbow[depth % rainbow.len()];
                    depth += 1;
                }
                ")" | "]" | "}" => {
                    depth = depth.saturating_sub(1);
                    color = rainbow[depth % rainbow.len()];
                }
                _ => {}
            }
        }
        let (a, b) = (t.start as usize, t.end as usize);
        if !t.is_trivia() && red.iter().any(|&(rs, re)| rs < b && a < re.max(rs + 1)) {
            color = th.wrong_ref;
        }
        out.push(Span { start: t.start, end: t.end, color, italic });
        if !t.is_trivia() {
            prev2 = prev;
            prev = Some(*t);
        }
    }
    out
}


/// Отступ каждой строки в пробелах (таб = 4). Пустые строки получают min(соседних непустых),
/// чтобы направляющие не рвались на пустых строках внутри блока.
fn compute_indents(text: &str) -> Vec<u16> {
    let raw: Vec<Option<u16>> = text
        .split('\n')
        .map(|l| {
            if l.trim().is_empty() {
                None
            } else {
                let mut n = 0u16;
                for c in l.chars() {
                    match c {
                        ' ' => n += 1,
                        '\t' => n += 4,
                        _ => break,
                    }
                }
                Some(n)
            }
        })
        .collect();
    let mut next = vec![0u16; raw.len()];
    let mut nx = 0u16;
    for i in (0..raw.len()).rev() {
        if let Some(v) = raw[i] {
            nx = v;
        }
        next[i] = nx;
    }
    let mut prev = 0u16;
    raw.iter()
        .enumerate()
        .map(|(i, v)| match v {
            Some(v) => {
                prev = *v;
                *v
            }
            None => prev.min(next[i]),
        })
        .collect()
}

/// Позиции (байты) скобки рядом с курсором и её пары; строки и комментарии не учитываются (токены).
fn find_bracket_pair(text: &str, cursor: usize) -> Option<(usize, usize)> {
    let toks: Vec<ferrite_core::lexer::Token> = tokenize(text).into_iter().filter(|t| t.kind == TokenKind::Punct).collect();
    let is_br = |t: &ferrite_core::lexer::Token| matches!(t.text(text), "(" | ")" | "[" | "]" | "{" | "}");
    // Сначала скобка справа от курсора, затем слева (как в IntelliJ).
    let idx = toks.iter().position(|t| t.start as usize == cursor && is_br(t)).or_else(|| toks.iter().position(|t| t.end as usize == cursor && is_br(t)))?;
    let s = toks[idx].text(text);
    let (open, close, forward) = match s {
        "(" => ("(", ")", true),
        "[" => ("[", "]", true),
        "{" => ("{", "}", true),
        ")" => ("(", ")", false),
        "]" => ("[", "]", false),
        _ => ("{", "}", false),
    };
    let mut depth = 0i32;
    let range: Box<dyn Iterator<Item = usize>> = if forward { Box::new(idx..toks.len()) } else { Box::new((0..=idx).rev()) };
    for j in range {
        let tx = toks[j].text(text);
        if tx == open {
            depth += if forward { 1 } else { -1 };
        } else if tx == close {
            depth += if forward { -1 } else { 1 };
        }
        if depth == 0 {
            return Some((toks[idx].start as usize, toks[j].start as usize));
        }
    }
    None
}

/// Сетка миникарты: по штриху на токен, цвет из подсветки, 0.9 px на символ.
fn build_minimap(text: &str, th: &theme::Theme, line_h: f32) -> egui::epaint::Mesh {
    let mut mesh = egui::epaint::Mesh::default();
    let cw = 1.0;
    let h = (line_h * 0.75).max(0.6);
    let (mut line, mut col) = (0usize, 0usize);
    for t in tokenize(text) {
        let s = t.text(text);
        if t.kind == TokenKind::Whitespace {
            for c in s.chars() {
                if c == '\n' {
                    line += 1;
                    col = 0;
                } else {
                    col += if c == '\t' { 4 } else { 1 };
                }
            }
            continue;
        }
        // Многострочные токены (комментарии, text blocks) — построчно.
        for (k, part) in s.split('\n').enumerate() {
            if k > 0 {
                line += 1;
                col = 0;
            }
            let n = part.chars().count();
            if n > 0 && col < 100 {
                let (color, _) = th.token(t.kind);
                let x0 = col as f32 * cw;
                let x1 = ((col + n).min(100)) as f32 * cw;
                let y = line as f32 * line_h;
                mesh.add_colored_rect(egui::Rect::from_min_max(egui::pos2(x0, y), egui::pos2(x1, y + h)), color.gamma_multiply(0.7));
            }
            col += n;
        }
    }
    mesh
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indents_fill_blank_lines() {
        let src = "class A {\n    void f() {\n        x();\n\n        y();\n    }\n}";
        assert_eq!(compute_indents(src), vec![0, 4, 8, 8, 8, 4, 0]);
    }

    #[test]
    fn brackets() {
        let src = "f(a[1], \"(\" ) { }";
        assert_eq!(find_bracket_pair(src, 1), Some((1, 12)));
        assert_eq!(find_bracket_pair(src, 13), Some((12, 1)));
        assert_eq!(find_bracket_pair(src, 3), Some((3, 5)));
        assert_eq!(find_bracket_pair(src, 14), Some((14, 16)));
        assert_eq!(find_bracket_pair(src, 9), None); // скобка внутри строки
    }
}
