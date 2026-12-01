use gpui::{Path, PathBuilder, Pixels, Point, point, px};

use crate::agent_map::flow::{Flow, dashes};

const FLOW_WIDTH: f32 = 1.5;
pub(super) const FLOW_ALPHA: f32 = 0.85;

/// The dashes of a marching line between two window points, as one path; none for a line with no length.
pub(super) fn flow_path(
    from: Point<Pixels>,
    to: Point<Pixels>,
    flow: Flow,
    phase: f32,
) -> Option<Path> {
    let mut start = from;
    let mut end = to;
    if flow == Flow::Backward {
        start = to;
        end = from;
    }
    let dx = f32::from(end.x - start.x);
    let dy = f32::from(end.y - start.y);
    let length = dx.hypot(dy);
    if length <= 0.0 {
        return None;
    }
    let along = (dx / length, dy / length);
    let mut builder = PathBuilder::stroke(px(FLOW_WIDTH));
    for (near, far) in dashes(length, phase) {
        let near_offset = point(px(along.0 * near), px(along.1 * near));
        let far_offset = point(px(along.0 * far), px(along.1 * far));
        builder.move_to(start + near_offset);
        builder.line_to(start + far_offset);
    }
    builder.build().ok()
}
