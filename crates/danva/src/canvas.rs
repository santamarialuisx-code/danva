//! Canvas painting and screen/document coordinate conversion.

use std::collections::HashMap;
use std::sync::Arc;

use danva_core::{
    AssetId, Document, GuideOrientation, Node, NodeContent, NodeId, Point as DocPoint, Rect,
    ResizeHandle, Rgba8, ShapeKind, SnapGuide,
};
use gpui::{
    Bounds, Corners, CursorStyle, Path, PathBuilder, Pixels, Point, RenderImage, Rgba, Window,
    point, px, quad, rgb, rgba, size,
};

use crate::theme;

#[derive(Clone, Copy, Debug)]
pub struct Viewport {
    pub zoom: f32,
    /// Offset from the canvas origin to the document origin, in screen pixels.
    pub pan: Point<Pixels>,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan: point(px(0.0), px(0.0)),
        }
    }
}

impl Viewport {
    /// Fit the whole page in the canvas with a comfortable margin.
    pub fn fit(bounds: Bounds<Pixels>, doc_width: f32, doc_height: f32) -> Self {
        let width = bounds.size.width.as_f32();
        let height = bounds.size.height.as_f32();
        let margin = (width.min(height) * 0.06).clamp(16.0, 56.0);
        let available_width = (width - margin * 2.0).max(1.0);
        let available_height = (height - margin * 2.0).max(1.0);

        let zoom = (available_width / doc_width.max(1.0))
            .min(available_height / doc_height.max(1.0))
            .clamp(0.02, 1.0);

        let pan_x = (width - doc_width * zoom) / 2.0;
        let pan_y = (height - doc_height * zoom) / 2.0;
        Self {
            zoom,
            pan: point(px(pan_x), px(pan_y)),
        }
    }

    pub fn doc_to_screen_rect(self, rect: Rect, canvas_origin: Point<Pixels>) -> Bounds<Pixels> {
        Bounds::new(
            point(
                px(canvas_origin.x.as_f32() + self.pan.x.as_f32() + rect.x * self.zoom),
                px(canvas_origin.y.as_f32() + self.pan.y.as_f32() + rect.y * self.zoom),
            ),
            size(
                px(rect.width.max(0.0) * self.zoom),
                px(rect.height.max(0.0) * self.zoom),
            ),
        )
    }

    pub fn doc_to_screen_point(
        self,
        point_in_doc: DocPoint,
        canvas_origin: Point<Pixels>,
    ) -> Point<Pixels> {
        point(
            px(canvas_origin.x.as_f32() + self.pan.x.as_f32() + point_in_doc.x * self.zoom),
            px(canvas_origin.y.as_f32() + self.pan.y.as_f32() + point_in_doc.y * self.zoom),
        )
    }

    pub fn screen_to_doc(self, screen: Point<Pixels>, canvas_origin: Point<Pixels>) -> DocPoint {
        DocPoint::new(
            (screen.x.as_f32() - canvas_origin.x.as_f32() - self.pan.x.as_f32()) / self.zoom,
            (screen.y.as_f32() - canvas_origin.y.as_f32() - self.pan.y.as_f32()) / self.zoom,
        )
    }
}

#[derive(Clone, Copy, Debug)]
pub struct DraftShape {
    pub rect: Rect,
    pub kind: ShapeKind,
}

#[derive(Clone, Debug)]
pub struct CanvasSnapshot {
    pub doc: Document,
    pub images: HashMap<AssetId, Arc<RenderImage>>,
    pub selection: Option<NodeId>,
    pub hover_node: Option<NodeId>,
    pub hover_handle: Option<ResizeHandle>,
    pub draft: Option<DraftShape>,
    pub guides: Vec<SnapGuide>,
    pub show_print_guides: bool,
}

