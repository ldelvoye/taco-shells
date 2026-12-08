use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Canvas, Context, Div, FontWeight, InteractiveElement, IntoElement,
    Length, ParentElement, Path, PathBuilder, Pixels, Point, Stateful, StatefulInteractiveElement,
    Styled, Window, canvas, div, point, px,
};
use taco_protocol::{AgentMap, RowState, TerminalId};

use super::camera::{Camera, DIGEST_ZOOM, LABEL_ZOOM};
use super::flow::{Flow, flow_of};
use super::pills::{
    DIGEST_CHARACTERS, DIGEST_HEIGHT, DIGEST_PADDING_X, DIGEST_RADIUS, DIGEST_SMALLEST_SCALE,
    DIGEST_TEXT_SIZE, pill_reads,
};
use super::scene::{
    BOX_HEIGHT, BOX_MAX_WIDTH, BOX_MIN_WIDTH, BoxKey, CUT_MARK, DOT_SIZE, Scene, SceneBadge,
    SceneBox, SceneDot, SceneLine,
};
use crate::look::{Look, MARK_SIZE};
use crate::terminal_list::sized_state_mark;
use crate::window::{MapPlace, WindowView};

mod controls;
mod flows;
mod full;
mod regions;
mod tooltips;

use controls::{BUTTONS_BAND, map_buttons, with_gestures};
use flows::{FLOW_ALPHA, flow_path};
pub(crate) use full::full_view;
use regions::{group_label, paint_regions};
use tooltips::with_tip;
pub(crate) use tooltips::{badge_tip, box_tip, dot_tip};

pub(crate) const PINNED_HEIGHT: f32 = 190.0;
const SCROLL_ZOOM_STEP: f32 = 1.12;
const MAP_RADIUS: f32 = 8.0;
const SOLID_WIDTH: f32 = 1.0;
const SOLID_ALPHA: f32 = 0.55;
const PILL_LEAST_ALPHA: f32 = 0.6;
const DASHED_WIDTH: f32 = 1.2;
const DASH: f32 = 3.0;
const BOX_RADIUS: f32 = 8.0;
const BOX_PADDING_LEFT: f32 = 10.0;
const BOX_PADDING_RIGHT: f32 = 10.0;
const BOX_GAP: f32 = 7.0;
const BOX_TEXT_SIZE: f32 = 12.0;
const BADGE_SIZE: f32 = 16.0;
const BADGE_TEXT_SIZE: f32 = 10.0;
// Wider than any cut digest, so the pill inside is centred on its line's middle.
const DIGEST_SPOT_WIDTH: f32 = 280.0;
const LABEL_TEXT_SIZE: f32 = 8.5;
// From a dot's centre to the near end of its label.
const LABEL_GAP: f32 = 13.0;
const LABEL_WIDTH: f32 = 160.0;
const LABEL_HEIGHT: f32 = 14.0;
const LABEL_CHARACTERS: usize = 26;
const NO_SUBAGENTS: &str = "No subagents";
const ONE_SUBAGENT: &str = "1 subagent";

/// Everything one drawing of a map reads.
pub(crate) struct MapInput<'a> {
    pub(crate) place: MapPlace,
    pub(crate) scene: Rc<Scene>,
    /// The map the scene was built from, for what the tooltips say.
    pub(crate) map: Rc<AgentMap>,
    pub(crate) camera: Camera,
    pub(crate) selected: Option<&'a TerminalId>,
    /// The subagent the log is narrowed to, by its terminal and id.
    pub(crate) narrowed: Option<&'a (TerminalId, String)>,
    /// The selected agent's own line on what it is doing, if it gave one.
    pub(crate) now_line: Option<&'a str>,
    pub(crate) recorded: Rc<Recorded>,
    pub(crate) look: &'a Look,
    pub(crate) flow_phase: f32,
}

/// What a map's drawing records each frame for the window to read.
#[derive(Default)]
pub(crate) struct Recorded {
    /// Where the map is drawn, in window points, recorded as it is drawn.
    pub(crate) bounds: Cell<Bounds<Pixels>>,
    /// Whether it was drawn since the window last looked.
    pub(crate) drawn: Cell<bool>,
    /// Whether the window saw it drawn the frame before; one back on screen asks for another frame.
    pub(crate) seen: Cell<bool>,
}

