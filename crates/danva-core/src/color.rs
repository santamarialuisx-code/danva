//! A small, serialization-friendly sRGB color type.

/// An 8-bit sRGB color with alpha.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Default for Rgba8 {
    fn default() -> Self {
        Self::WHITE
    }
}

impl Rgba8 {
    pub const TRANSPARENT: Self = Self::new(0, 0, 0, 0);
    pub const WHITE: Self = Self::new(255, 255, 255, 255);
    pub const BLACK: Self = Self::new(0, 0, 0, 255);

    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// `0xRRGGBB`, fully opaque.
    pub const fn rgb(hex: u32) -> Self {
        Self {
            r: ((hex >> 16) & 0xFF) as u8,
            g: ((hex >> 8) & 0xFF) as u8,
            b: (hex & 0xFF) as u8,
            a: 255,
        }
    }

    /// `0xRRGGBBAA`.
    pub const fn rgba(hex: u32) -> Self {
        Self {
            r: ((hex >> 24) & 0xFF) as u8,
            g: ((hex >> 16) & 0xFF) as u8,
            b: ((hex >> 8) & 0xFF) as u8,
            a: (hex & 0xFF) as u8,
        }
    }

    pub const fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    pub fn is_transparent(self) -> bool {
        self.a == 0
    }
}

/// Default color palette shown in the inspector.
pub const PALETTE: [Rgba8; 8] = [
    Rgba8::rgb(0xFFFFFF),
    Rgba8::rgb(0x18181B),
    Rgba8::rgb(0x8B6CFF),
    Rgba8::rgb(0xFF6B6B),
    Rgba8::rgb(0xFFB84D),
    Rgba8::rgb(0x4ADE80),
    Rgba8::rgb(0x38BDF8),
    Rgba8::rgb(0xF472B6),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_round_trips_hex() {
        assert_eq!(Rgba8::rgb(0x8B6CFF).to_hex(), "#8B6CFF");
        assert_eq!(Rgba8::rgba(0x11223344).a, 0x44);
    }
}