pub fn paint(
    snapshot: &CanvasSnapshot,
    bounds: Bounds<Pixels>,
    viewport: Viewport,
    window: &mut Window,
) {
    let origin = bounds.origin;

    paint_dot_grid(bounds, window);

    let page = viewport.doc_to_screen_rect(snapshot.doc.page_rect(), origin);
    paint_page_shadow(page, window);
    window.paint_quad(quad(
        page,
        px(0.0),
        rgba_to_gpui(snapshot.doc.background),
        px(0.0),
        clear(),
        Default::default(),
    ));
    window.paint_quad(quad(
        page,
        px(0.0),
        clear(),
        px(1.0),
        rgb(0x3B3B46).alpha(0.75),
        Default::default(),
    ));

    for node in &snapshot.doc.nodes {
        if node.visible {
            paint_node(node, &snapshot.images, viewport, origin, bounds, window);
        }
    }

    if let Some(draft) = snapshot.draft {
        paint_draft(draft, viewport, origin, window);
    }

    if snapshot.show_print_guides {
        paint_print_guides(&snapshot.doc, viewport, origin, window);
    }

    if let Some(hover) = snapshot.hover_node
        && Some(hover) != snapshot.selection
        && let Some(node) = snapshot.doc.node(hover)
    {
        paint_outline(
            viewport.doc_to_screen_rect(node.rect, origin),
            rgb(theme::ACCENT).alpha(0.55),
            1.0,
            window,
        );
    }

    if let Some(selection) = snapshot.selection
        && let Some(node) = snapshot.doc.node(selection)
    {
        paint_selection(node.rect, viewport, origin, snapshot.hover_handle, window);
    }

    for guide in &snapshot.guides {
        paint_guide(*guide, bounds, viewport, origin, window);
    }
}

fn paint_node(
    node: &Node,
    images: &HashMap<AssetId, Arc<RenderImage>>,
    viewport: Viewport,
    origin: Point<Pixels>,
    canvas_bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    let node_bounds = viewport.doc_to_screen_rect(node.rect, origin);
    match &node.content {
        NodeContent::Shape { kind, fill } => match *kind {
            ShapeKind::Rectangle { corner_radius } => {
                let radius = (corner_radius * viewport.zoom).clamp(
                    0.0,
                    node_bounds
                        .size
                        .width
                        .as_f32()
                        .min(node_bounds.size.height.as_f32())
                        / 2.0,
                );
                window.paint_quad(quad(
                    node_bounds,
                    px(radius),
                    rgba_to_gpui(*fill),
                    px(0.0),
                    clear(),
                    Default::default(),
                ));
            }
            ShapeKind::Ellipse => {
                if let Some(path) = ellipse_path(node_bounds) {
                    window.paint_path(path, rgba_to_gpui(*fill));
                }
            }
        },
        NodeContent::Image(image) => {
            if let Some(render) = images.get(&image.asset) {
                let _ = window.paint_image(
                    canvas_bounds,
                    node_bounds,
                    Corners::default(),
                    render.clone(),
                    0,
                    false,
                );
            }
        }
    }
}

fn paint_draft(draft: DraftShape, viewport: Viewport, origin: Point<Pixels>, window: &mut Window) {
    let bounds = viewport.doc_to_screen_rect(draft.rect, origin);
    let fill = rgb(theme::ACCENT).alpha(0.22);
    match draft.kind {
        ShapeKind::Rectangle { .. } => {
            window.paint_quad(quad(
                bounds,
                px(0.0),
                fill,
                px(1.0),
                rgb(theme::ACCENT),
                Default::default(),
            ));
        }
        ShapeKind::Ellipse => {
            if let Some(path) = ellipse_path(bounds) {
                window.paint_path(path, fill);
            }
            paint_outline(bounds, rgb(theme::ACCENT).alpha(0.9), 1.0, window);
        }
    }
}

fn paint_page_shadow(page: Bounds<Pixels>, window: &mut Window) {
    let color = rgb(0x000000).alpha(0.20);
    for offset in [18.0, 10.0, 4.0] {
        let shadow = Bounds::new(point(page.origin.x, page.origin.y + px(offset)), page.size);
        window.paint_quad(quad(
            shadow,
            px(0.0),
            color,
            px(0.0),
            clear(),
            Default::default(),
        ));
    }
}

