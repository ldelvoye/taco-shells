use std::collections::{BTreeMap, BTreeSet};

use super::geometry::{
    Point, arc_angles, arc_of, arc_point, box_corners, convex_hull, distance_between, mean_of,
};

mod lines;
mod regions;
mod spokes;

pub(crate) use spokes::{LINE_CLEARANCE, SPOKE_GAP};

// Tuned by eye against the approved mockup, which ran d3-force with these values.
const HEAT_AT_WAKE: f32 = 0.7;
// Below this the layout counts as at rest and stops asking for frames.
const HEAT_AT_REST: f32 = 0.001;
// The heat the layout holds at while dashed lines are still tangled, so it does not stop partway through untangling them.
const HEAT_WHILE_TANGLED: f32 = 0.12;
// The most steps it holds there after one change to the map; a tangle that cannot be undone must not keep it awake.
const TANGLED_STEPS: u32 = 600;
const COOLING: f32 = 0.03;
const DRAG: f32 = 0.6;
// The pull is weaker sideways than up and down, so the map spreads wide rather than tall.
const CENTRE_PULL_X: f32 = 0.04;
const CENTRE_PULL_Y: f32 = 0.07;
const COLLISION_STRENGTH: f32 = 0.7;
pub(crate) const NEW_BODY_DISTANCE: f32 = 60.0;
const GOLDEN_ANGLE: f32 = 2.399_963;
const SMALLEST_DISTANCE: f32 = 1e-3;
// Two points nearer than this have no direction between them, so a rule skips them.
const SMALLEST_LINE: f32 = 1.0;

/// One simulated point of the map.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Body {
    pub(crate) x: f32,
    pub(crate) y: f32,
    velocity_x: f32,
    velocity_y: f32,
    /// How much room it claims: two bodies are pushed apart until they are about the sum of theirs apart.
    pub(crate) radius: f32,
    /// How hard it pushes the others away; negative pushes.
    pub(crate) charge: f32,
}

/// What a body should be, for `Layout::sync`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Wanted<K> {
    pub(crate) key: K,
    pub(crate) radius: f32,
    pub(crate) charge: f32,
    /// The body a new one starts beside; none starts it near the centre.
    pub(crate) near: Option<K>,
    /// How far from that body, or from the centre, a new one starts.
    pub(crate) start: f32,
}

/// A pull between two bodies toward a resting distance.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Spring<K> {
    pub(crate) from: K,
    pub(crate) to: K,
    pub(crate) length: f32,
    pub(crate) strength: f32,
}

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

/// Bodies by key, the springs between them, and how much the layout still has to move.
#[derive(Clone, Debug)]
pub(crate) struct Layout<K: Ord + Clone> {
    bodies: BTreeMap<K, Body>,
    springs: Vec<Spring<K>>,
    ties: Ties<K>,
    heat: f32,
    /// How many more steps it may hold its heat for a tangle, since the map last changed.
    tangled_steps_left: u32,
}

impl<K: Ord + Clone> Layout<K> {
    /// An empty layout, at rest.
    pub(crate) fn new() -> Self {
        Self {
            bodies: BTreeMap::new(),
            springs: Vec::new(),
            ties: Ties::default(),
            heat: 0.0,
            tangled_steps_left: 0,
        }
    }

    /// Makes the bodies, springs and ties these; a body already there keeps its place, and any change wakes the layout.
    pub(crate) fn sync(&mut self, wanted: &[Wanted<K>], springs: Vec<Spring<K>>, ties: Ties<K>) {
        let mut changed = false;

        let kept: BTreeSet<&K> = wanted.iter().map(|one| &one.key).collect();
        let before = self.bodies.len();
        self.bodies.retain(|key, _| kept.contains(key));
        if self.bodies.len() != before {
            changed = true;
        }

        for one in wanted {
            if let Some(body) = self.bodies.get_mut(&one.key) {
                body.radius = one.radius;
                body.charge = one.charge;
                continue;
            }
            let (anchor_x, anchor_y) = self.anchor(one.near.as_ref());
            let angle = self.bodies.len() as f32 * GOLDEN_ANGLE;
            let body = Body {
                x: anchor_x + one.start * angle.cos(),
                y: anchor_y + one.start * angle.sin(),
                velocity_x: 0.0,
                velocity_y: 0.0,
                radius: one.radius,
                charge: one.charge,
            };
            self.bodies.insert(one.key.clone(), body);
            changed = true;
        }

        if self.springs != springs {
            self.springs = springs;
            changed = true;
        }

        if self.ties != ties {
            self.ties = ties;
            changed = true;
        }

        if changed {
            self.heat = HEAT_AT_WAKE;
            self.tangled_steps_left = TANGLED_STEPS;
        }
    }

