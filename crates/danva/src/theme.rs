//! Visual language for the Danva shell: a dark studio with a violet accent.

// Chrome
pub const BG: u32 = 0x0C0C10;
pub const WORKSPACE: u32 = 0x09090C;
pub const PANEL: u32 = 0x141419;
pub const PANEL_ALT: u32 = 0x1B1B22;
pub const PANEL_HOVER: u32 = 0x24242D;
pub const BORDER: u32 = 0x262630;
pub const TEXT: u32 = 0xEDEDF2;
pub const MUTED: u32 = 0x8D8D99;
pub const DIM: u32 = 0x5E5E6A;
pub const ACCENT: u32 = 0x8B6CFF;
pub const ACCENT_HOVER: u32 = 0x9D82FF;
pub const ACCENT_SOFT: u32 = 0x261F3D;
pub const DANGER: u32 = 0xFF5D6C;
pub const OK: u32 = 0x4ADE80;
pub const WARN: u32 = 0xFFB84D;
pub const WHITE: u32 = 0xFFFFFF;

// Print and canvas overlays
pub const SNAP: u32 = 0xFF4D8D;
pub const BLEED: u32 = 0xFF7A59;
pub const SAFE: u32 = 0x4ADEDE;

// Layout
pub const TOPBAR_H: f32 = 54.0;
pub const STATUS_H: f32 = 30.0;
pub const RAIL_W: f32 = 54.0;
pub const LEFT_W: f32 = 220.0;
pub const RIGHT_W: f32 = 272.0;

// Shortcuts shown in the UI
pub const HINT: &str =
    "Espacio + arrastrar: mover lienzo   ·   Ctrl + rueda: zoom   ·   V / R / O: herramientas";
