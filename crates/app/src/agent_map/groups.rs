use taco_protocol::TabGroupId;

use super::geometry::{Corner, Point, convex_hull, rounded};
use super::scene::{AgentBox, BOX_HEIGHT, BoxKey, SceneBox, SceneDot};

// How far a region is drawn beyond its members, in world points.
pub(crate) const GROUP_PADDING: f32 = 30.0;
const GROUP_ROUND_DEPTH: f32 = 10.0;
const GROUP_ROUND_MOST: f32 = 140.0;
// The room kept above a region for its name.
pub(crate) const GROUP_LABEL_GAP: f32 = 4.0;
pub(crate) const GROUP_LABEL_HEIGHT: f32 = 16.0;

/// A tab group's region on the map, in world coordinates.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SceneGroup {
    pub(crate) id: TabGroupId,
    pub(crate) name: String,
    pub(crate) place: usize,
    /// The rounded corners of the smallest convex shape holding every member's box and dots, in order around it.
    pub(crate) outline: Vec<Corner>,
    /// Where the name is written: the middle of the region's highest edge or point.
    pub(crate) label_at: Point,
}

/// The regions of the tab groups that have an agent on the map.
pub(crate) fn groups_in(
    boxes: &[SceneBox],
    dots: &[SceneDot],
    groups: &[Vec<&AgentBox>],
) -> Vec<SceneGroup> {
    let mut found = Vec::new();
    for group in groups {
        let Some(own) = group.first().and_then(|first| first.group.as_ref()) else {
            continue;
        };
        let mut shown: Vec<&SceneBox> = Vec::new();
        for member in group {
            let key = BoxKey::Agent(member.terminal.clone());
            if let Some(one) = boxes.iter().find(|one| one.key == key) {
                shown.push(one);
            }
        }
        if shown.is_empty() {
            continue;
        }

        let mut points = Vec::new();
        for one in &shown {
            points.extend(points_of(one, dots));
        }
        let hull = convex_hull(&points);
        let outline = rounded(&hull, GROUP_ROUND_DEPTH, GROUP_ROUND_MOST);
        let label_at = label_over(&hull);
        found.push(SceneGroup {
            id: own.id.clone(),
            name: own.name.clone(),
            place: own.place,
            outline,
            label_at,
        });
    }
    found.sort_by_key(|group| group.place);
    found
}

fn points_of(one: &SceneBox, dots: &[SceneDot]) -> Vec<Point> {
    let mut points = Vec::new();
    let half_width = one.width / 2.0;
    let half_height = BOX_HEIGHT / 2.0;
    for (sign_x, sign_y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        points.push((one.x + sign_x * half_width, one.y + sign_y * half_height));
    }
    let BoxKey::Agent(terminal) = &one.key else {
        return points;
    };
    for dot in dots {
        if dot.terminal == *terminal {
            points.push((dot.x, dot.y));
        }
    }
    points
}

fn label_over(hull: &[Point]) -> Point {
    let mut least_y = f32::INFINITY;
    for (_, y) in hull {
        least_y = least_y.min(*y);
    }
    let mut least_x = f32::INFINITY;
    let mut most_x = f32::NEG_INFINITY;
    let highest = hull.iter().filter(|point| point.1 == least_y);
    for (x, _) in highest {
        least_x = least_x.min(*x);
        most_x = most_x.max(*x);
    }
    ((least_x + most_x) / 2.0, least_y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_map::scene::{BoxGroup, members_by_group};
    use taco_protocol::TerminalId;

    fn terminal(name: &str) -> TerminalId {
        TerminalId(name.to_string())
    }

    fn group(place: usize) -> BoxGroup {
        BoxGroup {
            id: TabGroupId("billing".to_string()),
            name: "billing".to_string(),
            place,
        }
    }

    fn member(name: &str, group: Option<BoxGroup>) -> AgentBox {
        AgentBox {
            terminal: terminal(name),
            linked: true,
            name: name.to_string(),
            state: taco_protocol::RowState::Idle,
            group,
        }
    }

    fn scene_box(name: &str, x: f32, y: f32) -> SceneBox {
        SceneBox {
            key: BoxKey::Agent(terminal(name)),
            x,
            y,
            name: name.to_string(),
            state: None,
            width: 100.0,
            group: None,
        }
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

    fn corners(one: &SceneBox) -> Vec<Point> {
        let (half_width, half_height) = (one.width / 2.0, BOX_HEIGHT / 2.0);
        vec![
            (one.x - half_width, one.y - half_height),
            (one.x + half_width, one.y - half_height),
            (one.x + half_width, one.y + half_height),
            (one.x - half_width, one.y + half_height),
        ]
    }

    #[test]
    fn a_group_surrounds_its_members_and_their_dots_and_follows_who_is_in_it() {
        let boxes = [
            scene_box("a", 0.0, 0.0),
            scene_box("b", 300.0, 40.0),
            scene_box("c", 150.0, 400.0),
        ];
        let dots = [
            dot("a", -30.0, 70.0),
            dot("a", 30.0, 90.0),
            dot("c", 150.0, 480.0),
        ];
        let members = [
            member("a", Some(group(0))),
            member("b", Some(group(0))),
            member("c", None),
        ];

        let grouped = members_by_group(&members);
        let found = groups_in(&boxes, &dots, &grouped);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "billing");
        let around_both: Vec<Point> = vec![
            (-50.0, -15.0),
            (50.0, -15.0),
            (350.0, 25.0),
            (350.0, 55.0),
            (30.0, 90.0),
            (-30.0, 70.0),
            (-50.0, 15.0),
        ];
        let mut round_both: Vec<Point> = found[0].outline.iter().map(|one| one.at).collect();
        round_both.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let mut expected = around_both;
        expected.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        assert_eq!(round_both, expected);
        assert_eq!(found[0].label_at, (0.0, -15.0));
        for corner in corners(&boxes[2]) {
            assert!(!found[0].outline.iter().any(|one| one.at == corner));
        }

        let moved_out = [
            member("a", Some(group(0))),
            member("b", None),
            member("c", None),
        ];
        let left_alone = members_by_group(&moved_out);
        let alone = groups_in(&boxes, &dots, &left_alone);
        assert_eq!(alone.len(), 1);
        let around_first = vec![
            (-50.0, -15.0),
            (50.0, -15.0),
            (50.0, 15.0),
            (30.0, 90.0),
            (-30.0, 70.0),
            (-50.0, 15.0),
        ];
        let round_first: Vec<Point> = alone[0].outline.iter().map(|one| one.at).collect();
        assert_eq!(round_first, around_first);
    }
}
