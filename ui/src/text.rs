use std::sync::Arc;

use skrifa::instance::{LocationRef, Size};
use skrifa::{FontRef, MetadataProvider};
use vello::kurbo::Affine;
use vello::peniko::{Blob, Color, Fill, FontData};
use vello::{Glyph, Scene};

#[derive(Clone, Copy, PartialEq)]
pub enum Weight {
    Regular,
    Semibold,
    Bold,
}

struct Face {
    bytes: Arc<Vec<u8>>,
    data: FontData,
}

impl Face {
    fn load(path: &str) -> Face {
        let bytes = Arc::new(std::fs::read(path).unwrap_or_else(|e| panic!("font {path}: {e}")));
        let data = FontData::new(Blob::new(bytes.clone()), 0);
        Face { bytes, data }
    }

    fn layout(&self, text: &str, size: f32) -> (Vec<Glyph>, f32) {
        let font = FontRef::new(&self.bytes).expect("invalid font");
        let cmap = font.charmap();
        let metrics = font.glyph_metrics(Size::new(size), LocationRef::default());
        let mut pen = 0.0;
        let glyphs = text
            .chars()
            .map(|ch| {
                let id = cmap.map(ch).unwrap_or_default();
                let g = Glyph { id: id.to_u32(), x: pen, y: 0.0 };
                pen += metrics.advance_width(id).unwrap_or(0.0);
                g
            })
            .collect();
        (glyphs, pen)
    }
}

/// System fonts for the prototype. Later: our own typeface shipped with Elo OS.
pub struct Fonts {
    regular: Face,
    semibold: Face,
    bold: Face,
}

impl Fonts {
    pub fn load() -> Fonts {
        let dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into()) + "\\Fonts\\";
        Fonts {
            regular: Face::load(&(dir.clone() + "segoeui.ttf")),
            semibold: Face::load(&(dir.clone() + "seguisb.ttf")),
            bold: Face::load(&(dir + "segoeuib.ttf")),
        }
    }

    fn face(&self, w: Weight) -> &Face {
        match w {
            Weight::Regular => &self.regular,
            Weight::Semibold => &self.semibold,
            Weight::Bold => &self.bold,
        }
    }

    pub fn width(&self, text: &str, size: f64, w: Weight) -> f64 {
        self.face(w).layout(text, size as f32).1 as f64
    }

    /// Draws text with its top-left corner at (x, y).
    pub fn draw(&self, scene: &mut Scene, text: &str, size: f64, w: Weight, x: f64, y: f64, color: Color) {
        self.draw_tf(scene, text, size, w, Affine::IDENTITY, x, y, color);
    }

    /// Like `draw`, with an extra transform (used for press/scale animations).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_tf(&self, scene: &mut Scene, text: &str, size: f64, w: Weight, tf: Affine, x: f64, y: f64, color: Color) {
        let face = self.face(w);
        let (glyphs, _) = face.layout(text, size as f32);
        scene
            .draw_glyphs(&face.data)
            .font_size(size as f32)
            .transform(tf * Affine::translate((x, y + size * 0.98)))
            .brush(color)
            .draw(Fill::NonZero, glyphs.into_iter());
    }
}
