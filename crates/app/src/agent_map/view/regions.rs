use gpui::{
    Div, FontWeight, Hsla, LineCap, LineJoin, ParentElement, PathBuilder, PathStyle, Pixels, Point,
    Rgba, StrokeOptions, Styled, Window, div, px,
};

use super::{DIGEST_SMALLEST_SCALE, MapInput, window_point};
use crate::agent_map::camera::Camera;
use crate::agent_map::groups::{GROUP_LABEL_GAP, GROUP_LABEL_HEIGHT, GROUP_PADDING, SceneGroup};
use crate::agent_map::scene::Scene;
use crate::look::Look;

const GROUP_BORDER: f32 = 1.0;
const GROUP_FILL: f32 = 0.10;
const GROUP_EDGE: f32 = 0.45;
const GROUP_TEXT_SIZE: f32 = 11.0;
// Wider than any name, so the name inside is centred on its point.
const GROUP_LABEL_WIDTH: f32 = 240.0;
const BRIDGE_WIDTH: f32 = 64.0;

struct Pass {
    colour: Hsla,
    border: f32,
}

/// Every tab group's region, painted under the lines.
pub(super) fn paint_regions(
    scene: &Scene,
    camera: Camera,
    look: &Look,
    origin: Point<Pixels>,
    window: &mut Window,
) {
    let ground = mixed(look.panels, look.veil, look.veil.a);
    for group in &scene.groups {
        let ink = look.group_ink(group.place);
        let edge = mixed(ground, ink, GROUP_EDGE);
        let fill = mixed(ground, ink, GROUP_FILL);
        let mut parts = Vec::new();
        for part in &group.parts {
            let mut corners = Vec::new();
            for world in part {
                corners.push(window_point(camera, *world, origin));
            }
            parts.push(corners);
        }
        let mut bridges = Vec::new();
        for (from, to) in &group.bridges {
            let start = window_point(camera, *from, origin);
            let end = window_point(camera, *to, origin);
            bridges.push((start, end));
        }

        // Each shape is drawn wider in the edge colour first, so the fill leaves an edge only around the whole region.
        let edged = Pass {
            colour: edge,
            border: GROUP_BORDER,
        };
        let filled = Pass {
            colour: fill,
            border: 0.0,
        };
        for pass in [edged, filled] {
            let padding = GROUP_PADDING * camera.zoom + pass.border;
            let bridge_width = BRIDGE_WIDTH * camera.zoom + 2.0 * pass.border;
            for corners in &parts {
                paint_part(window, corners, 2.0 * padding, pass.colour);
            }
            for (start, end) in &bridges {
                paint_bridge(window, *start, *end, bridge_width, pass.colour);
            }
        }
    }
}

/// A tab group's name, centred above its region.
pub(super) fn group_label(group: &SceneGroup, input: &MapInput) -> Div {
    let zoom = input.camera.zoom;
    let scale = zoom.clamp(DIGEST_SMALLEST_SCALE, 1.0);
    let (x, y) = input.camera.to_screen(group.label_at);
    let bottom = y - GROUP_PADDING * zoom - GROUP_LABEL_GAP;
    let height = GROUP_LABEL_HEIGHT * scale;
    let width = GROUP_LABEL_WIDTH;
    let name = div()
        .min_w_0()
        .max_w_full()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(group.name.clone());
    div()
        .absolute()
        .left(px(x - width / 2.0))
        .top(px(bottom - height))
        .w(px(width))
        .h(px(height))
        .flex()
        .items_center()
        .justify_center()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(GROUP_TEXT_SIZE * scale))
        .text_color(input.look.group_ink(group.place))
        .child(name)
}

fn round_stroke(width: f32) -> PathBuilder {
    let options = StrokeOptions {
        line_width: width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..StrokeOptions::default()
    };
    PathBuilder::fill().with_style(PathStyle::Stroke(options))
}

fn paint_part(window: &mut Window, corners: &[Point<Pixels>], stroke_width: f32, colour: Hsla) {
    let mut stroke = round_stroke(stroke_width);
    stroke.add_polygon(corners, true);
    let mut body = PathBuilder::fill();
    body.add_polygon(corners, true);
    if let Ok(path) = stroke.build() {
        window.paint_path(path, colour);
    }
    if let Ok(path) = body.build() {
        window.paint_path(path, colour);
    }
}

fn paint_bridge(
    window: &mut Window,
    start: Point<Pixels>,
    end: Point<Pixels>,
    width: f32,
    colour: Hsla,
) {
    let mut line = round_stroke(width);
    line.move_to(start);
    line.line_to(end);
    if let Ok(path) = line.build() {
        window.paint_path(path, colour);
    }
}

fn mixed(under: Hsla, over: Hsla, amount: f32) -> Hsla {
    let below: Rgba = under.into();
    let above: Rgba = over.into();
    let blended = Rgba {
        r: below.r + (above.r - below.r) * amount,
        g: below.g + (above.g - below.g) * amount,
        b: below.b + (above.b - below.b) * amount,
        a: 1.0,
    };
    blended.into()
}
