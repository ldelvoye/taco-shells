use std::collections::{BTreeMap, BTreeSet};

use super::groups::convex_hull;

// Tuned by eye against the approved mockup, which ran d3-force with these values.
const HEAT_AT_WAKE: f32 = 0.7;
// Below this the layout counts as at rest and stops asking for frames.
const HEAT_AT_REST: f32 = 0.001;
const COOLING: f32 = 0.03;
const DRAG: f32 = 0.6;
// The pull is weaker sideways than up and down, so the map spreads wide rather than tall.
const CENTRE_PULL_X: f32 = 0.04;
const CENTRE_PULL_Y: f32 = 0.07;
const COLLISION_STRENGTH: f32 = 0.7;
const CLUSTER_MARGIN: f32 = 30.0;
const CLUSTER_STRENGTH: f32 = 0.175;
const BRIDGE_KEEP_OUT: f32 = 36.0;
const NEW_BODY_DISTANCE: f32 = 60.0;
const GOLDEN_ANGLE: f32 = 2.399_963;
const SMALLEST_DISTANCE: f32 = 1e-3;

type Point = (f32, f32);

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
}

/// A pull between two bodies toward a resting distance.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Spring<K> {
    pub(crate) from: K,
    pub(crate) to: K,
    pub(crate) length: f32,
    pub(crate) strength: f32,
}

/// Bodies that belong together and keep the others out: one part per member, its own body first.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cluster<K> {
    pub(crate) parts: Vec<Vec<K>>,
}

/// Bodies by key, the springs between them, and how much the layout still has to move.
#[derive(Clone, Debug)]
pub(crate) struct Layout<K: Ord + Clone> {
    bodies: BTreeMap<K, Body>,
    springs: Vec<Spring<K>>,
    clusters: Vec<Cluster<K>>,
    heat: f32,
}

impl<K: Ord + Clone> Layout<K> {
    /// An empty layout, at rest.
    pub(crate) fn new() -> Self {
        Self {
            bodies: BTreeMap::new(),
            springs: Vec::new(),
            clusters: Vec::new(),
            heat: 0.0,
        }
    }

    /// Makes the bodies, springs and clusters these; a body already there keeps its place, and any change wakes the layout.
    pub(crate) fn sync(
        &mut self,
        wanted: &[Wanted<K>],
        springs: Vec<Spring<K>>,
        clusters: Vec<Cluster<K>>,
    ) {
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
                x: anchor_x + NEW_BODY_DISTANCE * angle.cos(),
                y: anchor_y + NEW_BODY_DISTANCE * angle.sin(),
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

        if self.clusters != clusters {
            self.clusters = clusters;
            changed = true;
        }

        if changed {
            self.heat = HEAT_AT_WAKE;
        }
    }

