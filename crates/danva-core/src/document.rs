//! The document model. Nodes are stored in a single back-to-front list.

use crate::asset::AssetId;
use crate::color::Rgba8;
use crate::geometry::{Point, Rect};
use crate::presets::Preset;

pub type NodeId = u64;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ShapeKind {
    Rectangle { corner_radius: f32 },
    Ellipse,
}

impl ShapeKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Rectangle { .. } => "Rectángulo",
            Self::Ellipse => "Elipse",
        }
    }

    pub const fn glyph(self) -> &'static str {
        match self {
            Self::Rectangle { .. } => "▭",
            Self::Ellipse => "◯",
        }
    }

    pub fn contains(self, rect: Rect, point: Point) -> bool {
        match self {
            Self::Rectangle { .. } => rect.contains(point),
            Self::Ellipse => {
                let rx = rect.width * 0.5;
                let ry = rect.height * 0.5;
                if rx <= 0.0 || ry <= 0.0 {
                    return false;
                }
                let center = rect.center();
                let nx = (point.x - center.x) / rx;
                let ny = (point.y - center.y) / ry;
                nx * nx + ny * ny <= 1.0
            }
        }
    }

    pub fn corner_radius(self) -> f32 {
        match self {
            Self::Rectangle { corner_radius } => corner_radius,
            Self::Ellipse => 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImageContent {
    /// The asset currently displayed (original or an AI-derived version).
    pub asset: AssetId,
    /// Original asset, kept when `asset` is an AI-derived result.
    pub original: Option<AssetId>,
    /// Optional alpha mask for refinement and background removal.
    pub mask: Option<AssetId>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum NodeContent {
    Shape { kind: ShapeKind, fill: Rgba8 },
    Image(ImageContent),
}

impl NodeContent {
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Shape { kind, .. } => kind.label(),
            Self::Image(_) => "Imagen",
        }
    }

    pub const fn glyph(&self) -> &'static str {
        match self {
            Self::Shape { kind, .. } => kind.glyph(),
            Self::Image(_) => "▣",
        }
    }

    pub fn contains(&self, rect: Rect, point: Point) -> bool {
        match self {
            Self::Shape { kind, .. } => kind.contains(rect, point),
            Self::Image(_) => rect.contains(point),
        }
    }

    pub fn fill(&self) -> Option<Rgba8> {
        match self {
            Self::Shape { fill, .. } => Some(*fill),
            Self::Image(_) => None,
        }
    }

    pub fn shape_kind(&self) -> Option<ShapeKind> {
        match self {
            Self::Shape { kind, .. } => Some(*kind),
            Self::Image(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub id: NodeId,
    pub name: String,
    pub content: NodeContent,
    pub rect: Rect,
    pub visible: bool,
}

impl Node {
    pub fn label(&self) -> &'static str {
        self.content.label()
    }

    pub fn glyph(&self) -> &'static str {
        self.content.glyph()
    }

    pub fn contains(&self, point: Point) -> bool {
        self.content.contains(self.rect, point)
    }

    pub fn fill(&self) -> Option<Rgba8> {
        self.content.fill()
    }

    pub fn shape_kind(&self) -> Option<ShapeKind> {
        self.content.shape_kind()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    pub name: String,
    pub width: f32,
    pub height: f32,
    pub dpi: f32,
    /// Bleed in millimetres. This lives outside the trimmed page.
    pub bleed_mm: f32,
    /// Minimum safe distance from the trim edge, in millimetres.
    pub safe_mm: f32,
    pub background: Rgba8,
    /// Back-to-front paint order. The last node is on top.
    pub nodes: Vec<Node>,
    next_id: NodeId,
}

impl Document {
    pub fn new(width: f32, height: f32, dpi: f32) -> Self {
        Self {
            name: "Sin título".to_string(),
            width: width.max(1.0),
            height: height.max(1.0),
            dpi: dpi.max(1.0),
            bleed_mm: 0.0,
            safe_mm: 0.0,
            background: Rgba8::WHITE,
            nodes: Vec::new(),
            next_id: 1,
        }
    }

    pub fn from_preset(preset: &Preset) -> Self {
        let mut document = Self::new(preset.width, preset.height, preset.dpi);
        document.bleed_mm = preset.bleed_mm;
        document.safe_mm = preset.safe_mm;
        document
    }

    pub fn apply_preset(&mut self, preset: &Preset) {
        self.width = preset.width.max(1.0);
        self.height = preset.height.max(1.0);
        self.dpi = preset.dpi.max(1.0);
        self.bleed_mm = preset.bleed_mm;
        self.safe_mm = preset.safe_mm;
    }

    pub fn page_rect(&self) -> Rect {
        Rect::new(0.0, 0.0, self.width, self.height)
    }

    pub fn page_center(&self) -> Point {
        self.page_rect().center()
    }

    pub fn physical_size_mm(&self) -> (f32, f32) {
        (self.px_to_mm(self.width), self.px_to_mm(self.height))
    }

    pub fn px_to_mm(&self, px: f32) -> f32 {
        px / self.dpi.max(1.0) * 25.4
    }

    pub fn mm_to_px(&self, mm: f32) -> f32 {
        mm / 25.4 * self.dpi.max(1.0)
    }

    pub fn bleed_px(&self) -> f32 {
        self.mm_to_px(self.bleed_mm)
    }

    pub fn safe_px(&self) -> f32 {
        self.mm_to_px(self.safe_mm)
    }

    pub fn add_rect(&mut self, rect: Rect, fill: Rgba8) -> NodeId {
        self.add_shape(ShapeKind::Rectangle { corner_radius: 0.0 }, rect, fill)
    }

    pub fn add_ellipse(&mut self, rect: Rect, fill: Rgba8) -> NodeId {
        self.add_shape(ShapeKind::Ellipse, rect, fill)
    }

    pub fn add_shape(&mut self, kind: ShapeKind, rect: Rect, fill: Rgba8) -> NodeId {
        let id = self.next_id;
        self.next_id += 1;
        let rect = rect.normalized().clamp_min_size(1.0);
        self.nodes.push(Node {
            id,
            name: format!("{} {}", kind.label(), id),
            content: NodeContent::Shape { kind, fill },
            rect,
            visible: true,
        });
        id
    }

    /// Add an imported image node. The asset itself lives in the UI asset store.
    pub fn add_image(&mut self, asset: AssetId, rect: Rect, name: String) -> NodeId {
        let id = self.next_id;
        self.next_id += 1;
        let rect = rect.normalized().clamp_min_size(1.0);
        let name = if name.trim().is_empty() {
            format!("Imagen {id}")
        } else {
            name
        };
        self.nodes.push(Node {
            id,
            name,
            content: NodeContent::Image(ImageContent {
                asset,
                original: None,
                mask: None,
            }),
            rect,
            visible: true,
        });
        id
    }

    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.iter().find(|node| node.id == id)
    }

    pub fn node_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.nodes.iter_mut().find(|node| node.id == id)
    }

    pub fn node_index(&self, id: NodeId) -> Option<usize> {
        self.nodes.iter().position(|node| node.id == id)
    }

    pub fn remove_node(&mut self, id: NodeId) -> Option<Node> {
        let index = self.node_index(id)?;
        Some(self.nodes.remove(index))
    }

    pub fn duplicate_node(&mut self, id: NodeId) -> Option<NodeId> {
        let index = self.node_index(id)?;
        let mut copy = self.nodes[index].clone();
        copy.id = self.next_id;
        self.next_id += 1;
        copy.name = format!("{} {}", copy.content.label(), copy.id);
        copy.rect = copy.rect.translate(24.0, 24.0);
        let new_id = copy.id;
        self.nodes.insert(index + 1, copy);
        Some(new_id)
    }

    pub fn bring_forward(&mut self, id: NodeId) -> bool {
        let Some(index) = self.node_index(id) else {
            return false;
        };
        if index + 1 >= self.nodes.len() {
            return false;
        }
        self.nodes.swap(index, index + 1);
        true
    }

    pub fn send_backward(&mut self, id: NodeId) -> bool {
        let Some(index) = self.node_index(id) else {
            return false;
        };
        if index == 0 {
            return false;
        }
        self.nodes.swap(index, index - 1);
        true
    }

    pub fn bring_to_front(&mut self, id: NodeId) -> bool {
        let Some(index) = self.node_index(id) else {
            return false;
        };
        if index + 1 == self.nodes.len() {
            return false;
        }
        let node = self.nodes.remove(index);
        self.nodes.push(node);
        true
    }

    pub fn send_to_back(&mut self, id: NodeId) -> bool {
        let Some(index) = self.node_index(id) else {
            return false;
        };
        if index == 0 {
            return false;
        }
        let node = self.nodes.remove(index);
        self.nodes.insert(0, node);
        true
    }

    pub fn topmost_at(&self, point: Point) -> Option<NodeId> {
        self.nodes
            .iter()
            .rev()
            .find(|node| node.visible && node.contains(point))
            .map(|node| node.id)
    }

    pub fn visible_rects_except(&self, id: NodeId) -> Vec<Rect> {
        self.nodes
            .iter()
            .filter(|node| node.visible && node.id != id)
            .map(|node| node.rect)
            .collect()
    }

    pub fn clear_nodes(&mut self) {
        self.nodes.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> Document {
        Document::new(1000.0, 1000.0, 300.0)
    }

    #[test]
    fn adding_shapes_assigns_names_and_ids() {
        let mut document = doc();
        let first = document.add_rect(Rect::new(10.0, 10.0, 100.0, 50.0), Rgba8::WHITE);
        let second = document.add_ellipse(Rect::new(50.0, 50.0, 80.0, 80.0), Rgba8::BLACK);
        assert_eq!(first, 1);
        assert_eq!(second, 2);
        assert_eq!(document.node(first).unwrap().name, "Rectángulo 1");
        assert_eq!(document.node(second).unwrap().name, "Elipse 2");
        assert_eq!(
            document.node(first).unwrap().shape_kind(),
            Some(ShapeKind::Rectangle { corner_radius: 0.0 })
        );
    }

    #[test]
    fn adding_an_image_keeps_the_asset_id() {
        let mut document = doc();
        let asset = AssetId::new("asset-hash");
        let id = document.add_image(
            asset.clone(),
            Rect::new(10.0, 10.0, 200.0, 100.0),
            "foto".into(),
        );
        let node = document.node(id).unwrap();
        assert_eq!(node.name, "foto");
        assert_eq!(node.label(), "Imagen");
        assert_eq!(node.glyph(), "▣");
        assert_eq!(
            node.content,
            NodeContent::Image(ImageContent {
                asset,
                original: None,
                mask: None,
            })
        );
    }

    #[test]
    fn images_hit_test_with_their_bounds() {
        let mut document = doc();
        let asset = AssetId::new("asset-hash");
        let id = document.add_image(asset, Rect::new(50.0, 50.0, 100.0, 50.0), "foto".into());
        assert_eq!(document.topmost_at(Point::new(60.0, 60.0)), Some(id));
        assert_eq!(document.topmost_at(Point::new(10.0, 10.0)), None);
    }

    #[test]
    fn topmost_shape_wins_and_hidden_shapes_are_ignored() {
        let mut document = doc();
        let bottom = document.add_rect(Rect::new(0.0, 0.0, 100.0, 100.0), Rgba8::WHITE);
        let top = document.add_rect(Rect::new(0.0, 0.0, 100.0, 100.0), Rgba8::BLACK);

        assert_eq!(document.topmost_at(Point::new(50.0, 50.0)), Some(top));
        document.node_mut(top).unwrap().visible = false;
        assert_eq!(document.topmost_at(Point::new(50.0, 50.0)), Some(bottom));
    }

    #[test]
    fn ellipse_hit_testing_uses_the_actual_shape() {
        let mut document = doc();
        let id = document.add_ellipse(Rect::new(0.0, 0.0, 100.0, 100.0), Rgba8::WHITE);
        assert_eq!(document.topmost_at(Point::new(50.0, 50.0)), Some(id));
        assert_eq!(document.topmost_at(Point::new(2.0, 2.0)), None);
    }

    #[test]
    fn duplicate_inserts_above_and_offsets() {
        let mut document = doc();
        let id = document.add_rect(Rect::new(10.0, 20.0, 30.0, 40.0), Rgba8::WHITE);
        let copy = document.duplicate_node(id).unwrap();
        assert_eq!(document.nodes.len(), 2);
        assert_eq!(document.nodes[0].id, id);
        assert_eq!(document.nodes[1].id, copy);
        assert_eq!(
            document.node(copy).unwrap().rect,
            Rect::new(34.0, 44.0, 30.0, 40.0)
        );
    }

    #[test]
    fn duplicating_an_image_reuses_its_asset() {
        let mut document = doc();
        let asset = AssetId::new("asset-hash");
        let id = document.add_image(
            asset.clone(),
            Rect::new(10.0, 20.0, 30.0, 40.0),
            "foto".into(),
        );
        let copy = document.duplicate_node(id).unwrap();
        let copied = document.node(copy).unwrap();
        assert_eq!(
            copied.content,
            NodeContent::Image(ImageContent {
                asset,
                original: None,
                mask: None,
            })
        );
    }

    #[test]
    fn duplicating_an_image_preserves_its_mask() {
        let mut document = doc();
        let asset = AssetId::new("asset-hash");
        let mask = AssetId::new("mask-hash");
        let id = document.add_image(asset, Rect::new(10.0, 20.0, 30.0, 40.0), "foto".into());

        if let Some(node) = document.node_mut(id)
            && let NodeContent::Image(image) = &mut node.content
        {
            image.mask = Some(mask.clone());
        }

        let copy = document.duplicate_node(id).unwrap();
        match &document.node(copy).unwrap().content {
            NodeContent::Image(image) => assert_eq!(image.mask, Some(mask)),
            _ => panic!("expected image content"),
        }
    }

    #[test]
    fn reordering_respects_the_list() {
        let mut document = doc();
        let _first = document.add_rect(Rect::new(0.0, 0.0, 10.0, 10.0), Rgba8::WHITE);
        let second = document.add_rect(Rect::new(0.0, 0.0, 10.0, 10.0), Rgba8::WHITE);
        assert!(document.send_backward(second));
        assert_eq!(document.nodes[0].id, second);
        assert!(document.bring_to_front(second));
        assert_eq!(document.nodes.last().unwrap().id, second);
        assert!(document.send_to_back(second));
        assert_eq!(document.nodes[0].id, second);
    }

    #[test]
    fn applying_a_preset_keeps_content() {
        let mut document = doc();
        document.add_rect(Rect::new(0.0, 0.0, 10.0, 10.0), Rgba8::WHITE);
        let preset = crate::presets::PRESETS[2];
        document.apply_preset(&preset);
        assert_eq!(document.width, preset.width);
        assert_eq!(document.height, preset.height);
        assert_eq!(document.nodes.len(), 1);
    }

    #[test]
    fn millimetre_conversion_is_symmetric() {
        let document = doc();
        let px = document.mm_to_px(25.4);
        assert!((px - 300.0).abs() < 0.01);
        assert!((document.px_to_mm(px) - 25.4).abs() < 0.01);
    }
}
