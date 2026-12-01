use std::cell::Cell;

use gpui::{
    Bounds, Context, Div, InteractiveElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, PinchEvent, Pixels, Point, ScrollDelta, ScrollEvent, Stateful,
    StatefulInteractiveElement, Styled, Window, div, px,
};

use super::{BUTTON_ZOOM_STEP, MapInput, SCROLL_ZOOM_STEP};
use crate::look::Look;
use crate::window::{MapPlace, WindowView};

const ZOOM_OUT: &str = "−";
const ZOOM_IN: &str = "+";
const ALL_AGENTS: &str = "All agents";
const FULL_VIEW: &str = "Full view";
const HINT: &str = "Drag to move · scroll to zoom";
const CONTROL_SIZE: f32 = 22.0;
const CONTROL_WIDE_PADDING: f32 = 7.0;
const CONTROL_RADIUS: f32 = 6.0;
const CONTROL_GAP: f32 = 3.0;
const CONTROL_INSET: f32 = 6.0;
const CONTROL_TEXT_SIZE: f32 = 11.5;
const HINT_LEFT: f32 = 8.0;
const HINT_BOTTOM: f32 = 5.0;
const HINT_TEXT_SIZE: f32 = 10.5;
const HINT_LINE_HEIGHT: f32 = 14.0;
pub(super) const BUTTONS_BAND: f32 = CONTROL_INSET + CONTROL_SIZE;
pub(super) const HINT_BAND: f32 = HINT_BOTTOM + HINT_LINE_HEIGHT;

/// The map with its drag, wheel, pinch and hover handled.
pub(super) fn with_gestures(
    map: Stateful<Div>,
    input: &MapInput,
    cx: &mut Context<WindowView>,
) -> Stateful<Div> {
    let place = input.place;
    let pressed_recorded = input.recorded.clone();
    let moved_recorded = input.recorded.clone();
    let scrolled_recorded = input.recorded.clone();
    let pinched_recorded = input.recorded.clone();
    let pressed = cx.listener(move |view, event: &MouseDownEvent, _, _| {
        let at = point_within(&pressed_recorded.bounds, event.position);
        view.map_pressed(place, at);
    });
    let moved = cx.listener(move |view, event: &MouseMoveEvent, _, cx| {
        let at = point_within(&moved_recorded.bounds, event.position);
        let held = event.pressed_button == Some(MouseButton::Left);
        view.map_moved(place, at, held, cx);
    });
    let release = move |view: &mut WindowView,
                        _: &MouseUpEvent,
                        _: &mut Window,
                        _: &mut Context<WindowView>| {
        view.map_released(place);
    };
    let released = cx.listener(release);
    // also on a release outside the map, so a drag that ends off it is not left held
    let released_outside = cx.listener(release);
    let scrolled = cx.listener(move |view, event: &ScrollEvent, _, cx| {
        // The panel around the map would scroll on the same wheel.
        cx.stop_propagation();
        let upward = match event.delta {
            ScrollDelta::Pixels(moved) => f32::from(moved.y),
            ScrollDelta::Lines(moved) => moved.y,
        };
        if upward == 0.0 {
            return;
        }
        let mut factor = SCROLL_ZOOM_STEP;
        if upward < 0.0 {
            factor = 1.0 / SCROLL_ZOOM_STEP;
        }
        let at = point_within(&scrolled_recorded.bounds, event.position);
        view.map_zoom(place, factor, Some(at), cx);
    });
    let pinched = cx.listener(move |view, event: &PinchEvent, _, cx| {
        let factor = 1.0 + event.delta;
        let at = point_within(&pinched_recorded.bounds, event.position);
        view.map_zoom(place, factor, Some(at), cx);
    });
    let hovered = cx.listener(move |view, over: &bool, _, cx| view.map_hovered(place, *over, cx));
    map.on_mouse_down(MouseButton::Left, pressed)
        .on_mouse_move(moved)
        .on_mouse_up(MouseButton::Left, released)
        .on_mouse_up_out(MouseButton::Left, released_outside)
        .on_scroll(scrolled)
        .on_pinch(pinched)
        .on_hover(hovered)
}

/// The zoom out, zoom in and "All agents" buttons in the map's top right corner, and "Full view" on the pinned map.
pub(super) fn zoom_buttons(input: &MapInput, cx: &mut Context<WindowView>) -> Div {
    let place = input.place;
    let look = input.look;
    let base = place.element_id();
    let out = control_button(format!("{base}-zoom-out"), ZOOM_OUT, look)
        .w(px(CONTROL_SIZE))
        .on_click(cx.listener(move |view, _, _, cx| {
            view.map_zoom(place, 1.0 / BUTTON_ZOOM_STEP, None, cx);
        }));
    let into = control_button(format!("{base}-zoom-in"), ZOOM_IN, look)
        .w(px(CONTROL_SIZE))
        .on_click(cx.listener(move |view, _, _, cx| {
            view.map_zoom(place, BUTTON_ZOOM_STEP, None, cx);
        }));
    let all = control_button(format!("{base}-fit"), ALL_AGENTS, look)
        .px(px(CONTROL_WIDE_PADDING))
        .on_click(cx.listener(move |view, _, _, cx| view.map_fit(place, cx)));
    let mut buttons = div()
        .absolute()
        .top(px(CONTROL_INSET))
        .right(px(CONTROL_INSET))
        .flex()
        .gap(px(CONTROL_GAP))
        .child(out)
        .child(into)
        .child(all);
    if place == MapPlace::Pinned {
        let full = control_button(format!("{base}-full"), FULL_VIEW, look)
            .px(px(CONTROL_WIDE_PADDING))
            .on_click(cx.listener(|view, _, _, cx| view.open_full_map(cx)));
        buttons = buttons.child(full);
    }
    buttons
}

pub(super) fn hint(look: &Look) -> Div {
    div()
        .absolute()
        .left(px(HINT_LEFT))
        .bottom(px(HINT_BOTTOM))
        .whitespace_nowrap()
        .text_size(px(HINT_TEXT_SIZE))
        .text_color(look.secondary_text)
        .child(HINT)
}

fn control_button(id: String, label: &str, look: &Look) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(CONTROL_SIZE))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(look.hairline)
        .bg(look.panels)
        .text_color(look.text)
        .text_size(px(CONTROL_TEXT_SIZE))
        .cursor_pointer()
        .child(label.to_string())
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            // The map behind would start a drag on the same press.
            cx.stop_propagation();
        })
}

fn point_within(bounds: &Cell<Bounds<Pixels>>, position: Point<Pixels>) -> (f32, f32) {
    let local = position - bounds.get().origin;
    (f32::from(local.x), f32::from(local.y))
}
