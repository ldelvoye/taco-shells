use super::Layout;
use crate::agent_map::geometry::{
    Point, arc_angles, arc_of, arc_point, box_corners, convex_hull, distance_between, mean_of,
};

/// One dashed line's two agents.
pub(crate) type Line<K> = (K, K);

/// A batch of subagents around a hub: its body and how many dots it draws.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Fan<K> {
    pub(crate) key: K,
    pub(crate) count: usize,
}

/// An agent as the rules see it: its box, its fans, and the region it moves with.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Hub<K> {
    pub(crate) key: K,
    pub(crate) half_width: f32,
    pub(crate) half_height: f32,
    /// The least radius its arcs are drawn at.
    pub(crate) least_arc: f32,
    pub(crate) fans: Vec<Fan<K>>,
    /// Hubs with the same number share a region.
    pub(crate) region: usize,
    /// How far the region is painted beyond its members, the same on every hub of a region; zero when it has no outline.
    pub(crate) padding: f32,
    /// The room the region's name takes above it, the same on every hub of a region; zero when it has no name.
    pub(crate) name_room: f32,
}

/// What the rules about shapes and lines know of the map.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Ties<K> {
    pub(crate) hubs: Vec<Hub<K>>,
    pub(crate) lines: Vec<Line<K>>,
}

impl<K> Default for Ties<K> {
    fn default() -> Self {
        Self {
            hubs: Vec::new(),
            lines: Vec::new(),
        }
    }
}

impl<K: Ord + Clone> Layout<K> {
    /// Where a body will be after this step.
    pub(super) fn ahead(&self, key: &K) -> Option<Point> {
        let body = self.bodies.get(key)?;
        Some((body.x + body.velocity_x, body.y + body.velocity_y))
    }

    /// Adds a push to the velocity of each of these bodies that exists.
    pub(super) fn nudge(&mut self, keys: &[K], push: Point) {
        for key in keys {
            if let Some(body) = self.bodies.get_mut(key) {
                body.velocity_x += push.0;
                body.velocity_y += push.1;
            }
        }
    }

    /// The convex outline of these hubs' box corners and dots, where they will be after this step; none if a hub has no body.
    pub(super) fn shape_of(&self, hubs: &[&Hub<K>]) -> Option<Vec<Point>> {
        let mut points = Vec::new();
        for hub in hubs {
            let centre = self.ahead(&hub.key)?;
            let corners = box_corners(centre, hub.half_width, hub.half_height);
            points.extend(corners);
            for fan in &hub.fans {
                let Some(anchor) = self.ahead(&fan.key) else {
                    continue;
                };
                let arc = arc_of(centre, anchor, hub.least_arc);
                let angles = arc_angles(&arc, fan.count);
                for angle in angles {
                    let dot = arc_point(centre, &arc, angle);
                    points.push(dot);
                }
            }
        }
        Some(convex_hull(&points))
    }

    /// A circle that holds everything `shape_of` would outline for these hubs, as its centre and radius; none if a hub has no body.
    pub(super) fn bounds_of(&self, hubs: &[&Hub<K>]) -> Option<(Point, f32)> {
        let mut centres = Vec::new();
        for hub in hubs {
            let centre = self.ahead(&hub.key)?;
            centres.push(centre);
        }
        if centres.is_empty() {
            return None;
        }
        let middle = mean_of(&centres);

        let mut radius = 0.0_f32;
        for (hub, centre) in hubs.iter().zip(&centres) {
            let mut reach = hub.half_width.hypot(hub.half_height);
            for fan in &hub.fans {
                let Some(anchor) = self.ahead(&fan.key) else {
                    continue;
                };
                let arc = arc_of(*centre, anchor, hub.least_arc);
                reach = reach.max(arc.radius);
            }
            let from_middle = distance_between(middle, *centre);
            radius = radius.max(from_middle + reach);
        }
        Some((middle, radius))
    }

    /// A test's way to start a body somewhere.
    #[cfg(test)]
    pub(crate) fn put(&mut self, key: &K, x: f32, y: f32) {
        if let Some(body) = self.bodies.get_mut(key) {
            body.x = x;
            body.y = y;
        }
    }
}

/// A hub's own body and its fans' bodies.
pub(super) fn keys_of<K: Clone>(hub: &Hub<K>) -> Vec<K> {
    let mut keys = vec![hub.key.clone()];
    for fan in &hub.fans {
        keys.push(fan.key.clone());
    }
    keys
}

/// A push split between two sides so that each side's bodies together take the same total and the side with fewer moves more: the first side's share per body, then the second's.
pub(super) fn split_by_weight(push: f32, first_count: usize, second_count: usize) -> (f32, f32) {
    let weight = (first_count + second_count) as f32;
    let first_share = push * second_count as f32 / weight;
    let second_share = push * first_count as f32 / weight;
    (first_share, second_share)
}

/// The hubs of each region, in order of first appearance.
pub(super) fn regions_of<K>(hubs: &[Hub<K>]) -> Vec<Vec<&Hub<K>>> {
    let mut numbers: Vec<usize> = Vec::new();
    let mut regions: Vec<Vec<&Hub<K>>> = Vec::new();
    for hub in hubs {
        let known = numbers.iter().position(|number| *number == hub.region);
        match known {
            Some(index) => regions[index].push(hub),
            None => {
                numbers.push(hub.region);
                regions.push(vec![hub]);
            }
        }
    }
    regions
}

pub(super) fn hub_named<'a, K: PartialEq>(ties: &'a Ties<K>, key: &K) -> Option<&'a Hub<K>> {
    ties.hubs.iter().find(|hub| hub.key == *key)
}

pub(super) fn hubs_named<'a, K: PartialEq>(
    ties: &'a Ties<K>,
    keys: [&K; 4],
) -> Option<[&'a Hub<K>; 4]> {
    let first = hub_named(ties, keys[0])?;
    let second = hub_named(ties, keys[1])?;
    let third = hub_named(ties, keys[2])?;
    let fourth = hub_named(ties, keys[3])?;
    Some([first, second, third, fourth])
}

#[cfg(test)]
mod tests {
    use super::super::testing::{hub, wanted};
    use super::*;

    #[test]
    fn a_tie_to_a_body_that_is_not_there_is_skipped() {
        let bodies = [wanted("a", 90.0, -1500.0, None)];
        let ties = Ties {
            hubs: vec![hub("a", 0, 30.0), hub("gone", 1, 30.0)],
            lines: vec![("a", "gone")],
        };
        let mut layout = Layout::new();
        layout.sync(&bodies, Vec::new(), ties);
        layout.settle(1000);
        assert!(layout.at_rest());
        let (x, y) = layout.position(&"a").unwrap();
        assert!(x.is_finite() && y.is_finite());
    }

    #[test]
    fn a_push_between_two_sides_moves_the_lighter_one_more_and_both_by_the_same_total() {
        let (lone, each_of_three) = split_by_weight(12.0, 1, 3);
        assert_eq!(lone, 9.0);
        assert_eq!(each_of_three, 3.0);
    }
}
