use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, AppContext, Bounds, Canvas, Context, ImageFormat, Pixels, RenderImage,
    SMOOTH_SVG_SCALE_FACTOR, Styled, Task, Window, canvas,
};
use taco_protocol::PictureRoom;

use super::WindowView;
use crate::picture_place::{Extent, Place, actual_size, fit_width, kept_inside, scrolled, zoomed};
use crate::picture_view::PictureShown;
use crate::shared_view::{Content, Picture, picture_room, rethemed};

// gpui renders an SVG at most this many pixels a side; a larger ask comes back scaled down.
const SHARP_MOST_PIXELS: f32 = 8192.;
const SHARP_SETTLE: Duration = Duration::from_millis(150);

struct Sharp {
    pixels_per_point: f32,
    image: Arc<RenderImage>,
}

struct PictureDrag {
    start: (f32, f32),
    place: Place,
}

pub(super) struct PictureState {
    place: Option<Place>,
    /// Until the user moves or zooms the picture, it is fitted again whenever the room changes size.
    follows_fit: bool,
    room: Rc<Cell<Bounds<Pixels>>>,
    middle: Rc<Cell<Bounds<Pixels>>>,
    sharp: Option<Sharp>,
    drag: Option<PictureDrag>,
    /// The pixels per point last asked for; a render that ends for another is thrown away.
    asked: Option<f32>,
    /// One render at a time: a large SVG takes seconds and hundreds of megabytes to draw.
    render_running: bool,
    rendering: Option<Task<()>>,
    /// Freed on the next frame, since gpui needs the window to drop an image's texture.
    discarded: Vec<Arc<RenderImage>>,
}

impl PictureState {
    pub(super) fn new() -> Self {
        Self {
            place: None,
            follows_fit: true,
            room: Rc::default(),
            middle: Rc::default(),
            sharp: None,
            drag: None,
            asked: None,
            render_running: false,
            rendering: None,
            discarded: Vec::new(),
        }
    }

    pub(super) fn reset(&mut self) {
        self.forget_renders();
        self.place = None;
        self.follows_fit = true;
        self.drag = None;
    }

    fn forget_renders(&mut self) {
        if let Some(sharp) = self.sharp.take() {
            self.discarded.push(sharp.image);
        }
        self.asked = None;
        self.render_running = false;
        self.rendering = None;
    }

    fn measured_room(&self) -> Option<Extent> {
        let size = self.room.get().size;
        let width = f32::from(size.width);
        let height = f32::from(size.height);
        if width <= 0. || height <= 0. {
            return None;
        }
        Some(Extent { width, height })
    }

    fn take_room(&mut self, own: Extent, room: Extent) {
        let mut place = fit_width(own, room);
        if !self.follows_fit
            && let Some(held) = self.place
        {
            place = kept_inside(held, own, room);
        }
        self.place = Some(place);
    }

    fn taken_by_hand(&mut self, place: Place) {
        if self.place == Some(place) {
            return;
        }
        self.place = Some(place);
        self.follows_fit = false;
    }
}

impl WindowView {
    pub(super) fn picture_shown(&self) -> PictureShown {
        let mut sharp = None;
        if let Some(held) = &self.picture.sharp {
            sharp = Some(held.image.clone());
        }
        PictureShown {
            place: self.picture.place,
            sharp,
            room: self.picture.room.clone(),
        }
    }