/// The map in a box that fills its parent's width and has this height.
pub(crate) fn map_view(
    input: &MapInput,
    height: Length,
    cx: &mut Context<WindowView>,
) -> Stateful<Div> {
    let scene = &input.scene;
    let lines = lines_canvas(input);
    let mut map = div()
        .id(input.place.element_id())
        .relative()
        .w_full()
        .h(height)
        .overflow_hidden()
        .rounded(px(MAP_RADIUS))
        .bg(input.look.veil)
        .child(lines);
    if input.camera.zoom >= DIGEST_ZOOM {
        let names = scene.groups.iter().map(|group| group_label(group, input));
        map = map.children(names);
    }
    if input.camera.zoom >= LABEL_ZOOM {
        let labels = scene.dots.iter().map(|dot| label_element(dot, input));
        map = map.children(labels);
    }
    let mut badges = Vec::new();
    for badge in &scene.badges {
        badges.push(badge_element(badge, input));
    }
    let mut dots = Vec::new();
    for (index, dot) in scene.dots.iter().enumerate() {
        dots.push(dot_element(dot, index, input, cx));
    }
    let mut boxes = Vec::new();
    for (index, one) in scene.boxes.iter().enumerate() {
        boxes.push(box_element(one, index, input, cx));
    }
    let buttons = map_buttons(input, cx);
    map = map
        .children(badges)
        .children(dots)
        .children(boxes)
        .child(buttons);
    with_gestures(map, input, cx)
}

/// A terminal's subagents in a few words: "7 subagents · 1 running", "1 subagent", "No subagents".
pub(crate) fn subagent_summary(scene: &Scene, terminal: &TerminalId) -> String {
    let mut count = 0;
    let mut running = 0;
    let mine = scene.dots.iter().filter(|dot| dot.terminal == *terminal);
    for dot in mine {
        count += 1;
        if dot.running {
            running += 1;
        }
    }
    if count == 0 {
        return NO_SUBAGENTS.to_string();
    }
    let mut said = format!("{count} subagents");
    if count == 1 {
        said = ONE_SUBAGENT.to_string();
    }
    if running > 0 {
        said = format!("{said} · {running} running");
    }
    said
}

/// The camera on one agent's cluster, fitted below the map's buttons; none without its box.
pub(crate) fn cluster_camera(
    scene: &Scene,
    terminal: &TerminalId,
    size: (f32, f32),
) -> Option<Camera> {
    let clear = (size.0, size.1 - BUTTONS_BAND);
    let fitted = Camera::fitting_cluster(scene, terminal, clear)?;
    let below = fitted.moved_by(0.0, BUTTONS_BAND);
    Some(below)
}

/// The camera on every agent, fitted below the map's buttons.
pub(crate) fn everything_camera(scene: &Scene, size: (f32, f32)) -> Camera {
    let clear = (size.0, size.1 - BUTTONS_BAND);
    let fitted = Camera::fitting(scene, clear);
    fitted.moved_by(0.0, BUTTONS_BAND)
}

/// A subagent's step count in words: "1 step", "12 steps".
pub(crate) fn step_count(steps: u32) -> String {
    if steps == 1 {
        return "1 step".to_string();
    }
    format!("{steps} steps")
}

fn lines_canvas(input: &MapInput) -> Canvas<()> {
    let scene = input.scene.clone();
    let camera = input.camera;
    let solid = input.look.secondary_text.opacity(SOLID_ALPHA);
    let dashed = input.look.secondary_text;
    let look = input.look.clone();
    let marching = input.look.text.opacity(FLOW_ALPHA);
    let map = input.map.clone();
    let selected = input.selected.cloned();
    let narrowed = input.narrowed.cloned();
    let phase = input.flow_phase;
    let recorded = input.recorded.clone();
    let record = move |bounds: Bounds<Pixels>, window: &mut Window, _: &mut App| {
        let resized = recorded.bounds.get().size != bounds.size;
        let back_on_screen = !recorded.seen.get();
        recorded.bounds.set(bounds);
        recorded.drawn.set(true);
        if resized || back_on_screen {
            window.request_animation_frame();
        }
    };
    let paint = move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
        paint_regions(&scene, camera, &look, bounds.origin, window);
        for line in &scene.lines {
            let flow = flow_of(line, &map, selected.as_ref(), narrowed.as_ref());
            if flow != Flow::Still {
                let from = window_point(camera, line.from, bounds.origin);
                let to = window_point(camera, line.to, bounds.origin);
                if let Some(path) = flow_path(from, to, flow, phase) {
                    window.paint_path(path, marching);
                }
                continue;
            }
            let Some(path) = line_path(line, camera, bounds.origin) else {
                continue;
            };
            let mut color = solid;
            if line.dashed {
                color = dashed;
            }
            window.paint_path(path, color.opacity(line.alpha));
        }
    };
    canvas(record, paint)
        .absolute()
        .top_0()
        .left_0()
        .size_full()
}

