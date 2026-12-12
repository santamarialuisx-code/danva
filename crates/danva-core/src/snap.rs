//! Snapping against the page and the other visible objects.
//!
//! Thresholds are expressed in document pixels. The UI converts its screen
//! threshold to document units by dividing by the current zoom.

use crate::geometry::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeHandle {
    NorthWest,
    North,
    NorthEast,
    East,
    SouthEast,
    South,
    SouthWest,
    West,
}

impl ResizeHandle {
    pub const ALL: [Self; 8] = [
        Self::NorthWest,
        Self::North,
        Self::NorthEast,
        Self::East,
        Self::SouthEast,
        Self::South,
        Self::SouthWest,
        Self::West,
    ];

    pub const fn moves_west(self) -> bool {
        matches!(self, Self::NorthWest | Self::West | Self::SouthWest)
    }

    pub const fn moves_east(self) -> bool {
        matches!(self, Self::NorthEast | Self::East | Self::SouthEast)
    }

    pub const fn moves_north(self) -> bool {
        matches!(self, Self::NorthWest | Self::North | Self::NorthEast)
    }

    pub const fn moves_south(self) -> bool {
        matches!(self, Self::SouthWest | Self::South | Self::SouthEast)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuideOrientation {
    Vertical,
    Horizontal,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapGuide {
    pub orientation: GuideOrientation,
    /// Document-space x for vertical guides, y for horizontal guides.
    pub position: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SnapOutcome {
    pub rect: Rect,
    pub guides: Vec<SnapGuide>,
}

fn candidate_lines(page: Rect, others: &[Rect]) -> (Vec<f32>, Vec<f32>) {
    let mut xs = vec![page.x, page.center().x, page.right()];
    let mut ys = vec![page.y, page.center().y, page.bottom()];
    for rect in others {
        xs.push(rect.x);
        xs.push(rect.center().x);
        xs.push(rect.right());
        ys.push(rect.y);
        ys.push(rect.center().y);
        ys.push(rect.bottom());
    }
    (xs, ys)
}

/// Returns `(moving_edge, target_line)` for the closest pair within the threshold.
fn best_snap(edges: &[f32], candidates: &[f32], threshold: f32) -> Option<(f32, f32)> {
    let mut best: Option<(f32, f32, f32)> = None;
    for &edge in edges {
        for &line in candidates {
            let distance = (line - edge).abs();
            if distance > threshold {
                continue;
            }
            match best {
                Some((best_distance, _, _)) if best_distance <= distance => {}
                _ => best = Some((distance, edge, line)),
            }
        }
    }
    best.map(|(_, edge, line)| (edge, line))
}

/// Snap a translated rectangle. The closest edge of the moving object snaps
/// to a page or object line, independently on each axis.
pub fn snap_move(rect: Rect, others: &[Rect], page: Rect, threshold: f32) -> SnapOutcome {
    let (xs, ys) = candidate_lines(page, others);
    let mut out = rect;
    let mut guides = Vec::new();

    let x_edges = [rect.x, rect.center().x, rect.right()];
    if let Some((edge, line)) = best_snap(&x_edges, &xs, threshold) {
        out.x += line - edge;
        guides.push(SnapGuide {
            orientation: GuideOrientation::Vertical,
            position: line,
        });
    }

    let y_edges = [rect.y, rect.center().y, rect.bottom()];
    if let Some((edge, line)) = best_snap(&y_edges, &ys, threshold) {
        out.y += line - edge;
        guides.push(SnapGuide {
            orientation: GuideOrientation::Horizontal,
            position: line,
        });
    }

    SnapOutcome { rect: out, guides }
}

/// Snap the edges being dragged by a resize handle, preserving the opposite
/// edges and enforcing a minimum size.
pub fn snap_resize(
    rect: Rect,
    handle: ResizeHandle,
    others: &[Rect],
    page: Rect,
    threshold: f32,
    min_size: f32,
) -> SnapOutcome {
    let (xs, ys) = candidate_lines(page, others);
    let mut out = rect;
    let mut guides = Vec::new();

    if handle.moves_west()
        && let Some((_, line)) = best_snap(&[out.x], &xs, threshold)
    {
        let right = out.right();
        if right - line >= min_size {
            out.x = line;
            out.width = right - line;
            guides.push(SnapGuide {
                orientation: GuideOrientation::Vertical,
                position: line,
            });
        }
    }

    if handle.moves_east()
        && let Some((_, line)) = best_snap(&[out.right()], &xs, threshold)
        && line - out.x >= min_size
    {
        out.width = line - out.x;
        guides.push(SnapGuide {
            orientation: GuideOrientation::Vertical,
            position: line,
        });
    }

    if handle.moves_north()
        && let Some((_, line)) = best_snap(&[out.y], &ys, threshold)
    {
        let bottom = out.bottom();
        if bottom - line >= min_size {
            out.y = line;
            out.height = bottom - line;
            guides.push(SnapGuide {
                orientation: GuideOrientation::Horizontal,
                position: line,
            });
        }
    }

    if handle.moves_south()
        && let Some((_, line)) = best_snap(&[out.bottom()], &ys, threshold)
        && line - out.y >= min_size
    {
        out.height = line - out.y;
        guides.push(SnapGuide {
            orientation: GuideOrientation::Horizontal,
            position: line,
        });
    }

    SnapOutcome { rect: out, guides }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Rect {
        Rect::new(0.0, 0.0, 1000.0, 1000.0)
    }

    #[test]
    fn moving_near_page_center_snaps_and_shows_a_guide() {
        let rect = Rect::new(396.0, 100.0, 100.0, 100.0);
        let result = snap_move(rect, &[], page(), 6.0);
        assert_eq!(result.rect.x, 400.0);
        assert_eq!(
            result.guides,
            vec![SnapGuide {
                orientation: GuideOrientation::Vertical,
                position: 500.0
            }]
        );
    }

    #[test]
    fn moving_far_from_lines_does_not_snap() {
        let rect = Rect::new(120.0, 220.0, 30.0, 30.0);
        let result = snap_move(rect, &[], page(), 2.0);
        assert_eq!(result.rect, rect);
        assert!(result.guides.is_empty());
    }

    #[test]
    fn resizing_east_edge_snaps_to_an_object() {
        let other = Rect::new(500.0, 0.0, 100.0, 100.0);
        let rect = Rect::new(0.0, 0.0, 495.0, 100.0);
        let result = snap_resize(rect, ResizeHandle::East, &[other], page(), 6.0, 8.0);
        assert_eq!(result.rect.width, 500.0);
        assert_eq!(
            result.guides,
            vec![SnapGuide {
                orientation: GuideOrientation::Vertical,
                position: 500.0
            }]
        );
    }

    #[test]
    fn resizing_respects_minimum_size() {
        let rect = Rect::new(0.0, 0.0, 400.0, 100.0);
        let result = snap_resize(rect, ResizeHandle::East, &[], page(), 500.0, 8.0);
        assert!(result.rect.width >= 8.0);
    }
}
