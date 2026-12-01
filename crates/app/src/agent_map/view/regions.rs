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

type WindowCorner = (Point<Pixels>, Point<Pixels>, Point<Pixels>);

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
        let mut corners = Vec::new();
        for corner in &group.outline {
            let enter = window_point(camera, corner.enter, origin);
            let at = window_point(camera, corner.at, origin);
            let leave = window_point(camera, corner.leave, origin);
            corners.push((enter, at, leave));
        }

        // The outline is drawn wider in the edge colour first, so the fill leaves a thin edge around it.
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
            paint_outline(window, &corners, 2.0 * padding, pass.colour);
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

fn trace_outline(builder: &mut PathBuilder, corners: &[WindowCorner]) {
    let Some((first, _, _)) = corners.first() else {
        return;
    };
    builder.move_to(*first);
    for (enter, at, leave) in corners {
        builder.line_to(*enter);
        builder.curve_to(*leave, *at);
    }
    builder.close();
}

fn paint_outline(window: &mut Window, corners: &[WindowCorner], stroke_width: f32, colour: Hsla) {
    let mut stroke = round_stroke(stroke_width);
    trace_outline(&mut stroke, corners);
    let mut body = PathBuilder::fill();
    trace_outline(&mut body, corners);
    if let Ok(path) = stroke.build() {
        window.paint_path(path, colour);
    }
    if let Ok(path) = body.build() {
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
