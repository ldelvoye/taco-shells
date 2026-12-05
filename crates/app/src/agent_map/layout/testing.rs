use super::{Hub, Layout, NEW_BODY_DISTANCE, Spring, Wanted};

pub(super) fn wanted(
    key: &'static str,
    radius: f32,
    charge: f32,
    near: Option<&'static str>,
) -> Wanted<&'static str> {
    Wanted {
        key,
        radius,
        charge,
        near,
        start: NEW_BODY_DISTANCE,
    }
}

pub(super) fn spring(from: &'static str, to: &'static str, length: f32) -> Spring<&'static str> {
    Spring {
        from,
        to,
        length,
        strength: 1.0,
    }
}

pub(super) fn hub(key: &'static str, region: usize, padding: f32) -> Hub<&'static str> {
    Hub {
        key,
        half_width: 50.0,
        half_height: 15.0,
        least_arc: 88.0,
        fans: Vec::new(),
        region,
        padding,
        name_room: 0.0,
    }
}

pub(super) fn distance(layout: &Layout<&'static str>, a: &'static str, b: &'static str) -> f32 {
    let (ax, ay) = layout.position(&a).unwrap();
    let (bx, by) = layout.position(&b).unwrap();
    (bx - ax).hypot(by - ay)
}
