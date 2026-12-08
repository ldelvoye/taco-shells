use taco_protocol::TerminalId;

use super::groups::{GROUP_LABEL_GAP, GROUP_LABEL_HEIGHT, GROUP_PADDING, SceneGroup};
use super::scene::{BOX_HEIGHT, BoxKey, DOT_SIZE, Scene, SceneBox, SceneDot};

pub(crate) const LABEL_ZOOM: f32 = 1.35;
pub(crate) const DIGEST_ZOOM: f32 = 0.45;
const MIN_ZOOM: f32 = 0.3;
const MAX_ZOOM: f32 = 3.0;
const CLUSTER_MAX_ZOOM: f32 = 1.0;
const FIT_MARGIN: f32 = 0.94;
const FIT_PADDING: f32 = 8.0;
const BOX_HALF_HEIGHT: f32 = BOX_HEIGHT / 2.0 + FIT_PADDING;
const DOT_HALF_EXTENT: f32 = DOT_SIZE / 2.0 + FIT_PADDING;

/// Where the world sits on screen: `screen = world * zoom + offset`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Camera {
    pub(crate) zoom: f32,
    pub(crate) offset_x: f32,
    pub(crate) offset_y: f32,
}

struct Bounds {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl Camera {
    /// The camera that puts a world point at the middle of a screen of this size.
    pub(crate) fn centred_on(point: (f32, f32), zoom: f32, size: (f32, f32)) -> Camera {
        Camera {
            zoom,
            offset_x: size.0 / 2.0 - point.0 * zoom,
            offset_y: size.1 / 2.0 - point.1 * zoom,
        }
    }

    /// The camera that shows every box and dot of the scene, centred.
    pub(crate) fn fitting(scene: &Scene, size: (f32, f32)) -> Camera {
        let mut found = bounds_of(scene.boxes.iter(), scene.dots.iter());
        include_groups(&mut found, &scene.groups);
        let Some(bounds) = found else {
            return Camera::centred_on((0.0, 0.0), 1.0, size);
        };
        fitted(&bounds, size, MAX_ZOOM)
    }

    /// The camera that shows one agent's box and its own dots, never zoomed in past 1.
    pub(crate) fn fitting_cluster(
        scene: &Scene,
        terminal: &TerminalId,
        size: (f32, f32),
    ) -> Option<Camera> {
        let key = BoxKey::Agent(terminal.clone());
        let own_box = scene.boxes.iter().find(|one| one.key == key)?;
        let own_dots = scene.dots.iter().filter(|dot| dot.terminal == *terminal);
        let own_boxes = std::iter::once(own_box);
        let mut bounds = bounds_of(own_boxes, own_dots)?;
        if own_box.group.is_some() {
            pad_for_region(&mut bounds);
        }
        let camera = fitted(&bounds, size, CLUSTER_MAX_ZOOM);
        Some(camera)
    }

    /// This camera with its zoom multiplied, the world point under `on_screen` staying under it.
    pub(crate) fn zoomed_about(self, on_screen: (f32, f32), factor: f32) -> Camera {
        let zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let ratio = zoom / self.zoom;
        Camera {
            zoom,
            offset_x: on_screen.0 - (on_screen.0 - self.offset_x) * ratio,
            offset_y: on_screen.1 - (on_screen.1 - self.offset_y) * ratio,
        }
    }

    pub(crate) fn moved_by(self, dx: f32, dy: f32) -> Camera {
        Camera {
            offset_x: self.offset_x + dx,
            offset_y: self.offset_y + dy,
            ..self
        }
    }

    pub(crate) fn to_screen(self, world: (f32, f32)) -> (f32, f32) {
        (
            world.0 * self.zoom + self.offset_x,
            world.1 * self.zoom + self.offset_y,
        )
    }

