//! Визуальные эффекты: градиенты, свечения, плавные переходы, всплывающие уведомления.
//!
//! egui не умеет градиенты из коробки — рисуем их сами: тесселируем скруглённый прямоугольник
//! в сетку треугольников и перекрашиваем вершины по положению (сглаживание краёв сохраняется).
//! Анимации тратят кадры только пока идут — в простое IDE по-прежнему 0% CPU.

use eframe::egui::{
    self,
    epaint::{Mesh, RectShape, TessellationOptions, Tessellator},
    Color32, Id, Painter, Pos2, Rect, Rounding, Shape, Vec2,
};

/// Линейная интерполяция цветов (в premultiplied-пространстве, без "грязных" переходов через серый).
pub fn lerp(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let [ar, ag, ab, aa] = a.to_array();
    let [br, bg, bb, ba] = b.to_array();
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(m(ar, br), m(ag, bg), m(ab, bb), m(aa, ba))
}

/// Плавное "ease out" для анимаций.
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Скруглённый прямоугольник с линейным градиентом. `angle_deg`: 0 — слева направо, 90 — сверху вниз.
pub fn gradient_rect(painter: &Painter, rect: Rect, rounding: impl Into<Rounding>, from: Color32, to: Color32, angle_deg: f32) {
    if let Some(mesh) = gradient_mesh(painter.ctx(), rect, rounding, from, to, angle_deg) {
        painter.add(Shape::mesh(mesh));
    }
}

/// Фон всплывающего окна как в IntelliJ: непрозрачная заливка, тонкая рамка и мягкая тень.
/// Возвращает фигуры — их можно подставить под уже нарисованное содержимое через `Painter::set`.
pub fn popup_shapes(rect: Rect, radius: f32, base: Color32, border: Color32, dark: bool) -> Vec<Shape> {
    vec![
        Shape::Rect(RectShape::filled(rect.translate(Vec2::new(0.0, 4.0)).expand(3.0), radius + 3.0, Color32::from_black_alpha(if dark { 60 } else { 24 }))),
        Shape::Rect(RectShape::filled(rect, radius, base)),
        Shape::Rect(RectShape::stroke(rect, radius, egui::Stroke::new(1.0_f32, border))),
    ]
}

pub fn gradient_mesh(ctx: &egui::Context, rect: Rect, rounding: impl Into<Rounding>, from: Color32, to: Color32, angle_deg: f32) -> Option<Mesh> {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return None;
    }
    let tex = ctx.fonts(|f| f.font_image_size());
    let mut tess = Tessellator::new(ctx.pixels_per_point(), TessellationOptions::default(), tex, vec![]);
    let mut mesh = Mesh::default();
    tess.tessellate_rect(&RectShape::filled(rect, rounding, Color32::WHITE), &mut mesh);
    let (s, c) = angle_deg.to_radians().sin_cos();
    let axis = Vec2::new(c, s);
    // Проекция углов на ось — для нормализации t в [0, 1].
    let corners = [rect.left_top(), rect.right_top(), rect.left_bottom(), rect.right_bottom()];
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for p in corners {
        let d = p.to_vec2().dot(axis);
        lo = lo.min(d);
        hi = hi.max(d);
    }
    let span = (hi - lo).max(1.0);
    for v in &mut mesh.vertices {
        let t = (v.pos.to_vec2().dot(axis) - lo) / span;
        // Альфа вершины — это сглаживание краёв (feathering): переносим её на новый цвет.
        let feather = v.color.a() as f32 / 255.0;
        v.color = lerp(from, to, t).gamma_multiply(feather);
    }
    Some(mesh)
}

/// Мягкое радиальное свечение (эллипс), затухающее к краям. Используется для "проектного" градиента тулбара.
pub fn radial_glow(painter: &Painter, center: Pos2, radius: Vec2, color: Color32) {
    const N: usize = 48;
    // Кольца: (доля радиуса, доля яркости) — квазигауссово затухание.
    const RINGS: [(f32, f32); 4] = [(0.0, 1.0), (0.35, 0.62), (0.7, 0.22), (1.0, 0.0)];
    let mut mesh = Mesh::default();
    mesh.colored_vertex(center, color);
    for &(r, k) in &RINGS[1..] {
        for i in 0..N {
            let a = i as f32 / N as f32 * std::f32::consts::TAU;
            mesh.colored_vertex(center + Vec2::new(a.cos() * radius.x * r, a.sin() * radius.y * r), color.gamma_multiply(k));
        }
    }
    let n = N as u32;
    for i in 0..n {
        let j = (i + 1) % n;
        mesh.add_triangle(0, 1 + i, 1 + j);
    }
    for ring in 0..(RINGS.len() as u32 - 2) {
        let a0 = 1 + ring * n;
        let b0 = 1 + (ring + 1) * n;
        for i in 0..n {
            let j = (i + 1) % n;
            mesh.add_triangle(a0 + i, b0 + i, b0 + j);
            mesh.add_triangle(a0 + i, b0 + j, a0 + j);
        }
    }
    painter.add(Shape::mesh(mesh));
}

/// Плавное появление подсветки при наведении (0..1).
pub fn hover_t(ctx: &egui::Context, id: Id, hovered: bool) -> f32 {
    ctx.animate_bool_with_time(id.with("fx-hover"), hovered, 0.12)
}

/// Анимированное значение (например, позиция выделенной вкладки).
pub fn smooth(ctx: &egui::Context, id: Id, target: f32, secs: f32) -> f32 {
    ctx.animate_value_with_time(id, target, secs)
}

/// Бегущая полоска неопределённого прогресса (как в IntelliJ при фоновых задачах).
pub fn progress_line(painter: &Painter, rect: Rect, color: Color32, time: f64) {
    let w = rect.width();
    let seg = (w * 0.28).max(60.0);
    let phase = ((time * 0.7) % 1.0) as f32;
    let x = rect.left() - seg + phase * (w + seg);
    let r1 = Rect::from_min_max(Pos2::new(x, rect.top()), Pos2::new(x + seg / 2.0, rect.bottom())).intersect(rect);
    let r2 = Rect::from_min_max(Pos2::new(x + seg / 2.0, rect.top()), Pos2::new(x + seg, rect.bottom())).intersect(rect);
    if r1.width() > 0.0 {
        gradient_rect(painter, r1, 0.0, Color32::TRANSPARENT, color, 0.0);
    }
    if r2.width() > 0.0 {
        gradient_rect(painter, r2, 0.0, color, Color32::TRANSPARENT, 0.0);
    }
}

// ---------------------------------------------------------------------------
// Всплывающие уведомления (balloons)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
pub enum ToastKind {
    Info,
    Success,
    Error,
}

pub struct Toast {
    pub text: String,
    pub kind: ToastKind,
    pub born: f64,
}

pub const TOAST_LIFE: f64 = 5.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lerp_ends() {
        let a = Color32::from_rgb(0, 0, 0);
        let b = Color32::from_rgb(200, 100, 50);
        assert_eq!(lerp(a, b, 0.0), a);
        assert_eq!(lerp(a, b, 1.0), b);
        assert_eq!(lerp(a, b, 0.5), Color32::from_rgb(100, 50, 25));
        assert!((ease_out(1.0) - 1.0).abs() < 1e-6);
    }
}
