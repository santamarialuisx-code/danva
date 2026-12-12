//! Danva's document engine: geometry, shapes, history, presets and snapping.
//!
//! This crate is deliberately UI-agnostic. The gpui frontend paints the
//! document and translates input into small, undoable mutations.

pub mod asset;
pub mod color;
pub mod document;
pub mod geometry;
pub mod history;
pub mod presets;
pub mod snap;

pub use asset::AssetId;
pub use color::{PALETTE, Rgba8};
pub use document::{Document, ImageContent, Node, NodeContent, NodeId, ShapeKind};
pub use geometry::{Point, Rect, Size};
pub use history::History;
pub use presets::{DEFAULT_PRESET_INDEX, PRESETS, Preset};
pub use snap::{GuideOrientation, ResizeHandle, SnapGuide, SnapOutcome, snap_move, snap_resize};