fn paint_dot_grid(bounds: Bounds<Pixels>, window: &mut Window) {
    const STEP: f32 = 32.0;
    const DOT: f32 = 1.5;
    let origin_x = bounds.origin.x.as_f32();
    let origin_y = bounds.origin.y.as_f32();
    let width = bounds.size.width.as_f32();
    let height = bounds.size.height.as_f32();
    let color = rgb(0x1A1A22);

    let mut y = 12.0;
    while y < height {
        let mut x = 12.0;
        while x < width {
            window.paint_quad(quad(
                Bounds::new(
                    point(px(origin_x + x), px(origin_y + y)),
                    size(px(DOT), px(DOT)),
                ),
                px(0.0),
                color,
                px(0.0),
                clear(),
                Default::default(),
            ));
            x += STEP;
        }
        y += STEP;
    }
}

fn paint_print_guides(
    doc: &Document,
    viewport: Viewport,
    origin: Point<Pixels>,
    window: &mut Window,
) {
    if doc.bleed_mm > 0.0 {
        let bleed = doc.bleed_px();
        let rect = Rect::new(
            -bleed,
            -bleed,
            doc.width + bleed * 2.0,
            doc.height + bleed * 2.0,
        );
        dashed_rect(
            window,
            viewport.doc_to_screen_rect(rect, origin),
            rgb(theme::BLEED).alpha(0.85),
        );
    }

    if doc.safe_mm > 0.0 {
        let safe = doc.safe_px();
        if doc.width > safe * 2.0 && doc.height > safe * 2.0 {
            let rect = Rect::new(safe, safe, doc.width - safe * 2.0, doc.height - safe * 2.0);
            dashed_rect(
                window,
                viewport.doc_to_screen_rect(rect, origin),
                rgb(theme::SAFE).alpha(0.7),
            );
        }
    }
}

fn paint_selection(
    rect: Rect,
    viewport: Viewport,
    origin: Point<Pixels>,
    hover_handle: Option<ResizeHandle>,
    window: &mut Window,
) {
    let bounds = viewport.doc_to_screen_rect(rect, origin);
    paint_outline(bounds, rgb(theme::ACCENT), 1.5, window);

    for (handle, position) in handle_positions(rect, viewport, origin) {
        let hovered = hover_handle == Some(handle);
        let size_px = if hovered { 9.0 } else { 8.0 };
        let handle_bounds = Bounds::new(
            point(
                px(position.x.as_f32() - size_px / 2.0),
                px(position.y.as_f32() - size_px / 2.0),
            ),
            size(px(size_px), px(size_px)),
        );
        let (background, border) = if hovered {
            (rgb(theme::ACCENT), rgb(0xFFFFFF))
        } else {
            (rgb(0xFFFFFF), rgb(theme::ACCENT))
        };
        window.paint_quad(quad(
            handle_bounds,
            px(1.0),
            background,
            px(1.0),
            border,
            Default::default(),
        ));
    }
}

fn paint_guide(
    guide: SnapGuide,
    bounds: Bounds<Pixels>,
    viewport: Viewport,
    origin: Point<Pixels>,
    window: &mut Window,
) {
    let color = rgb(theme::SNAP);
    match guide.orientation {
        GuideOrientation::Vertical => {
            let p = viewport.doc_to_screen_point(DocPoint::new(guide.position, 0.0), origin);
            window.paint_quad(quad(
                Bounds::new(
                    point(p.x, bounds.origin.y),
                    size(px(1.0), bounds.size.height),
                ),
                px(0.0),
                color,
                px(0.0),
                clear(),
                Default::default(),
            ));
        }
        GuideOrientation::Horizontal => {
            let p = viewport.doc_to_screen_point(DocPoint::new(0.0, guide.position), origin);
            window.paint_quad(quad(
                Bounds::new(
                    point(bounds.origin.x, p.y),
                    size(bounds.size.width, px(1.0)),
                ),
                px(0.0),
                color,
                px(0.0),
                clear(),
                Default::default(),
            ));
        }
    }
}

fn paint_outline(bounds: Bounds<Pixels>, color: Rgba, width: f32, window: &mut Window) {
    window.paint_quad(quad(
        bounds,
        px(0.0),
        clear(),
        px(width),
        color,
        Default::default(),
    ));
}

