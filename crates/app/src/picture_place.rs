pub const MIN_ZOOM: f32 = 0.1;
pub const MAX_ZOOM: f32 = 8.0;

/// A width and a height in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extent {
    pub width: f32,
    pub height: f32,
}

/// The picture's zoom and where its top left corner sits in the room.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub zoom: f32,
    pub x: f32,
    pub y: f32,
}

pub fn fit_width(picture: Extent, room: Extent) -> Place {
    let to_width = room.width / picture.width;
    let zoom = to_width.min(1.0);
    let fitted = Place { zoom, x: 0., y: 0. };
    kept_inside(fitted, picture, room)
}

pub fn actual_size(picture: Extent, room: Extent) -> Place {
    let actual = Place {
        zoom: 1.,
        x: 0.,
        y: 0.,
    };
    kept_inside(actual, picture, room)
}

pub fn scrolled(place: Place, picture: Extent, room: Extent, dx: f32, dy: f32) -> Place {
    let x = place.x + dx;
    let y = place.y + dy;
    let moved = Place {
        zoom: place.zoom,
        x,
        y,
    };
    kept_inside(moved, picture, room)
}

pub fn zoomed(
    place: Place,
    picture: Extent,
    room: Extent,
    factor: f32,
    about: (f32, f32),
) -> Place {
    let wanted = place.zoom * factor;
    // A very wide picture is fitted below MIN_ZOOM; it zooms no further out than that.
    let smallest = MIN_ZOOM.min(place.zoom);
    let zoom = wanted.clamp(smallest, MAX_ZOOM);
    let under_x = (about.0 - place.x) / place.zoom;
    let under_y = (about.1 - place.y) / place.zoom;
    let x = about.0 - under_x * zoom;
    let y = about.1 - under_y * zoom;
    let moved = Place { zoom, x, y };
    kept_inside(moved, picture, room)
}

pub fn kept_inside(place: Place, picture: Extent, room: Extent) -> Place {
    let drawn_width = picture.width * place.zoom;
    let drawn_height = picture.height * place.zoom;
    let mut x = (room.width - drawn_width) / 2.;
    if drawn_width > room.width {
        x = within_edges(place.x, drawn_width, room.width);
    }
    let mut y = 0.;
    if drawn_height > room.height {
        y = within_edges(place.y, drawn_height, room.height);
    }
    Place {
        zoom: place.zoom,
        x,
        y,
    }
}

fn within_edges(at: f32, drawn: f32, room: f32) -> f32 {
    let farthest = room - drawn;
    at.clamp(farthest, 0.)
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

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.001
    }

    #[test]
    fn a_picture_opens_at_the_rooms_width_and_never_larger_than_itself() {
        let tall = fit_width(TALL, ROOM);
        assert!(near(tall.zoom, 1000. / 2144.), "{tall:?}");
        assert_eq!((tall.x, tall.y), (0., 0.));

        let small = Extent {
            width: 400.,
            height: 300.,
        };
        let centred = fit_width(small, ROOM);
        let expected = Place {
            zoom: 1.,
            x: 300.,
            y: 0.,
        };
        assert_eq!(centred, expected);

        let very_wide = Extent {
            width: 20_000.,
            height: 500.,
        };
        let fitted = fit_width(very_wide, ROOM);
        assert!(near(fitted.zoom, 0.05), "{fitted:?}");
        let further_out = zoomed(fitted, very_wide, ROOM, 0.5, (0., 0.));
        assert_eq!(further_out.zoom, fitted.zoom);
    }

    #[test]
    fn a_scroll_stops_at_the_pictures_edges() {
        let opened = fit_width(TALL, ROOM);
        let drawn_height = TALL.height * opened.zoom;

        let to_the_end = scrolled(opened, TALL, ROOM, 0., -5000.);
        assert!(
            near(to_the_end.y + drawn_height, ROOM.height),
            "{to_the_end:?}"
        );

        let past_the_top = scrolled(opened, TALL, ROOM, 0., 50.);
        assert_eq!(past_the_top.y, 0.);

        let sideways = scrolled(opened, TALL, ROOM, -80., 0.);
        assert_eq!(sideways, opened);
    }

    #[test]
    fn a_zoom_keeps_the_point_under_the_pointer_and_stays_in_its_limits() {
        let opened = fit_width(TALL, ROOM);
        let about = (500., 300.);
        let under_before = (
            (about.0 - opened.x) / opened.zoom,
            (about.1 - opened.y) / opened.zoom,
        );
        let doubled = zoomed(opened, TALL, ROOM, 2., about);
        let under_after = (
            (about.0 - doubled.x) / doubled.zoom,
            (about.1 - doubled.y) / doubled.zoom,
        );
        assert!(near(doubled.zoom, opened.zoom * 2.), "{doubled:?}");
        assert!(near(under_after.0, under_before.0), "{under_after:?}");
        assert!(near(under_after.1, under_before.1), "{under_after:?}");

        let far_in = zoomed(opened, TALL, ROOM, 1000., about);
        assert_eq!(far_in.zoom, MAX_ZOOM);
        let far_out = zoomed(opened, TALL, ROOM, 0.0001, about);
        assert_eq!(far_out.zoom, MIN_ZOOM);
    }

    #[test]
    fn a_resized_room_keeps_a_moved_picture_inside_its_edges() {
        let opened = fit_width(TALL, ROOM);
        let at_the_bottom = scrolled(opened, TALL, ROOM, 0., -5000.);
        let taller = Extent {
            width: ROOM.width,
            height: 900.,
        };
        let kept = kept_inside(at_the_bottom, TALL, taller);
        let drawn_height = TALL.height * kept.zoom;
        assert!(near(kept.y + drawn_height, taller.height), "{kept:?}");
    }
}