    pub(super) fn sync_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for image in self.picture.discarded.drain(..) {
            cx.drop_image(image, Some(window));
        }
        let Some(picture) = self.opened_picture() else {
            return;
        };
        let Some(room) = self.picture.measured_room() else {
            return;
        };
        self.picture.take_room(picture.own, room);
        if picture.image.format != ImageFormat::Svg {
            return;
        }
        let Some(place) = self.picture.place else {
            return;
        };
        let scale_factor = window.scale_factor();
        let wanted = sharp_pixels_per_point(picture.own, place.zoom, scale_factor);
        if self.picture.asked == Some(wanted) {
            return;
        }
        self.picture.asked = Some(wanted);
        if self.picture.render_running {
            return;
        }
        let already_sharp = match &self.picture.sharp {
            Some(sharp) => sharp.pixels_per_point == wanted,
            None => false,
        };
        if already_sharp {
            self.picture.rendering = None;
            return;
        }
        let renderer = cx.svg_renderer();
        let image = picture.image.clone();
        // render_single_frame multiplies the scale it is given by SMOOTH_SVG_SCALE_FACTOR.
        let render_scale = wanted / SMOOTH_SVG_SCALE_FACTOR;
        let rendering = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SHARP_SETTLE).await;
            let started = this.update(cx, |view, _| view.picture.render_running = true);
            if started.is_err() {
                return;
            }
            let drawing = cx.background_spawn(async move {
                renderer.render_single_frame(&image.bytes, render_scale)
            });
            let rendered = drawing.await;
            this.update(cx, |view, cx| {
                view.sharp_render_ended(wanted, rendered.ok(), cx);
            })
            .ok();
        });
        self.picture.rendering = Some(rendering);
    }

    fn sharp_render_ended(
        &mut self,
        pixels_per_point: f32,
        rendered: Option<Arc<RenderImage>>,
        cx: &mut Context<Self>,
    ) {
        self.picture.render_running = false;
        if self.picture.asked != Some(pixels_per_point) {
            self.picture.asked = None;
            cx.notify();
            return;
        }
        let Some(image) = rendered else {
            return;
        };
        if let Some(old) = self.picture.sharp.take() {
            self.picture.discarded.push(old.image);
        }
        self.picture.sharp = Some(Sharp {
            pixels_per_point,
            image,
        });
        cx.notify();
    }

    pub(crate) fn picture_scrolled(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        let Some((place, own, room)) = self.picture_frame() else {
            return;
        };
        let moved = scrolled(place, own, room, dx, dy);
        self.picture.taken_by_hand(moved);
        cx.notify();
    }

    pub(crate) fn picture_zoomed(
        &mut self,
        factor: f32,
        about: (f32, f32),
        cx: &mut Context<Self>,
    ) {
        let Some((place, own, room)) = self.picture_frame() else {
            return;
        };
        let changed = zoomed(place, own, room, factor, about);
        self.picture.taken_by_hand(changed);
        cx.notify();
    }

    pub(crate) fn picture_pressed(&mut self, at: (f32, f32)) {
        let Some(place) = self.picture.place else {
            return;
        };
        self.picture.drag = Some(PictureDrag { start: at, place });
    }

    pub(crate) fn picture_dragged(&mut self, at: (f32, f32), held: bool, cx: &mut Context<Self>) {
        if !held {
            self.picture.drag = None;
            return;
        }
        let Some(drag) = &self.picture.drag else {
            return;
        };
        let start = drag.start;
        let from = drag.place;
        let Some((_, own, room)) = self.picture_frame() else {
            return;
        };
        let dx = at.0 - start.0;
        let dy = at.1 - start.1;
        let moved = scrolled(from, own, room, dx, dy);
        self.picture.taken_by_hand(moved);
        cx.notify();
    }

    pub(crate) fn picture_released(&mut self) {
        self.picture.drag = None;
    }

    pub(crate) fn picture_fit_width(&mut self, cx: &mut Context<Self>) {
        let Some((_, own, room)) = self.picture_frame() else {
            return;
        };
        let fitted = fit_width(own, room);
        self.picture.place = Some(fitted);
        self.picture.follows_fit = true;
        cx.notify();
    }

    pub(crate) fn picture_actual_size(&mut self, cx: &mut Context<Self>) {
        let Some((_, own, room)) = self.picture_frame() else {
            return;
        };
        let actual = actual_size(own, room);
        self.picture.taken_by_hand(actual);
        cx.notify();
    }

    /// An invisible canvas over the middle that records its bounds, for the room told to an agent while no picture is open.
    pub(super) fn middle_recorder(&self) -> Canvas<()> {
        let middle = self.picture.middle.clone();
        let record = move |bounds: Bounds<Pixels>, _: &mut Window, _: &mut App| {
            middle.set(bounds);
        };
        canvas(record, |_, (), _, _| {})
            .absolute()
            .top_0()
            .left_0()
            .size_full()
    }

    pub(super) fn picture_room_now(&self) -> PictureRoom {
        let size = self.picture.middle.get().size;
        let middle = Extent {
            width: f32::from(size.width),
            height: f32::from(size.height),
        };
        let mut room = picture_room(middle);
        // An open picture's own room is the measured one; the middle's only works it out.
        if self.opened_picture().is_some()
            && let Some(measured) = self.picture.measured_room()
        {
            room = measured;
        }
        PictureRoom {
            width: room.width,
            height: room.height,
        }
    }

    pub(super) fn retheme_opened(&mut self, cx: &mut Context<Self>) {
        let Some(opened) = &mut self.activity.opened else {
            return;
        };
        let Content::Image(picture) = &opened.content else {
            return;
        };
        let Some(recoloured) = rethemed(picture, &self.look) else {
            return;
        };
        opened.content = Content::Image(recoloured);
        self.picture.forget_renders();
        cx.notify();
    }

    fn opened_picture(&self) -> Option<Picture> {
        let opened = self.activity.opened.as_ref()?;
        let Content::Image(picture) = &opened.content else {
            return None;
        };
        Some(picture.clone())
    }

    fn picture_frame(&self) -> Option<(Place, Extent, Extent)> {
        let place = self.picture.place?;
        let picture = self.opened_picture()?;
        let room = self.picture.measured_room()?;
        Some((place, picture.own, room))
    }
}