    /// The camera `amount` of the way from this one to `other`.
    pub(crate) fn between(self, other: Camera, amount: f32) -> Camera {
        Camera {
            zoom: self.zoom + (other.zoom - self.zoom) * amount,
            offset_x: self.offset_x + (other.offset_x - self.offset_x) * amount,
            offset_y: self.offset_y + (other.offset_y - self.offset_y) * amount,
        }
    }
}

fn fitted(bounds: &Bounds, size: (f32, f32), most: f32) -> Camera {
    let width = bounds.right - bounds.left;
    let height = bounds.bottom - bounds.top;
    let across = size.0 * FIT_MARGIN / width;
    let down = size.1 * FIT_MARGIN / height;
    let largest = across.min(down).min(most);
    let zoom = largest.clamp(MIN_ZOOM, MAX_ZOOM);
    let middle = (
        (bounds.left + bounds.right) / 2.0,
        (bounds.top + bounds.bottom) / 2.0,
    );
    Camera::centred_on(middle, zoom, size)
}

fn bounds_of<'a>(
    boxes: impl Iterator<Item = &'a SceneBox>,
    dots: impl Iterator<Item = &'a SceneDot>,
) -> Option<Bounds> {
    let mut bounds: Option<Bounds> = None;
    let box_extents = boxes.map(|one| {
        let half_width = one.width / 2.0 + FIT_PADDING;
        (one.x, one.y, half_width, BOX_HALF_HEIGHT)
    });
    let dot_extents = dots.map(|dot| (dot.x, dot.y, DOT_HALF_EXTENT, DOT_HALF_EXTENT));
    for (x, y, half_width, half_height) in box_extents.chain(dot_extents) {
        let reach = Bounds {
            left: x - half_width,
            top: y - half_height,
            right: x + half_width,
            bottom: y + half_height,
        };
        grow(&mut bounds, reach);
    }
    bounds
}

fn grow(bounds: &mut Option<Bounds>, reach: Bounds) {
    match bounds.as_mut() {
        None => *bounds = Some(reach),
        Some(known) => {
            known.left = known.left.min(reach.left);
            known.top = known.top.min(reach.top);
            known.right = known.right.max(reach.right);
            known.bottom = known.bottom.max(reach.bottom);
        }
    }
}

fn include_groups(bounds: &mut Option<Bounds>, groups: &[SceneGroup]) {
    for group in groups {
        let Some(first) = group.outline.first() else {
            continue;
        };
        let mut reach = Bounds {
            left: first.at.0,
            top: first.at.1,
            right: first.at.0,
            bottom: first.at.1,
        };
        for corner in &group.outline {
            let (x, y) = corner.at;
            reach.left = reach.left.min(x);
            reach.top = reach.top.min(y);
            reach.right = reach.right.max(x);
            reach.bottom = reach.bottom.max(y);
        }
        pad_for_region(&mut reach);
        grow(bounds, reach);
    }
}