    /// One step; false once the layout is at rest.
    pub(crate) fn tick(&mut self) -> bool {
        if self.at_rest() {
            return false;
        }
        self.heat -= self.heat * COOLING;
        let ties = std::mem::take(&mut self.ties);
        let may_hold = self.heat < HEAT_WHILE_TANGLED && self.tangled_steps_left > 0;
        if may_hold && self.is_tangled(&ties) {
            self.heat = HEAT_WHILE_TANGLED;
            self.tangled_steps_left -= 1;
        }
        self.pull_springs();

        let heat = self.heat;
        let mut bodies: Vec<&mut Body> = self.bodies.values_mut().collect();
        push_apart_by_charge(&mut bodies, heat);
        pull_to_centre(&mut bodies, heat);
        // Each rule reads where the ones before it left the bodies heading, so their order is part of the result.
        self.spread_spokes(&ties);
        self.draw_to_the_edge(&ties);
        self.untangle(&ties);
        self.keep_lines_clear(&ties);
        self.keep_regions_apart(&ties);
        self.ties = ties;

        let mut bodies: Vec<&mut Body> = self.bodies.values_mut().collect();
        push_apart_by_collision(&mut bodies);
        for body in bodies {
            body.velocity_x *= DRAG;
            body.velocity_y *= DRAG;
            body.x += body.velocity_x;
            body.y += body.velocity_y;
        }
        !self.at_rest()
    }

    /// Steps until at rest, or `most` steps.
    pub(crate) fn settle(&mut self, most: usize) {
        for _ in 0..most {
            if !self.tick() {
                return;
            }
        }
    }

    pub(crate) fn at_rest(&self) -> bool {
        self.heat < HEAT_AT_REST
    }

    pub(crate) fn position(&self, key: &K) -> Option<(f32, f32)> {
        let body = self.bodies.get(key)?;
        Some((body.x, body.y))
    }

    pub(crate) fn bodies(&self) -> impl Iterator<Item = (&K, &Body)> {
        self.bodies.iter()
    }

    fn anchor(&self, near: Option<&K>) -> (f32, f32) {
        if let Some(key) = near
            && let Some(position) = self.position(key)
        {
            return position;
        }
        (0.0, 0.0)
    }

