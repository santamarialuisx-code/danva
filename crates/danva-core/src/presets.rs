//! Document presets for social, print and apparel work.

use crate::document::Document;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Preset {
    pub key: &'static str,
    pub label: &'static str,
    pub detail: &'static str,
    pub width: f32,
    pub height: f32,
    pub dpi: f32,
    pub bleed_mm: f32,
    pub safe_mm: f32,
}

impl Preset {
    pub fn is_print(self) -> bool {
        self.dpi >= 150.0
    }

    pub fn size_mm(self) -> (f32, f32) {
        let mm_per_px = 25.4 / self.dpi.max(1.0);
        (self.width * mm_per_px, self.height * mm_per_px)
    }
}

pub const PRESETS: [Preset; 6] = [
    Preset {
        key: "a4",
        label: "A4",
        detail: "210 × 297 mm · 300 dpi",
        width: 2480.0,
        height: 3508.0,
        dpi: 300.0,
        bleed_mm: 3.0,
        safe_mm: 5.0,
    },
    Preset {
        key: "poster-a2",
        label: "Póster A2",
        detail: "420 × 594 mm · 300 dpi",
        width: 4961.0,
        height: 7016.0,
        dpi: 300.0,
        bleed_mm: 3.0,
        safe_mm: 5.0,
    },
    Preset {
        key: "post",
        label: "Post 1:1",
        detail: "1080 × 1080 px · Social",
        width: 1080.0,
        height: 1080.0,
        dpi: 72.0,
        bleed_mm: 0.0,
        safe_mm: 0.0,
    },
    Preset {
        key: "story",
        label: "Historia 9:16",
        detail: "1080 × 1920 px · Social",
        width: 1080.0,
        height: 1920.0,
        dpi: 72.0,
        bleed_mm: 0.0,
        safe_mm: 0.0,
    },
    Preset {
        key: "tshirt",
        label: "Franela",
        detail: "15 × 18 in · 300 dpi",
        width: 4500.0,
        height: 5400.0,
        dpi: 300.0,
        bleed_mm: 0.0,
        safe_mm: 5.0,
    },
    Preset {
        key: "mug",
        label: "Taza",
        detail: "8.25 × 3.85 in · 300 dpi",
        width: 2475.0,
        height: 1155.0,
        dpi: 300.0,
        bleed_mm: 0.0,
        safe_mm: 3.0,
    },
];

pub const DEFAULT_PRESET_INDEX: usize = 0;

pub fn default_document() -> Document {
    Document::from_preset(&PRESETS[DEFAULT_PRESET_INDEX])
}
