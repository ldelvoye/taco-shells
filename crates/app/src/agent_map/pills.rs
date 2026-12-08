use super::camera::{Camera, DIGEST_ZOOM};
use super::scene::{BOX_HEIGHT, Scene, SceneBadge};

pub(crate) const DIGEST_TEXT_SIZE: f32 = 10.5;
pub(crate) const DIGEST_HEIGHT: f32 = 18.0;
pub(crate) const DIGEST_RADIUS: f32 = 8.0;
pub(crate) const DIGEST_PADDING_X: f32 = 6.0;
pub(crate) const DIGEST_CHARACTERS: usize = 32;
// A digest scales with the map between this and 1, so it stays readable zoomed out and never outgrows the boxes.
pub(crate) const DIGEST_SMALLEST_SCALE: f32 = 0.8;
const DIGEST_GLYPH_ADVANCE: f32 = 5.8;
const DIGEST_BORDER: f32 = 1.0;
// How far a pill must stay from a box, on screen, to read as apart from it.
const BOX_CLEARANCE: f32 = 4.0;

type Rectangle = (f32, f32, f32, f32);

/// Whether a talk's badge is drawn as its recap rather than its count: zoomed in enough, and clear of every box.
pub(crate) fn pill_reads(badge: &SceneBadge, scene: &Scene, camera: Camera) -> bool {
    if camera.zoom < DIGEST_ZOOM {
        return false;
    }
    let scale = camera.zoom.clamp(DIGEST_SMALLEST_SCALE, 1.0);
    let characters = badge.digest.chars().count().min(DIGEST_CHARACTERS);
    let text_width = DIGEST_GLYPH_ADVANCE * characters as f32;
    let width = (text_width + 2.0 * DIGEST_PADDING_X + 2.0 * DIGEST_BORDER) * scale;
    let height = DIGEST_HEIGHT * scale;
    let middle = camera.to_screen((badge.x, badge.y));
    let pill = around(middle, width / 2.0, height / 2.0);

    for one in &scene.boxes {
        let centre = camera.to_screen((one.x, one.y));
        let half_width = one.width / 2.0 * camera.zoom + BOX_CLEARANCE;
        let half_height = BOX_HEIGHT / 2.0 * camera.zoom + BOX_CLEARANCE;
        let covered = around(centre, half_width, half_height);
        if overlaps(pill, covered) {
            return false;
        }
    }
    true
}

fn around(centre: (f32, f32), half_width: f32, half_height: f32) -> Rectangle {
    (
        centre.0 - half_width,
        centre.1 - half_height,
        centre.0 + half_width,
        centre.1 + half_height,
    )
}

fn overlaps(a: Rectangle, b: Rectangle) -> bool {
    a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_map::scene::{BoxKey, SceneBox};
    use taco_protocol::TerminalId;

    fn scene_box(name: &str, x: f32) -> SceneBox {
        SceneBox {
            key: BoxKey::Agent(TerminalId(name.to_string())),
            x,
            y: 0.0,
            name: name.to_string(),
            state: None,
            width: 200.0,
            group: None,
        }
    }

    fn badge_at(x: f32) -> SceneBadge {
        SceneBadge {
            x,
            y: 0.0,
            count: 2,
            digest: "Backoff is right, mock the clock".to_string(),
            talk: 0,
            alpha: 1.0,
        }
    }

    fn camera_at(zoom: f32) -> Camera {
        Camera {
            zoom,
            offset_x: 0.0,
            offset_y: 0.0,
        }
    }

    #[test]
    fn a_pill_reads_only_where_it_would_lie_over_no_box_and_the_map_is_zoomed_in() {
        let close = Scene {
            boxes: vec![scene_box("a", 0.0), scene_box("b", 260.0)],
            ..Scene::default()
        };
        assert!(!pill_reads(&badge_at(130.0), &close, camera_at(1.0)));

        let far = Scene {
            boxes: vec![scene_box("a", 0.0), scene_box("b", 700.0)],
            ..Scene::default()
        };
        assert!(pill_reads(&badge_at(350.0), &far, camera_at(1.0)));

        assert!(!pill_reads(&badge_at(350.0), &far, camera_at(0.4)));
    }
}