    fn pull_springs(&mut self) {
        for spring in &self.springs {
            let Some(from) = self.bodies.get(&spring.from) else {
                continue;
            };
            let Some(to) = self.bodies.get(&spring.to) else {
                continue;
            };
            let dx = (to.x + to.velocity_x) - (from.x + from.velocity_x);
            let dy = (to.y + to.velocity_y) - (from.y + from.velocity_y);
            let distance = dx.hypot(dy).max(SMALLEST_DISTANCE);
            let stretch = (distance - spring.length) / distance;
            let pull = stretch * self.heat * spring.strength;
            let share_x = dx * pull * 0.5;
            let share_y = dy * pull * 0.5;

            if let Some(to) = self.bodies.get_mut(&spring.to) {
                to.velocity_x -= share_x;
                to.velocity_y -= share_y;
            }
            if let Some(from) = self.bodies.get_mut(&spring.from) {
                from.velocity_x += share_x;
                from.velocity_y += share_y;
            }
        }
    }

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

fn push_apart_by_charge(bodies: &mut [&mut Body], heat: f32) {
    for a in 0..bodies.len() {
        for b in 0..bodies.len() {
            if a == b {
                continue;
            }
            let dx = bodies[b].x - bodies[a].x;
            let dy = bodies[b].y - bodies[a].y;
            let squared = (dx * dx + dy * dy).max(1.0);
            let weight = bodies[b].charge * heat / squared;
            bodies[a].velocity_x += dx * weight;
            bodies[a].velocity_y += dy * weight;
        }
    }
}

fn pull_to_centre(bodies: &mut [&mut Body], heat: f32) {
    for body in bodies.iter_mut() {
        body.velocity_x -= body.x * CENTRE_PULL_X * heat;
        body.velocity_y -= body.y * CENTRE_PULL_Y * heat;
    }
}

fn push_apart_by_collision(bodies: &mut [&mut Body]) {
    for a in 0..bodies.len() {
        for b in (a + 1)..bodies.len() {
            let dx = (bodies[b].x + bodies[b].velocity_x) - (bodies[a].x + bodies[a].velocity_x);
            let dy = (bodies[b].y + bodies[b].velocity_y) - (bodies[a].y + bodies[a].velocity_y);
            let distance = dx.hypot(dy);
            let room = bodies[a].radius + bodies[b].radius;
            if distance >= room {
                continue;
            }
            let mut unit_x = 1.0;
            let mut unit_y = 0.0;
            if distance > 0.0 {
                unit_x = dx / distance;
                unit_y = dy / distance;
            }
            let push = (room - distance) * COLLISION_STRENGTH * 0.5;
            bodies[a].velocity_x -= unit_x * push;
            bodies[a].velocity_y -= unit_y * push;
            bodies[b].velocity_x += unit_x * push;
            bodies[b].velocity_y += unit_y * push;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::geometry::{
        distance_between, gap_between, nearest_on_segment, segment_to_shape, segments_cross,
    };
    use super::*;

    fn wanted(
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

    fn spring(from: &'static str, to: &'static str, length: f32) -> Spring<&'static str> {
        Spring {
            from,
            to,
            length,
            strength: 1.0,
        }
    }

    fn hub(key: &'static str, region: usize, padding: f32) -> Hub<&'static str> {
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

    fn distance(layout: &Layout<&'static str>, a: &'static str, b: &'static str) -> f32 {
        let (ax, ay) = layout.position(&a).unwrap();
        let (bx, by) = layout.position(&b).unwrap();
        (bx - ax).hypot(by - ay)
    }

    #[test]
    fn two_bodies_on_a_spring_come_to_rest_about_its_length_apart() {
        let mut layout = Layout::new();
        let bodies = [wanted("a", 10.0, 0.0, None), wanted("b", 10.0, 0.0, None)];
        layout.sync(&bodies, vec![spring("a", "b", 100.0)], Ties::default());
        layout.settle(1000);

        assert!(layout.at_rest());
        let apart = distance(&layout, "a", "b");
        assert!((apart - 100.0).abs() < 15.0, "ended {apart} apart");
    }

    #[test]
    fn bodies_that_claim_room_do_not_end_inside_each_other() {
        let keys = ["a", "b", "c", "d", "e"];
        let bodies: Vec<_> = keys
            .iter()
            .map(|key| wanted(key, 30.0, -30.0, None))
            .collect();
        let mut layout = Layout::new();
        layout.sync(&bodies, Vec::new(), Ties::default());
        layout.settle(1000);

        for (index, a) in keys.iter().enumerate() {
            for b in &keys[index + 1..] {
                let apart = distance(&layout, a, b);
                assert!(apart >= 54.0, "{a} and {b} ended {apart} apart");
            }
        }
    }

    #[test]
    fn a_new_body_starts_beside_the_one_it_names_and_the_others_keep_their_places() {
        let mut layout = Layout::new();
        let two = [
            wanted("a", 10.0, -30.0, None),
            wanted("b", 10.0, -30.0, None),
        ];
        let springs = vec![spring("a", "b", 80.0)];
        layout.sync(&two, springs.clone(), Ties::default());
        layout.settle(1000);
        assert!(layout.at_rest());

        layout.sync(&two, springs.clone(), Ties::default());
        assert!(layout.at_rest());

        let ties = Ties {
            hubs: vec![hub("a", 0, 30.0), hub("b", 0, 30.0)],
            lines: Vec::new(),
        };
        layout.sync(&two, springs.clone(), ties.clone());
        assert!(!layout.at_rest());
        layout.settle(1000);
        assert!(layout.at_rest());

        let a_before = layout.position(&"a").unwrap();
        let b_before = layout.position(&"b").unwrap();
        let three = [
            two[0].clone(),
            two[1].clone(),
            wanted("c", 10.0, -30.0, Some("a")),
        ];
        layout.sync(&three, springs, ties);

        assert_eq!(layout.position(&"a"), Some(a_before));
        assert_eq!(layout.position(&"b"), Some(b_before));
        let beside = distance(&layout, "a", "c");
        assert!(
            (beside - NEW_BODY_DISTANCE).abs() < 0.01,
            "started {beside} away"
        );
        assert!(!layout.at_rest());
    }

    #[test]
    fn the_same_inputs_give_the_same_picture() {
        let keys = ["a", "b", "c", "d", "e", "f"];
        let bodies: Vec<_> = keys
            .iter()
            .map(|key| wanted(key, 20.0, -40.0, None))
            .collect();
        let springs = vec![
            spring("a", "b", 90.0),
            spring("b", "c", 90.0),
            spring("c", "d", 90.0),
            spring("a", "e", 120.0),
        ];
        let build = || {
            let mut layout = Layout::new();
            layout.sync(&bodies, springs.clone(), Ties::default());
            layout.settle(1000);
            layout
        };
        let first = build();
        let second = build();

        let first_bodies: Vec<_> = first.bodies().collect();
        let second_bodies: Vec<_> = second.bodies().collect();
        assert_eq!(first_bodies, second_bodies);
    }

    #[test]
    fn a_body_that_is_no_longer_wanted_goes_and_a_spring_that_names_it_is_skipped() {
        let mut layout = Layout::new();
        let three = [
            wanted("a", 10.0, -30.0, None),
            wanted("b", 10.0, -30.0, None),
            wanted("c", 10.0, -30.0, None),
        ];
        let chain = vec![spring("a", "b", 80.0), spring("b", "c", 80.0)];
        layout.sync(&three, chain, Ties::default());
        layout.settle(1000);

        let two = [three[0].clone(), three[1].clone()];
        let springs = vec![spring("a", "b", 80.0), spring("b", "gone", 80.0)];
        layout.sync(&two, springs.clone(), Ties::default());

        assert_eq!(layout.position(&"c"), None);
        layout.settle(1000);
        assert!(layout.position(&"a").is_some());
        assert!(layout.at_rest());

        let one = [three[0].clone()];
        layout.sync(&one, springs, Ties::default());
        assert!(!layout.at_rest());
    }

    #[test]
    fn a_region_keeps_room_for_its_name_only_from_a_region_above_it() {
        // "named" starts 60 from "other" on a spring that long: first straight below it, then beside it.
        let gap_when_named_is_at = |x: f32, y: f32| {
            let bodies = [
                wanted("other", 20.0, 0.0, None),
                wanted("named", 20.0, 0.0, None),
            ];
            let named = Hub {
                name_room: 20.0,
                ..hub("named", 1, 30.0)
            };
            let ties = Ties {
                hubs: vec![hub("other", 0, 30.0), named],
                lines: Vec::new(),
            };
            let mut layout = Layout::new();
            layout.sync(&bodies, vec![spring("other", "named", 60.0)], ties.clone());
            layout.put(&"other", 0.0, 0.0);
            layout.put(&"named", x, y);
            layout.settle(1000);
            let other = layout.shape_of(&[&ties.hubs[0]]).unwrap();
            let named = layout.shape_of(&[&ties.hubs[1]]).unwrap();
            let (gap, _) = gap_between(&other, &named);
            gap
        };

        let below = gap_when_named_is_at(0.0, 60.0);
        assert!(below >= 100.0, "below, the regions ended {below} apart");
        let beside = gap_when_named_is_at(60.0, 0.0);
        assert!(
            (80.0..100.0).contains(&beside),
            "beside, the regions ended {beside} apart"
        );
    }

    #[test]
    fn two_regions_locked_in_a_cross_come_apart() {
        let keys = ["north", "south", "west", "east"];
        let bodies: Vec<_> = keys
            .iter()
            .map(|key| wanted(key, 90.0, -1500.0, None))
            .collect();
        let springs = vec![
            spring("north", "south", 160.0),
            spring("west", "east", 160.0),
        ];
        let ties = Ties {
            hubs: vec![
                hub("north", 0, 30.0),
                hub("south", 0, 30.0),
                hub("west", 1, 30.0),
                hub("east", 1, 30.0),
            ],
            lines: Vec::new(),
        };
        let mut layout = Layout::new();
        layout.sync(&bodies, springs, ties.clone());
        layout.put(&"north", 0.0, -250.0);
        layout.put(&"south", 0.0, 250.0);
        layout.put(&"west", -250.0, 0.0);
        layout.put(&"east", 250.0, 0.0);
        layout.settle(1000);

        let upright = layout.shape_of(&[&ties.hubs[0], &ties.hubs[1]]).unwrap();
        let flat = layout.shape_of(&[&ties.hubs[2], &ties.hubs[3]]).unwrap();
        let (apart, _) = gap_between(&upright, &flat);
        assert!(apart >= 60.0, "the regions ended {apart} apart");
        assert!(distance(&layout, "north", "south") < 300.0);
        assert!(distance(&layout, "west", "east") < 300.0);
    }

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
    fn two_dashed_lines_that_start_on_top_of_each_other_part() {
        let bodies = [
            wanted("hub", 90.0, -1500.0, None),
            wanted("near", 90.0, -1500.0, None),
            wanted("far", 90.0, -1500.0, None),
        ];
        let springs = vec![spring("hub", "near", 280.0), spring("hub", "far", 280.0)];
        let ties = Ties {
            hubs: vec![hub("hub", 0, 0.0), hub("near", 1, 0.0), hub("far", 2, 0.0)],
            lines: vec![("hub", "near"), ("hub", "far")],
        };
        let mut layout = Layout::new();
        layout.sync(&bodies, springs, ties);
        layout.put(&"hub", 0.0, 0.0);
        layout.put(&"near", 200.0, 0.0);
        layout.put(&"far", 400.0, 0.0);
        layout.settle(1000);

        let (hx, hy) = layout.position(&"hub").unwrap();
        let angle_to = |key: &'static str| {
            let (x, y) = layout.position(&key).unwrap();
            (y - hy).atan2(x - hx)
        };
        let turn = (angle_to("near") - angle_to("far")).abs();
        let between = turn.min(std::f32::consts::TAU - turn);
        assert!(between > 1.0, "the lines ended {between} radians apart");
    }

    #[test]
    fn a_push_between_two_sides_moves_the_lighter_one_more_and_both_by_the_same_total() {
        let (lone, each_of_three) = split_by_weight(12.0, 1, 3);
        assert_eq!(lone, 9.0);
        assert_eq!(each_of_three, 3.0);
    }

    #[test]
    fn an_arc_that_starts_on_a_dashed_line_turns_off_it() {
        let bodies = [
            wanted("hub", 90.0, -1500.0, None),
            wanted("peer", 90.0, -1500.0, None),
            wanted("batch", 41.0, -380.0, Some("hub")),
        ];
        let springs = vec![spring("hub", "peer", 280.0), spring("hub", "batch", 107.0)];
        let mut with_fan = hub("hub", 0, 0.0);
        with_fan.fans = vec![Fan {
            key: "batch",
            count: 3,
        }];
        let ties = Ties {
            hubs: vec![with_fan, hub("peer", 1, 0.0)],
            lines: vec![("hub", "peer")],
        };
        let mut layout = Layout::new();
        layout.sync(&bodies, springs, ties);
        layout.put(&"hub", 0.0, 0.0);
        layout.put(&"peer", 280.0, 0.0);
        layout.put(&"batch", 107.0, 0.0);
        layout.settle(1000);

        let hub_at = layout.position(&"hub").unwrap();
        let peer_at = layout.position(&"peer").unwrap();
        let batch_at = layout.position(&"batch").unwrap();
        let arc = arc_of(hub_at, batch_at, 88.0);
        for angle in arc_angles(&arc, 3) {
            let dot = arc_point(hub_at, &arc, angle);
            let on_line = nearest_on_segment(hub_at, peer_at, dot);
            let off = distance_between(on_line, dot);
            assert!(off >= 45.0, "a dot ended {off} from the dashed line");
        }
    }

    #[test]
    fn an_agent_that_talks_across_regions_ends_nearer_its_peer_than_its_group_mates() {
        // Region 0 is "talker" behind "mate", which stands just off its way to "peer".
        let keys = ["talker", "mate", "peer"];
        let bodies: Vec<_> = keys
            .iter()
            .map(|key| wanted(key, 90.0, -1500.0, None))
            .collect();
        let loose = |from: &'static str, to: &'static str, length: f32| Spring {
            strength: 0.35,
            ..spring(from, to, length)
        };
        let springs = vec![
            loose("talker", "mate", 160.0),
            loose("talker", "peer", 280.0),
        ];
        let ties = Ties {
            hubs: vec![
                hub("talker", 0, 0.0),
                hub("mate", 0, 0.0),
                hub("peer", 1, 0.0),
            ],
            lines: vec![("talker", "peer")],
        };
        let mut layout = Layout::new();
        layout.sync(&bodies, springs, ties);
        layout.put(&"talker", -200.0, 0.0);
        layout.put(&"mate", 0.0, -60.0);
        layout.put(&"peer", 500.0, 0.0);
        layout.settle(1000);

        let own = distance(&layout, "talker", "peer");
        let mate = distance(&layout, "mate", "peer");
        assert!(
            own < mate,
            "the talker ended {own} from its peer, its mate {mate}"
        );
    }

    #[test]
    fn two_dashed_lines_that_cross_uncross() {
        // Region 0 holds "left" (-80, 0) and "right" (80, 0). "up_left" is region 1 and "up_right" region 2, above them.
        let keys = ["left", "right", "up_left", "up_right"];
        let bodies: Vec<_> = keys
            .iter()
            .map(|key| wanted(key, 90.0, -1500.0, None))
            .collect();
        let springs = vec![
            Spring {
                strength: 0.35,
                ..spring("left", "right", 160.0)
            },
            Spring {
                strength: 0.35,
                ..spring("left", "up_right", 280.0)
            },
            Spring {
                strength: 0.35,
                ..spring("right", "up_left", 280.0)
            },
        ];
        let ties = Ties {
            hubs: vec![
                hub("left", 0, 0.0),
                hub("right", 0, 0.0),
                hub("up_left", 1, 0.0),
                hub("up_right", 2, 0.0),
            ],
            lines: vec![("left", "up_right"), ("right", "up_left")],
        };
        let mut layout = Layout::new();
        layout.sync(&bodies, springs, ties);
        layout.put(&"left", -80.0, 0.0);
        layout.put(&"right", 80.0, 0.0);
        layout.put(&"up_left", -300.0, -350.0);
        layout.put(&"up_right", 300.0, -350.0);
        layout.settle(1000);

        let left = layout.position(&"left").unwrap();
        let right = layout.position(&"right").unwrap();
        let up_left = layout.position(&"up_left").unwrap();
        let up_right = layout.position(&"up_right").unwrap();
        assert!(
            !segments_cross(left, up_right, right, up_left),
            "ended at left {left:?}, right {right:?}, up_left {up_left:?}, up_right {up_right:?}"
        );
    }

    #[test]
    fn a_dashed_line_pushes_off_an_agent_that_sits_on_it() {
        // "a" (-300, 0) region 0, "b" (300, 0) region 1, "stray" (0, 0) region 2, all padding 0; one line a-b.
        let keys = ["a", "b", "stray"];
        let bodies: Vec<_> = keys
            .iter()
            .map(|key| wanted(key, 90.0, -1500.0, None))
            .collect();
        let springs = vec![Spring {
            strength: 0.35,
            ..spring("a", "b", 280.0)
        }];
        let ties = Ties {
            hubs: vec![hub("a", 0, 0.0), hub("b", 1, 0.0), hub("stray", 2, 0.0)],
            lines: vec![("a", "b")],
        };
        let mut layout = Layout::new();
        layout.sync(&bodies, springs, ties.clone());
        layout.put(&"a", -300.0, 0.0);
        layout.put(&"b", 300.0, 0.0);
        layout.put(&"stray", 0.0, 0.0);
        layout.settle(1000);

        let a = layout.position(&"a").unwrap();
        let b = layout.position(&"b").unwrap();
        let shape = layout.shape_of(&[&ties.hubs[2]]).unwrap();
        let clear = segment_to_shape(a, b, &shape);
        assert!(
            clear >= lines::LINE_GAP - 2.0,
            "the stray ended {clear} from the line"
        );
    }

    #[test]
    fn a_line_inside_one_group_clears_a_group_mate_off_it() {
        // "a" (-250, 0), "mate" (0, 0), "b" (250, 0), all region 0 with padding 30; one line a-b; group springs between each pair.
        let keys = ["a", "mate", "b"];
        let bodies: Vec<_> = keys
            .iter()
            .map(|key| wanted(key, 90.0, -1500.0, None))
            .collect();
        let pairs = [("a", "mate"), ("mate", "b"), ("a", "b")];
        let mut springs = Vec::new();
        for (from, to) in pairs {
            springs.push(Spring {
                strength: 0.35,
                ..spring(from, to, 160.0)
            });
        }
        let ties = Ties {
            hubs: vec![hub("a", 0, 30.0), hub("mate", 0, 30.0), hub("b", 0, 30.0)],
            lines: vec![("a", "b")],
        };
        let mut layout = Layout::new();
        layout.sync(&bodies, springs, ties.clone());
        layout.put(&"a", -250.0, 0.0);
        layout.put(&"mate", 0.0, 0.0);
        layout.put(&"b", 250.0, 0.0);
        layout.settle(1000);

        let a = layout.position(&"a").unwrap();
        let b = layout.position(&"b").unwrap();
        let shape = layout.shape_of(&[&ties.hubs[1]]).unwrap();
        let clear = segment_to_shape(a, b, &shape);
        assert!(clear > 0.0, "the mate still sits on the line");
    }

    #[test]
    fn two_talking_agents_that_start_on_one_point_stay_finite() {
        // "a" and "b" both start at (0, 0), in regions 0 and 1, with one line and one spring between them.
        let bodies = [
            wanted("a", 90.0, -1500.0, None),
            wanted("b", 90.0, -1500.0, None),
        ];
        let ties = Ties {
            hubs: vec![hub("a", 0, 0.0), hub("b", 1, 0.0)],
            lines: vec![("a", "b")],
        };
        let mut layout = Layout::new();
        layout.sync(&bodies, vec![spring("a", "b", 280.0)], ties);
        layout.put(&"a", 0.0, 0.0);
        layout.put(&"b", 0.0, 0.0);
        layout.settle(1000);

        let (ax, ay) = layout.position(&"a").unwrap();
        let (bx, by) = layout.position(&"b").unwrap();
        assert!(ax.is_finite() && ay.is_finite() && bx.is_finite() && by.is_finite());
        let apart = distance(&layout, "a", "b");
        assert!(apart > 100.0, "the two ended {apart} apart");
    }
}