fn line_path(line: &SceneLine, camera: Camera, origin: Point<Pixels>) -> Option<Path> {
    let from = window_point(camera, line.from, origin);
    let to = window_point(camera, line.to, origin);
    let mut builder = PathBuilder::stroke(px(SOLID_WIDTH));
    if line.dashed {
        let dashes = [px(DASH), px(DASH)];
        builder = PathBuilder::stroke(px(DASHED_WIDTH)).dash_array(&dashes);
    }
    builder.move_to(from);
    builder.line_to(to);
    let built = builder.build();
    built.ok()
}

fn window_point(camera: Camera, world: (f32, f32), origin: Point<Pixels>) -> Point<Pixels> {
    let (x, y) = camera.to_screen(world);
    let local = point(px(x), px(y));
    origin + local
}

fn placed(centre: (f32, f32), width: f32, height: f32) -> Div {
    div()
        .absolute()
        .left(px(centre.0 - width / 2.0))
        .top(px(centre.1 - height / 2.0))
        .w(px(width))
        .h(px(height))
}

fn pill_opacity(badge: &SceneBadge) -> f32 {
    badge.alpha.max(PILL_LEAST_ALPHA)
}

fn part_id(input: &MapInput, part: &str, name: &str) -> String {
    let base = input.place.element_id();
    format!("{base}-{part}-{name}")
}

fn box_element(
    one: &SceneBox,
    index: usize,
    input: &MapInput,
    cx: &mut Context<WindowView>,
) -> Div {
    let look = input.look;
    let zoom = input.camera.zoom;
    let centre = input.camera.to_screen((one.x, one.y));
    let (selected, id) = match &one.key {
        BoxKey::Agent(terminal) => {
            let selected = input.selected == Some(terminal);
            (selected, part_id(input, "agent", &terminal.0))
        }
        BoxKey::Outside(label) => (false, part_id(input, "outside", label)),
    };
    let mut name = div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(one.name.clone());
    let mut border = look.hairline;
    if selected {
        name = name.font_weight(FontWeight::SEMIBOLD);
        border = look.text;
    }
    let mut shown = div()
        .id(id)
        .flex()
        .items_center()
        .h_full()
        .min_w(px(BOX_MIN_WIDTH * zoom))
        .max_w_full()
        .gap(px(BOX_GAP * zoom))
        .pl(px(BOX_PADDING_LEFT * zoom))
        .pr(px(BOX_PADDING_RIGHT * zoom))
        .rounded(px(BOX_RADIUS * zoom))
        .border_1()
        .border_color(border)
        .text_size(px(BOX_TEXT_SIZE * zoom));
    match one.state {
        Some(state) => {
            let mark = sized_state_mark(Some(state), MARK_SIZE * zoom, look);
            shown = shown.bg(look.selected_card).child(mark);
        }
        None => shown = shown.bg(look.panels),
    }
    shown = shown.child(name);
    let mut now_line = None;
    if selected {
        now_line = input.now_line.map(str::to_string);
    }
    let scene = input.scene.clone();
    let tip = move || {
        let one = &scene.boxes[index];
        box_tip(one, &scene, now_line.as_deref())
    };
    shown = with_tip(shown, tip, look);
    if let BoxKey::Agent(terminal) = &one.key {
        let terminal = terminal.clone();
        let place = input.place;
        let select = cx.listener(move |view, _, _, cx| {
            if view.map_was_dragged(place) {
                return;
            }
            view.select(&terminal, cx);
        });
        shown = shown.cursor_pointer().on_click(select);
    }
    // Wider than any box, so the box inside is centred on its point.
    let spot = placed(centre, BOX_MAX_WIDTH * zoom, BOX_HEIGHT * zoom);
    spot.flex().justify_center().child(shown)
}

fn dot_element(
    dot: &SceneDot,
    index: usize,
    input: &MapInput,
    cx: &mut Context<WindowView>,
) -> Stateful<Div> {
    let look = input.look;
    let zoom = input.camera.zoom;
    let centre = input.camera.to_screen((dot.x, dot.y));
    let narrowed = match input.narrowed {
        Some((terminal, id)) => *terminal == dot.terminal && *id == dot.id,
        None => false,
    };
    let mut border = look.hairline;
    let mut ground = look.panels;
    if narrowed {
        border = look.text;
        ground = look.strong_veil;
    }
    let mut state = RowState::Done;
    if dot.running {
        state = RowState::Working;
    }
    let mark = sized_state_mark(Some(state), MARK_SIZE * zoom, look);
    let faded_mark = div().flex().opacity(dot.alpha).child(mark);
    let size = DOT_SIZE * zoom;
    let name = format!("{}-{}", dot.terminal.0, dot.id);
    let id = part_id(input, "dot", &name);
    let terminal = dot.terminal.clone();
    let subagent = dot.id.clone();
    let place = input.place;
    let narrow = cx.listener(move |view, _, _, cx| {
        if view.map_was_dragged(place) {
            return;
        }
        view.narrow_to(&terminal, &subagent, cx);
    });
    let shown = placed(centre, size, size)
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(border.opacity(dot.alpha))
        .bg(ground)
        .cursor_pointer()
        .child(faded_mark)
        .on_click(narrow);
    let scene = input.scene.clone();
    let map = input.map.clone();
    let tip = move || {
        let dot = &scene.dots[index];
        dot_tip(dot, &map)
    };
    with_tip(shown, tip, look)
}