    /// One step; false once the layout is at rest.
    pub(crate) fn tick(&mut self) -> bool {
        if self.at_rest() {
            return false;
        }
        self.heat -= self.heat * COOLING;
        self.pull_springs();

        let heat = self.heat;
        let mut bodies: Vec<&mut Body> = self.bodies.values_mut().collect();
        push_apart_by_charge(&mut bodies, heat);
        pull_to_centre(&mut bodies, heat);
        self.keep_clusters_apart();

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

    fn keep_clusters_apart(&mut self) {
        for cluster in &self.clusters {
            let mut shapes: Vec<(Vec<Point>, Point)> = Vec::new();
            let mut firsts: Vec<Point> = Vec::new();
            for part in &cluster.parts {
                let mut places = Vec::new();
                for key in part {
                    if let Some(body) = self.bodies.get(key) {
                        places.push((body.x, body.y));
                    }
                }
                if places.is_empty() {
                    continue;
                }
                firsts.push(places[0]);
                shapes.push((convex_hull(&places), mean_of(&places)));
            }
            if shapes.is_empty() {
                continue;
            }
            let centre = mean_of(&firsts);

            for (key, body) in self.bodies.iter_mut() {
                let member = cluster.parts.iter().any(|part| part.contains(key));
                if member {
                    continue;
                }
                let at = (body.x, body.y);
                let clear = CLUSTER_MARGIN + body.radius;
                let bridge_clear = BRIDGE_KEEP_OUT + body.radius;
                let mut pushes = Vec::new();
                for (hull, part_centre) in &shapes {
                    pushes.push(push_out_of(hull, *part_centre, at, clear));
                }
                for first in &firsts {
                    pushes.push(push_off_bridge(*first, centre, at, bridge_clear));
                }
                for (push_x, push_y) in pushes.into_iter().flatten() {
                    body.velocity_x += push_x;
                    body.velocity_y += push_y;
                }
            }
        }
    }
}

fn mean_of(places: &[Point]) -> Point {
    let count = places.len() as f32;
    let sum_x: f32 = places.iter().map(|place| place.0).sum();
    let sum_y: f32 = places.iter().map(|place| place.1).sum();
    (sum_x / count, sum_y / count)
}

fn distance_between(a: Point, b: Point) -> f32 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

fn nearest_on_segment(start: Point, end: Point, from: Point) -> Point {
    let along = (end.0 - start.0, end.1 - start.1);
    let length_squared = along.0 * along.0 + along.1 * along.1;
    if length_squared == 0.0 {
        return start;
    }
    let toward = (from.0 - start.0, from.1 - start.1);
    let share = (toward.0 * along.0 + toward.1 * along.1) / length_squared;
    let clamped = share.clamp(0.0, 1.0);
    (start.0 + along.0 * clamped, start.1 + along.1 * clamped)
}

fn nearest_on_outline(outline: &[Point], from: Point) -> Point {
    let mut nearest = outline[0];
    let mut least = distance_between(nearest, from);
    for (index, start) in outline.iter().enumerate() {
        let end = outline[(index + 1) % outline.len()];
        let candidate = nearest_on_segment(*start, end, from);
        let apart = distance_between(candidate, from);
        if apart < least {
            least = apart;
            nearest = candidate;
        }
    }
    nearest
}

fn is_inside(hull: &[Point], place: Point) -> bool {
    if hull.len() < 3 {
        return false;
    }
    for (index, start) in hull.iter().enumerate() {
        let end = hull[(index + 1) % hull.len()];
        let along = (end.0 - start.0, end.1 - start.1);
        let toward = (place.0 - start.0, place.1 - start.1);
        let turn = along.0 * toward.1 - along.1 * toward.0;
        if turn < 0.0 {
            return false;
        }
    }
    true
}

fn push_out_of(hull: &[Point], centre: Point, at: Point, clear: f32) -> Option<Point> {
    let nearest = nearest_on_outline(hull, at);
    let to_edge = distance_between(nearest, at);
    let mut from = nearest;
    let mut size = clear - to_edge;
    if is_inside(hull, at) {
        from = centre;
        size = clear + to_edge;
    } else if to_edge >= clear {
        return None;
    }
    Some(pushed_away(from, at, size, (1.0, 0.0)))
}

fn push_off_bridge(start: Point, end: Point, at: Point, clear: f32) -> Option<Point> {
    let nearest = nearest_on_segment(start, end, at);
    let apart = distance_between(nearest, at);
    if apart >= clear {
        return None;
    }
    let along = (end.0 - start.0, end.1 - start.1);
    let length = along.0.hypot(along.1);
    let mut normal = (1.0, 0.0);
    if length > 0.0 {
        normal = (-along.1 / length, along.0 / length);
    }
    Some(pushed_away(nearest, at, clear - apart, normal))
}

fn pushed_away(from: Point, at: Point, size: f32, fallback: Point) -> Point {
    let dx = at.0 - from.0;
    let dy = at.1 - from.1;
    let apart = dx.hypot(dy);
    let mut unit = fallback;
    if apart > 0.0 {
        unit = (dx / apart, dy / apart);
    }
    let push = size * CLUSTER_STRENGTH;
    (unit.0 * push, unit.1 * push)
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

    fn distance(layout: &Layout<&'static str>, a: &'static str, b: &'static str) -> f32 {
        let (ax, ay) = layout.position(&a).unwrap();
        let (bx, by) = layout.position(&b).unwrap();
        (bx - ax).hypot(by - ay)
    }

    #[test]
    fn two_bodies_on_a_spring_come_to_rest_about_its_length_apart() {
        let mut layout = Layout::new();
        let bodies = [wanted("a", 10.0, 0.0, None), wanted("b", 10.0, 0.0, None)];
        layout.sync(&bodies, vec![spring("a", "b", 100.0)], Vec::new());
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
        layout.sync(&bodies, Vec::new(), Vec::new());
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
        layout.sync(&two, springs.clone(), Vec::new());
        layout.settle(1000);
        assert!(layout.at_rest());

        layout.sync(&two, springs.clone(), Vec::new());
        assert!(layout.at_rest());

        let clusters = vec![Cluster {
            parts: vec![vec!["a"], vec!["b"]],
        }];
        layout.sync(&two, springs.clone(), clusters.clone());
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
        layout.sync(&three, springs, clusters);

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
            layout.sync(&bodies, springs.clone(), Vec::new());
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
        layout.sync(&three, chain, Vec::new());
        layout.settle(1000);

        let two = [three[0].clone(), three[1].clone()];
        let springs = vec![spring("a", "b", 80.0), spring("b", "gone", 80.0)];
        layout.sync(&two, springs.clone(), Vec::new());

        assert_eq!(layout.position(&"c"), None);
        layout.settle(1000);
        assert!(layout.position(&"a").is_some());
        assert!(layout.at_rest());

        let one = [three[0].clone()];
        layout.sync(&one, springs, Vec::new());
        assert!(!layout.at_rest());
    }

    #[test]
    fn a_body_outside_a_cluster_is_pushed_out_of_it_and_its_members_stay_together() {
        let members = ["a", "b", "c"];
        let mut bodies: Vec<_> = members
            .iter()
            .map(|key| wanted(key, 20.0, -30.0, None))
            .collect();
        bodies.push(wanted("d", 20.0, -30.0, Some("b")));
        let springs = vec![
            spring("a", "b", 80.0),
            spring("b", "c", 80.0),
            spring("a", "c", 160.0),
        ];
        let mut layout = Layout::new();
        let one_part = Cluster {
            parts: vec![members.to_vec()],
        };
        layout.sync(&bodies, springs, vec![one_part]);
        layout.settle(1000);

        let mut places = Vec::new();
        for key in members {
            places.push(layout.position(&key).unwrap());
        }
        let hull = convex_hull(&places);
        let centre = mean_of(&places);
        let outsider = layout.position(&"d").unwrap();

        assert!(!is_inside(&hull, outsider));
        let nearest = nearest_on_outline(&hull, outsider);
        let off_the_shape = distance_between(nearest, outsider);
        assert!(off_the_shape >= 20.0, "d is {off_the_shape} off the shape");

        let outsider_reach = distance_between(centre, outsider);
        let mut farthest = 0.0_f32;
        for place in &places {
            farthest = farthest.max(distance_between(centre, *place));
        }
        assert!(
            outsider_reach < farthest,
            "d is {outsider_reach} from the centre, the farthest member {farthest}"
        );

        for (index, first) in members.iter().enumerate() {
            for second in &members[index + 1..] {
                let apart = distance(&layout, first, second);
                assert!(
                    apart < 160.0 * 1.5,
                    "{first} and {second} are {apart} apart"
                );
            }
        }
    }

    #[test]
    fn a_body_wanted_between_two_parts_ends_off_the_bridge_that_joins_them() {
        let bodies = [
            wanted("a", 20.0, -30.0, None),
            wanted("b", 20.0, -30.0, None),
            wanted("c", 20.0, -30.0, Some("a")),
        ];
        let springs = vec![
            spring("a", "b", 200.0),
            spring("c", "a", 100.0),
            spring("c", "b", 100.0),
        ];
        let cluster = Cluster {
            parts: vec![vec!["a"], vec!["b"]],
        };
        let mut layout = Layout::new();
        layout.sync(&bodies, springs, vec![cluster]);
        layout.settle(1000);

        let a = layout.position(&"a").unwrap();
        let b = layout.position(&"b").unwrap();
        let c = layout.position(&"c").unwrap();
        let nearest = nearest_on_segment(a, b, c);
        let off_the_bridge = distance_between(nearest, c);
        let wanted_off = BRIDGE_KEEP_OUT + 20.0;
        assert!(
            off_the_bridge > wanted_off - 1.0,
            "c is {off_the_bridge} off the bridge, wanted more than {wanted_off}"
        );
    }
}