fn dashed_rect(window: &mut Window, bounds: Bounds<Pixels>, color: Rgba) {
    let mut builder = PathBuilder::stroke(px(1.0));
    builder = builder.dash_array(&[px(5.0), px(4.0)]);
    builder.move_to(bounds.origin);
    builder.line_to(bounds.top_right());
    builder.line_to(bounds.bottom_right());
    builder.line_to(bounds.bottom_left());
    builder.close();
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn ellipse_path(bounds: Bounds<Pixels>) -> Option<Path> {
    let center_x = bounds.origin.x.as_f32() + bounds.size.width.as_f32() / 2.0;
    let center_y = bounds.origin.y.as_f32() + bounds.size.height.as_f32() / 2.0;
    let radius_x = bounds.size.width.as_f32() / 2.0;
    let radius_y = bounds.size.height.as_f32() / 2.0;
    if radius_x <= 0.0 || radius_y <= 0.0 {
        return None;
    }

    let mut builder = PathBuilder::fill();
    builder.move_to(point(px(center_x + radius_x), px(center_y)));
    builder.arc_to(
        point(px(radius_x), px(radius_y)),
        px(0.0),
        false,
        true,
        point(px(center_x - radius_x), px(center_y)),
    );
    builder.arc_to(
        point(px(radius_x), px(radius_y)),
        px(0.0),
        false,
        true,
        point(px(center_x + radius_x), px(center_y)),
    );
    builder.close();
    builder.build().ok()
}

pub fn handle_positions(
    rect: Rect,
    viewport: Viewport,
    origin: Point<Pixels>,
) -> [(ResizeHandle, Point<Pixels>); 8] {
    let bounds = viewport.doc_to_screen_rect(rect, origin);
    let left = bounds.origin.x.as_f32();
    let top = bounds.origin.y.as_f32();
    let right = left + bounds.size.width.as_f32();
    let bottom = top + bounds.size.height.as_f32();
    let center_x = (left + right) / 2.0;
    let center_y = (top + bottom) / 2.0;

    [
        (ResizeHandle::NorthWest, point(px(left), px(top))),
        (ResizeHandle::North, point(px(center_x), px(top))),
        (ResizeHandle::NorthEast, point(px(right), px(top))),
        (ResizeHandle::East, point(px(right), px(center_y))),
        (ResizeHandle::SouthEast, point(px(right), px(bottom))),
        (ResizeHandle::South, point(px(center_x), px(bottom))),
        (ResizeHandle::SouthWest, point(px(left), px(bottom))),
        (ResizeHandle::West, point(px(left), px(center_y))),
    ]
}

pub fn hit_handle(
    rect: Rect,
    mouse: Point<Pixels>,
    viewport: Viewport,
    origin: Point<Pixels>,
) -> Option<ResizeHandle> {
    const RADIUS: f32 = 7.0;
    handle_positions(rect, viewport, origin)
        .into_iter()
        .find_map(|(handle, position)| {
            let dx = (mouse.x.as_f32() - position.x.as_f32()).abs();
            let dy = (mouse.y.as_f32() - position.y.as_f32()).abs();
            (dx <= RADIUS && dy <= RADIUS).then_some(handle)
        })
}

pub fn cursor_for_handle(handle: ResizeHandle) -> CursorStyle {
    match handle {
        ResizeHandle::NorthWest | ResizeHandle::SouthEast => CursorStyle::ResizeUpLeftDownRight,
        ResizeHandle::NorthEast | ResizeHandle::SouthWest => CursorStyle::ResizeUpRightDownLeft,
        ResizeHandle::North | ResizeHandle::South => CursorStyle::ResizeUpDown,
        ResizeHandle::East | ResizeHandle::West => CursorStyle::ResizeLeftRight,
    }
}

pub fn rgba_to_gpui(color: Rgba8) -> gpui::Rgba {
    rgba(
        ((color.r as u32) << 24)
            | ((color.g as u32) << 16)
            | ((color.b as u32) << 8)
            | color.a as u32,
    )
}

fn clear() -> Rgba {
    rgb(0x000000).alpha(0.0)
}