fn sharp_pixels_per_point(own: Extent, zoom: f32, scale_factor: f32) -> f32 {
    let wanted = zoom * scale_factor;
    let longest = own.width.max(own.height);
    let most = SHARP_MOST_PIXELS / longest;
    wanted.min(most)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: Extent = Extent {
        width: 1000.,
        height: 600.,
    };
    const TALL: Extent = Extent {
        width: 2144.,
        height: 2525.,
    };

    #[test]
    fn an_opened_picture_starts_from_the_opening_rule_not_the_last_ones_zoom() {
        let mut state = PictureState::new();
        state.take_room(TALL, ROOM);
        let zoomed_in = Place {
            zoom: 4.,
            x: -1200.,
            y: -900.,
        };
        state.taken_by_hand(zoomed_in);

        state.reset();
        state.take_room(TALL, ROOM);
        assert_eq!(state.place, Some(fit_width(TALL, ROOM)));
        assert!(state.follows_fit);
    }

    #[test]
    fn a_gesture_that_moves_nothing_leaves_the_picture_following_the_room() {
        let mut state = PictureState::new();
        state.take_room(TALL, ROOM);
        let opened = fit_width(TALL, ROOM);
        let past_the_top = scrolled(opened, TALL, ROOM, 0., 50.);
        state.taken_by_hand(past_the_top);
        assert!(state.follows_fit);

        let down = scrolled(opened, TALL, ROOM, 0., -50.);
        state.taken_by_hand(down);
        assert!(!state.follows_fit);
    }

    #[test]
    fn a_recoloured_picture_keeps_its_zoom_and_place() {
        let mut state = PictureState::new();
        state.take_room(TALL, ROOM);
        let opened = fit_width(TALL, ROOM);
        let zoomed_in = zoomed(opened, TALL, ROOM, 2., (0., 0.));
        state.taken_by_hand(zoomed_in);

        state.forget_renders();
        assert_eq!(state.place, Some(zoomed_in));
        assert!(!state.follows_fit);
    }

    #[test]
    fn a_resized_room_refits_only_a_picture_nobody_moved() {
        let wider = Extent {
            width: 1500.,
            height: 600.,
        };
        let mut untouched = PictureState::new();
        untouched.take_room(TALL, ROOM);
        untouched.take_room(TALL, wider);
        assert_eq!(untouched.place, Some(fit_width(TALL, wider)));

        let mut moved = PictureState::new();
        moved.take_room(TALL, ROOM);
        let opened = fit_width(TALL, ROOM);
        let zoomed_in = zoomed(opened, TALL, ROOM, 2., (0., 0.));
        moved.taken_by_hand(zoomed_in);
        moved.take_room(TALL, wider);
        let held = moved.place.unwrap();
        assert_eq!(held.zoom, zoomed_in.zoom);
    }

    #[test]
    fn a_sharp_render_never_asks_for_more_than_the_cap() {
        let huge = Extent {
            width: 4000.,
            height: 4000.,
        };
        let capped = sharp_pixels_per_point(huge, 8., 2.);
        assert!(huge.width * capped <= SHARP_MOST_PIXELS, "{capped}");
        assert!(huge.height * capped <= SHARP_MOST_PIXELS, "{capped}");

        let small = Extent {
            width: 400.,
            height: 300.,
        };
        assert_eq!(sharp_pixels_per_point(small, 2., 2.), 4.);
    }
}