fn count_element(badge: &SceneBadge, input: &MapInput) -> Stateful<Div> {
    let look = input.look;
    let zoom = input.camera.zoom;
    let centre = input.camera.to_screen((badge.x, badge.y));
    let size = BADGE_SIZE * zoom;
    let number = badge.talk.to_string();
    let id = part_id(input, "talk", &number);
    let opacity = pill_opacity(badge);
    placed(centre, size, size)
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(look.secondary_text.opacity(opacity))
        .bg(look.panels)
        .text_size(px(BADGE_TEXT_SIZE * zoom))
        .text_color(look.secondary_text.opacity(opacity))
        .child(badge.count.to_string())
}

fn digest_element(badge: &SceneBadge, input: &MapInput) -> Stateful<Div> {
    let look = input.look;
    let number = badge.talk.to_string();
    let id = part_id(input, "talk", &number);
    let text = cut(&badge.digest, DIGEST_CHARACTERS);
    let scale = input.camera.zoom.clamp(DIGEST_SMALLEST_SCALE, 1.0);
    let opacity = pill_opacity(badge);
    div()
        .id(id)
        .flex()
        .items_center()
        .h(px(DIGEST_HEIGHT * scale))
        .px(px(DIGEST_PADDING_X * scale))
        .rounded(px(DIGEST_RADIUS * scale))
        .border_1()
        .border_color(look.hairline.opacity(opacity))
        .bg(look.panels)
        .whitespace_nowrap()
        .text_size(px(DIGEST_TEXT_SIZE * scale))
        .text_color(look.secondary_text.opacity(opacity))
        .child(text)
}

fn badge_element(badge: &SceneBadge, input: &MapInput) -> AnyElement {
    if !pill_reads(badge, &input.scene, input.camera) {
        let count = count_element(badge, input);
        let tipped = with_talk_tip(count, badge, input);
        return tipped.into_any_element();
    }
    let pill = digest_element(badge, input);
    let tipped = with_talk_tip(pill, badge, input);
    let centre = input.camera.to_screen((badge.x, badge.y));
    let spot = placed(centre, DIGEST_SPOT_WIDTH, DIGEST_HEIGHT);
    spot.flex()
        .justify_center()
        .child(tipped)
        .into_any_element()
}

fn with_talk_tip(shown: Stateful<Div>, badge: &SceneBadge, input: &MapInput) -> Stateful<Div> {
    let look = input.look;
    let talk_index = badge.talk;
    let talk_kept = input.map.talks.get(talk_index).is_some();
    if !talk_kept {
        return shown;
    }
    let scene = input.scene.clone();
    let map = input.map.clone();
    let tip = move || {
        let talk = &map.talks[talk_index];
        badge_tip(talk, &scene)
    };
    with_tip(shown, tip, look)
}

fn label_element(dot: &SceneDot, input: &MapInput) -> Div {
    let zoom = input.camera.zoom;
    let (x, y) = input.camera.to_screen((dot.x, dot.y));
    let gap = LABEL_GAP * zoom;
    let width = LABEL_WIDTH * zoom;
    let height = LABEL_HEIGHT * zoom;
    let text = cut(&dot.label, LABEL_CHARACTERS);
    let mut left = x + gap;
    let mut label = div().flex().items_center();
    if dot.label_on_left {
        left = x - gap - width;
        label = label.justify_end();
    }
    label
        .absolute()
        .left(px(left))
        .top(px(y - height / 2.0))
        .w(px(width))
        .h(px(height))
        .whitespace_nowrap()
        .text_size(px(LABEL_TEXT_SIZE * zoom))
        .text_color(input.look.secondary_text)
        .child(text)
}

pub(crate) fn cut(text: &str, most: usize) -> String {
    let count = text.chars().count();
    if count <= most {
        return text.to_string();
    }
    let kept: String = text.chars().take(most - 1).collect();
    format!("{kept}{CUT_MARK}")
}