fn pad_for_region(reach: &mut Bounds) {
    reach.left -= GROUP_PADDING;
    reach.right += GROUP_PADDING;
    reach.bottom += GROUP_PADDING;
    reach.top -= GROUP_PADDING + GROUP_LABEL_GAP + GROUP_LABEL_HEIGHT;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_map::geometry::Corner;
    use crate::agent_map::scene::box_width;

    const BOX_NAME: &str = "agent";

    fn terminal(name: &str) -> TerminalId {
        TerminalId(name.to_string())
    }

    fn agent_box(name: &str, x: f32, y: f32) -> SceneBox {
        SceneBox {
            key: BoxKey::Agent(terminal(name)),
            x,
            y,
            name: BOX_NAME.to_string(),
            state: None,
            width: box_width(BOX_NAME),
            group: None,
        }
    }

    fn flat_corner(at: (f32, f32)) -> Corner {
        Corner {
            enter: at,
            at,
            leave: at,
        }
    }

    fn scene_box(x: f32, y: f32) -> SceneBox {
        agent_box("t", x, y)
    }

    fn dot(name: &str, x: f32, y: f32) -> SceneDot {
        SceneDot {
            terminal: terminal(name),
            id: format!("{name}-{x}-{y}"),
            x,
            y,
            running: false,
            label: "subagent".to_string(),
            label_on_left: false,
            alpha: 1.0,
        }
    }

    fn inside(camera: Camera, centre: (f32, f32), half: (f32, f32), size: (f32, f32)) -> bool {
        let (left, top) = camera.to_screen((centre.0 - half.0, centre.1 - half.1));
        let (right, bottom) = camera.to_screen((centre.0 + half.0, centre.1 + half.1));
        left >= 0.0 && top >= 0.0 && right <= size.0 && bottom <= size.1
    }

    #[test]
    fn the_camera_keeps_what_is_under_the_pointer_and_fits_what_there_is() {
        let size = (320.0, 190.0);
        let start = Camera::centred_on((40.0, -20.0), 2.0, size);

        let pointer = (100.0, 50.0);
        let world_x = (pointer.0 - start.offset_x) / start.zoom;
        let world_y = (pointer.1 - start.offset_y) / start.zoom;
        let zoomed = start.zoomed_about(pointer, 1.3);
        let (kept_x, kept_y) = zoomed.to_screen((world_x, world_y));
        assert!((kept_x - pointer.0).abs() < 0.01 && (kept_y - pointer.1).abs() < 0.01);

        let mut out = start;
        for _ in 0..40 {
            out = out.zoomed_about(pointer, 0.8);
        }
        assert_eq!(out.zoom, MIN_ZOOM);

        let scene = Scene {
            boxes: vec![scene_box(-300.0, 0.0), scene_box(300.0, 200.0)],
            ..Scene::default()
        };
        let fitted = Camera::fitting(&scene, size);
        for one in &scene.boxes {
            let (x, y) = fitted.to_screen((one.x, one.y));
            assert!((0.0..=size.0).contains(&x) && (0.0..=size.1).contains(&y));
        }

        let empty = Camera::fitting(&Scene::default(), size);
        assert_eq!(empty.zoom, 1.0);
        assert_eq!(empty.to_screen((0.0, 0.0)), (160.0, 95.0));

        let far_dots = vec![
            dot("t1", 300.0, -160.0),
            dot("t1", 330.0, 0.0),
            dot("t1", 300.0, 160.0),
        ];
        let mut dots = far_dots.clone();
        dots.push(dot("t3", -900.0, 700.0));
        let crowded = Scene {
            boxes: vec![agent_box("t1", 0.0, 0.0), agent_box("t2", 500.0, 300.0)],
            dots,
            ..Scene::default()
        };
        let cluster = Camera::fitting_cluster(&crowded, &terminal("t1"), size).unwrap();
        assert!(cluster.zoom < 1.0);
        let half_width = box_width(BOX_NAME) / 2.0 + FIT_PADDING;
        let box_half = (half_width, BOX_HALF_HEIGHT);
        assert!(inside(cluster, (0.0, 0.0), box_half, size));
        for one in &far_dots {
            let dot_half = (DOT_HALF_EXTENT, DOT_HALF_EXTENT);
            assert!(inside(cluster, (one.x, one.y), dot_half, size));
        }
        let alone = Scene {
            boxes: vec![agent_box("t1", 0.0, 0.0)],
            dots: far_dots,
            ..Scene::default()
        };
        let unaffected = Camera::fitting_cluster(&alone, &terminal("t1"), size);
        assert_eq!(Some(cluster), unaffected);

        let bare = Camera::fitting_cluster(&crowded, &terminal("t2"), size).unwrap();
        assert_eq!(bare.zoom, 1.0);
        assert_eq!(bare.to_screen((500.0, 300.0)), (160.0, 95.0));

        let region = SceneGroup {
            id: taco_protocol::TabGroupId("g".to_string()),
            name: "g".to_string(),
            place: 0,
            outline: vec![
                flat_corner((-350.0, -15.0)),
                flat_corner((350.0, -15.0)),
                flat_corner((350.0, 15.0)),
                flat_corner((-350.0, 15.0)),
            ],
            label_at: (0.0, -15.0),
        };
        let grouped = Scene {
            boxes: vec![agent_box("t1", -300.0, 0.0), agent_box("t2", 300.0, 0.0)],
            groups: vec![region],
            ..Scene::default()
        };
        let around = Camera::fitting(&grouped, size);
        let padded_half = (350.0 + GROUP_PADDING, 15.0 + GROUP_PADDING);
        let named = GROUP_LABEL_GAP + GROUP_LABEL_HEIGHT;
        let padded_centre = (0.0, -named / 2.0);
        let padded = (padded_half.0, padded_half.1 + named / 2.0);
        assert!(inside(around, padded_centre, padded, size));
    }
}
