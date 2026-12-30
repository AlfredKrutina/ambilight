//! Live overlay geometry in physical pixels. No corner crosses, no grid.

use crate::scan::{Edge, ScanMargins, SideMargin};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverlayMonitorGeom {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SideEdges {
    pub outer: i32,
    pub inner: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverlayEdges {
    pub monitor: OverlayMonitorGeom,
    pub top: SideEdges,
    pub right: SideEdges,
    pub bottom: SideEdges,
    pub left: SideEdges,
}

fn px(pct: f32, dim: i32) -> i32 {
    ((pct / 100.0) * dim.max(1) as f32).round() as i32
}

fn side_edges(side: SideMargin, dim: i32, from_end: bool, origin: i32) -> SideEdges {
    let off = px(side.offset_pct, dim).clamp(0, dim.max(0));
    let depth = px(side.depth_pct, dim).clamp(1, dim.max(1));
    if from_end {
        let outer = origin + dim - off;
        let inner = (outer - depth).max(origin);
        SideEdges { outer, inner }
    } else {
        let outer = origin + off;
        let inner = (outer + depth).min(origin + dim);
        SideEdges { outer, inner }
    }
}

/// `dpi_scale` is stored for mixed-DPI bookkeeping; geometry uses physical pixels.
pub fn overlay_edges(
    monitor: OverlayMonitorGeom,
    margins: ScanMargins,
    _dpi_scale: f32,
) -> OverlayEdges {
    OverlayEdges {
        monitor,
        top: side_edges(margins.top, monitor.h, false, monitor.y),
        bottom: side_edges(margins.bottom, monitor.h, true, monitor.y),
        left: side_edges(margins.left, monitor.w, false, monitor.x),
        right: side_edges(margins.right, monitor.w, true, monitor.x),
    }
}

pub fn highlight_side(name: &str) -> Option<Edge> {
    match name {
        "top" => Some(Edge::Top),
        "right" => Some(Edge::Right),
        "bottom" => Some(Edge::Bottom),
        "left" => Some(Edge::Left),
        _ => None,
    }
}

/// Overlay never draws corner crosses or a full-screen grid.
pub fn overlay_draws_corner_crosses() -> bool {
    false
}

pub fn overlay_draws_grid() -> bool {
    false
}
