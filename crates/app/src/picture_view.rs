use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Bounds, Canvas, Context, Div, ImageSource, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement,
    PinchEvent, Pixels, Point, RenderImage, ScrollDelta, ScrollEvent, Stateful,
    StatefulInteractiveElement, Styled, StyledImage, Window, canvas, div, img, px,
};

use crate::look::Look;
use crate::picture_place::Place;
use crate::shared_view::{BODY_PADDING, Picture};
use crate::window::WindowView;

const BODY_ID: &str = "picture-body";
const FIT_WIDTH_ID: &str = "picture-fit-width";
const ACTUAL_SIZE_ID: &str = "picture-actual-size";
const FIT_WIDTH: &str = "Fit width";
const ACTUAL_SIZE: &str = "Actual size";
const SCROLL_ZOOM_STEP: f32 = 1.12;
const CONTROL_SIZE: f32 = 22.0;
const CONTROL_WIDE_PADDING: f32 = 7.0;
const CONTROL_RADIUS: f32 = 6.0;
const CONTROL_GAP: f32 = 3.0;
const CONTROL_TEXT_SIZE: f32 = 11.5;

pub(crate) struct PictureShown {
    pub(crate) place: Option<Place>,
    pub(crate) sharp: Option<Arc<RenderImage>>,
    pub(crate) room: Rc<Cell<Bounds<Pixels>>>,
}

pub(crate) fn picture_view(
    picture: &Picture,
    shown: &PictureShown,
    cx: &mut Context<WindowView>,
) -> AnyElement {
    let recorder = room_recorder(shown.room.clone());
    let mut body = div()
        .id(BODY_ID)
        .relative()
        .flex_1()
        .min_h_0()
        .overflow_hidden()
        .child(recorder);
    if let Some(place) = shown.place {
        let drawn = placed_picture(picture, shown, place);
        body = body.child(drawn);
    }
    let with_gestures = gestures(body, shown.room.clone(), cx);
    with_gestures.into_any_element()
}

fn placed_picture(picture: &Picture, shown: &PictureShown, place: Place) -> impl IntoElement {
    let mut source = ImageSource::Image(picture.image.clone());
    if let Some(sharp) = &shown.sharp {
        source = ImageSource::Render(sharp.clone());
    }
    let width = picture.own.width * place.zoom;
    let height = picture.own.height * place.zoom;
    let left = BODY_PADDING + place.x;
    let top = BODY_PADDING + place.y;
    img(source)
        .absolute()
        .left(px(left))
        .top(px(top))
        .w(px(width))
        .h(px(height))
        .object_fit(ObjectFit::Fill)
}

fn room_recorder(room: Rc<Cell<Bounds<Pixels>>>) -> Canvas<()> {
    let record = move |bounds: Bounds<Pixels>, window: &mut Window, _: &mut App| {
        let resized = room.get().size != bounds.size;
        room.set(bounds);
        // The room is known only once it is painted, so one more frame places the picture in it.
        if resized {
            window.request_animation_frame();
        }
    };
    canvas(record, |_, (), _, _| {})
        .absolute()
        .top(px(BODY_PADDING))
        .left(px(BODY_PADDING))
        .right(px(BODY_PADDING))
        .bottom(px(BODY_PADDING))
}

fn gestures(
    body: Stateful<Div>,
    room: Rc<Cell<Bounds<Pixels>>>,
    cx: &mut Context<WindowView>,
) -> Stateful<Div> {
    let pressed_room = room.clone();
    let moved_room = room.clone();
    let scrolled_room = room.clone();
    let pinched_room = room;
    let pressed = cx.listener(move |view, event: &MouseDownEvent, _, _| {
        let at = point_within(&pressed_room, event.position);
        view.picture_pressed(at);
    });
    let moved = cx.listener(move |view, event: &MouseMoveEvent, _, cx| {
        let at = point_within(&moved_room, event.position);
        let held = event.pressed_button == Some(MouseButton::Left);
        view.picture_dragged(at, held, cx);
    });
    let release =
        |view: &mut WindowView, _: &MouseUpEvent, _: &mut Window, _: &mut Context<WindowView>| {
            view.picture_released();
        };
    let released = cx.listener(release);
    let released_outside = cx.listener(release);
    let scrolled = cx.listener(move |view, event: &ScrollEvent, window, cx| {
        cx.stop_propagation();
        if !event.modifiers.platform {
            let line_height = window.line_height();
            let moved = event.delta.pixel_delta(line_height);
            let dx = f32::from(moved.x);
            let dy = f32::from(moved.y);
            view.picture_scrolled(dx, dy, cx);
            return;
        }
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
        let at = point_within(&scrolled_room, event.position);
        view.picture_zoomed(factor, at, cx);
    });
    let pinched = cx.listener(move |view, event: &PinchEvent, _, cx| {
        let factor = 1.0 + event.delta;
        let at = point_within(&pinched_room, event.position);
        view.picture_zoomed(factor, at, cx);
    });
    body.on_mouse_down(MouseButton::Left, pressed)
        .on_mouse_move(moved)
        .on_mouse_up(MouseButton::Left, released)
        .on_mouse_up_out(MouseButton::Left, released_outside)
        .on_scroll(scrolled)
        .on_pinch(pinched)
}

/// "Fit width" and "Actual size", for the opened view's header.
pub(crate) fn picture_buttons(look: &Look, cx: &mut Context<WindowView>) -> Div {
    let fit = control_button(FIT_WIDTH_ID, FIT_WIDTH, look)
        .on_click(cx.listener(|view, _, _, cx| view.picture_fit_width(cx)));
    let actual = control_button(ACTUAL_SIZE_ID, ACTUAL_SIZE, look)
        .on_click(cx.listener(|view, _, _, cx| view.picture_actual_size(cx)));
    div()
        .flex()
        .flex_none()
        .gap(px(CONTROL_GAP))
        .child(fit)
        .child(actual)
}

fn control_button(id: &'static str, label: &str, look: &Look) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(CONTROL_SIZE))
        .px(px(CONTROL_WIDE_PADDING))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(look.hairline)
        .bg(look.panels)
        .text_color(look.text)
        .text_size(px(CONTROL_TEXT_SIZE))
        .cursor_pointer()
        .child(label.to_string())
}

fn point_within(room: &Cell<Bounds<Pixels>>, position: Point<Pixels>) -> (f32, f32) {
    let local = position - room.get().origin;
    (f32::from(local.x), f32::from(local.y))
}
