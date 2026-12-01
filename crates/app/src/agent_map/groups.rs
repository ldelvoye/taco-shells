use taco_protocol::{TabGroupId, TerminalId};

use super::scene::{AgentBox, BOX_HEIGHT, BoxGroup, BoxKey, SceneBox, SceneDot};

// How far a region is drawn beyond its members, in world points.
pub(crate) const GROUP_PADDING: f32 = 22.0;
pub(crate) const GROUP_LABEL_GAP: f32 = 4.0;
pub(crate) const GROUP_LABEL_HEIGHT: f32 = 16.0;

type Point = (f32, f32);

/// A tab group's region on the map, in world coordinates.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SceneGroup {
    pub(crate) id: TabGroupId,
    pub(crate) name: String,
    pub(crate) place: usize,
    /// One outline per member agent: the convex hull of its box corners and its dots.
    pub(crate) parts: Vec<Vec<(f32, f32)>>,
    /// The mean of the member boxes' centres.
    pub(crate) centre: (f32, f32),
    /// One per member: from its box's centre to the group's centre.
    pub(crate) bridges: Vec<((f32, f32), (f32, f32))>,
    /// Where the name is written: the middle of the region's highest edge or point.
    pub(crate) label_at: (f32, f32),
}

/// The regions of the tab groups that have an agent on the map.
pub(crate) fn groups_in(
    boxes: &[SceneBox],
    dots: &[SceneDot],
    members: &[AgentBox],
) -> Vec<SceneGroup> {
    let mut listed: Vec<&BoxGroup> = Vec::new();
    for member in members {
        let Some(group) = &member.group else {
            continue;
        };
        let known = listed.iter().any(|seen| seen.id == group.id);
        if !known {
            listed.push(group);
        }
    }
    listed.sort_by_key(|group| group.place);

    let mut found = Vec::new();
    for group in listed {
        let mut terminals: Vec<&TerminalId> = Vec::new();
        for member in members {
            let in_group = member.group.as_ref().is_some_and(|own| own.id == group.id);
            if in_group {
                terminals.push(&member.terminal);
            }
        }
        let mut shown: Vec<&SceneBox> = Vec::new();
        for one in boxes {
            let BoxKey::Agent(terminal) = &one.key else {
                continue;
            };
            if terminals.contains(&terminal) {
                shown.push(one);
            }
        }
        if shown.len() < 2 {
            continue;
        }

        let mut parts = Vec::new();
        let mut centres = Vec::new();
        for one in &shown {
            let points = points_of(one, dots);
            parts.push(convex_hull(&points));
            centres.push((one.x, one.y));
        }
        let centre = mean_of(&centres);
        let mut bridges = Vec::new();
        for from in &centres {
            bridges.push((*from, centre));
        }
        let label_at = label_over(&parts);
        found.push(SceneGroup {
            id: group.id.clone(),
            name: group.name.clone(),
            place: group.place,
            parts,
            centre,
            bridges,
            label_at,
        });
    }
    found
}

/// The corners of the smallest convex shape holding these points, counter-clockwise from the lowest-x point; fewer than three distinct points come back as they are.
pub(crate) fn convex_hull(points: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let mut sorted = points.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    sorted.dedup();
    if sorted.len() < 3 {
        return sorted;
    }

    let mut lower: Vec<Point> = Vec::new();
    for point in &sorted {
        extend_chain(&mut lower, *point);
    }
    let mut upper: Vec<Point> = Vec::new();
    for point in sorted.iter().rev() {
        extend_chain(&mut upper, *point);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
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

fn mean_of(places: &[Point]) -> Point {
    let count = places.len() as f32;
    let sum_x: f32 = places.iter().map(|place| place.0).sum();
    let sum_y: f32 = places.iter().map(|place| place.1).sum();
    (sum_x / count, sum_y / count)
}

fn label_over(parts: &[Vec<Point>]) -> Point {
    let mut least_y = f32::INFINITY;
    for (_, y) in parts.iter().flatten() {
        least_y = least_y.min(*y);
    }
    let mut least_x = f32::INFINITY;
    let mut most_x = f32::NEG_INFINITY;
    let highest = parts.iter().flatten().filter(|point| point.1 == least_y);
    for (x, _) in highest {
        least_x = least_x.min(*x);
        most_x = most_x.max(*x);
    }
    ((least_x + most_x) / 2.0, least_y)
}

fn turn(origin: Point, a: Point, b: Point) -> f32 {
    (a.0 - origin.0) * (b.1 - origin.1) - (a.1 - origin.1) * (b.0 - origin.0)
}

fn extend_chain(chain: &mut Vec<Point>, next: Point) {
    while chain.len() >= 2 {
        let last = chain[chain.len() - 1];
        let before = chain[chain.len() - 2];
        let bends_left = turn(before, last, next) > 0.0;
        if bends_left {
            break;
        }
        chain.pop();
    }
    chain.push(next);
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn a_hull_keeps_only_the_corners_of_the_shape_around_the_points() {
        let square = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        let mut crowded = square.to_vec();
        crowded.push((5.0, 5.0));
        crowded.push((5.0, 0.0));
        assert_eq!(convex_hull(&crowded), square.to_vec());

        let pair = [(3.0, 1.0), (8.0, 4.0)];
        assert_eq!(convex_hull(&pair), pair.to_vec());
        assert_eq!(convex_hull(&[]), Vec::<Point>::new());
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

        let found = groups_in(&boxes, &dots, &members);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "billing");
        let around_first = vec![
            (-50.0, -15.0),
            (50.0, -15.0),
            (50.0, 15.0),
            (30.0, 90.0),
            (-30.0, 70.0),
            (-50.0, 15.0),
        ];
        let around_second = vec![(250.0, 25.0), (350.0, 25.0), (350.0, 55.0), (250.0, 55.0)];
        assert_eq!(found[0].parts, vec![around_first, around_second]);
        assert_eq!(found[0].centre, (150.0, 20.0));
        let bridges = vec![((0.0, 0.0), (150.0, 20.0)), ((300.0, 40.0), (150.0, 20.0))];
        assert_eq!(found[0].bridges, bridges);
        assert_eq!(found[0].label_at, (0.0, -15.0));
        for corner in corners(&boxes[2]) {
            assert!(
                !found[0]
                    .parts
                    .iter()
                    .flatten()
                    .any(|point| *point == corner)
            );
        }

        let moved_out = [
            member("a", Some(group(0))),
            member("b", None),
            member("c", None),
        ];
        assert!(groups_in(&boxes, &dots, &moved_out).is_empty());
    }
}
