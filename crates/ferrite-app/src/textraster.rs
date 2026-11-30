//! Растеризация глифов через DirectWrite (Windows) — с хинтингом, как в нативных программах и IntelliJ.
//!
//! egui по умолчанию растеризует буквы через ab_glyph без хинтинга: штрихи ложатся между
//! пикселями и текст выглядит мыльным/«пиксельным». Здесь глифы наших шрифтов (Inter,
//! JetBrains Mono) растеризует сама Windows; результат кладётся в атлас egui через патч epaint.
//! На других ОС остаётся ab_glyph (плюс целые ширины символов).

use std::sync::atomic::{AtomicU8, Ordering};

/// Режим хинтинга: 0 — Natural Symmetric (как современные Windows-приложения), 1 — GDI Classic (максимально резко).
static MODE: AtomicU8 = AtomicU8::new(0);

pub fn set_mode(mode: u8) {
    MODE.store(mode, Ordering::Relaxed);
}

#[cfg(windows)]
mod imp {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::sync::{Arc, OnceLock, RwLock};

    use dwrote::{
        FontFace, FontFile, GlyphOffset, GlyphRunAnalysis, DWRITE_FONT_SIMULATIONS_NONE, DWRITE_GLYPH_RUN,
        DWRITE_MEASURING_MODE_GDI_CLASSIC, DWRITE_MEASURING_MODE_NATURAL, DWRITE_RENDERING_MODE_GDI_CLASSIC,
        DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC, DWRITE_TEXTURE_CLEARTYPE_3x1,
    };
    use eframe::egui::epaint::text::RasterizedGlyph;

    fn fonts() -> &'static RwLock<HashMap<String, &'static [u8]>> {
        static F: OnceLock<RwLock<HashMap<String, &'static [u8]>>> = OnceLock::new();
        F.get_or_init(Default::default)
    }

    thread_local! {
        // COM-объекты шрифтов не Send — держим по потоку (egui растеризует в потоке интерфейса).
        static FACES: RefCell<HashMap<String, Option<FontFace>>> = RefCell::new(HashMap::new());
    }

    pub fn register(name: &str, bytes: &'static [u8]) {
        fonts().write().unwrap().insert(name.to_string(), bytes);
    }

    pub fn install() {
        use eframe::egui::epaint::text::set_glyph_rasterizer;
        let _ = set_glyph_rasterizer(Box::new(rasterize));
    }

    fn rasterize(name: &str, glyph: u16, em: f32) -> Option<RasterizedGlyph> {
        let bytes = fonts().read().unwrap().get(name).copied()?;
        FACES.with(|faces| {
            let mut faces = faces.borrow_mut();
            let face = faces.entry(name.to_string()).or_insert_with(|| {
                #[allow(deprecated)]
                let file = FontFile::new_from_data(Arc::new(bytes.to_vec()));
                file.and_then(|f| f.create_face(0, DWRITE_FONT_SIMULATIONS_NONE).ok())
            });
            let face = face.as_ref()?;
            let advance = 0.0f32;
            let offset = GlyphOffset { advanceOffset: 0.0, ascenderOffset: 0.0 };
            let run = DWRITE_GLYPH_RUN {
                // SAFETY: face живёт в кэше потока дольше, чем анализ глифа ниже.
                fontFace: unsafe { face.as_ptr() },
                fontEmSize: em,
                glyphCount: 1,
                glyphIndices: &glyph,
                glyphAdvances: &advance,
                glyphOffsets: &offset,
                isSideways: 0,
                bidiLevel: 0,
            };
            let (mode, measuring) = match super::MODE.load(std::sync::atomic::Ordering::Relaxed) {
                1 => (DWRITE_RENDERING_MODE_GDI_CLASSIC, DWRITE_MEASURING_MODE_GDI_CLASSIC),
                _ => (DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC, DWRITE_MEASURING_MODE_NATURAL),
            };
            let analysis = GlyphRunAnalysis::create(&run, 1.0, None, mode, measuring, 0.0, 0.0).ok()?;
            let b = analysis.get_alpha_texture_bounds(DWRITE_TEXTURE_CLEARTYPE_3x1).ok()?;
            let (w, h) = ((b.right - b.left).max(0) as usize, (b.bottom - b.top).max(0) as usize);
            if w == 0 || h == 0 {
                return Some(RasterizedGlyph { width: 0, height: 0, left: 0, top: 0, coverage: Vec::new() });
            }
            let data = analysis.create_alpha_texture(DWRITE_TEXTURE_CLEARTYPE_3x1, b).ok()?;
            // ClearType-текстура: 3 субпикселя на пиксель → оттенки серого (без цветной каймы).
            let coverage = data.chunks_exact(3).map(|c| ((c[0] as u16 + c[1] as u16 + c[2] as u16) / 3) as u8).collect();
            Some(RasterizedGlyph { width: w, height: h, left: b.left, top: -b.top, coverage })
        })
    }
}

#[cfg(windows)]
pub use imp::{install, register};

#[cfg(not(windows))]
pub fn install() {}

#[cfg(not(windows))]
pub fn register(_name: &str, _bytes: &'static [u8]) {}

/// Доступна ли растеризация с хинтингом на этой платформе.
pub fn available() -> bool {
    cfg!(windows)
}
