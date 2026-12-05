use std::collections::{BTreeMap, BTreeSet};

mod clear;
mod edge;
mod regions;
mod spokes;
#[cfg(test)]
mod testing;
mod ties;
mod untangle;

pub(crate) use spokes::{LINE_CLEARANCE, SPOKE_GAP};
pub(crate) use ties::{Fan, Hub, Line, Ties};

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
    use super::testing::{distance, hub, spring, wanted};
    use super::*;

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
}
