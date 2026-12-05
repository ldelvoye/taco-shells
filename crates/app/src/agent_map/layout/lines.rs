use super::{Hub, Layout, Line, SMALLEST_LINE, Ties, keys_of, regions_of, split_by_weight};
use crate::agent_map::geometry::{
    Point, distance_between, nearest_on_segment, segment_to_shape, segments_cross,
};

// The numbers here were tuned by counting faults on random maps, not derived.
// How hard an agent that talks across regions is drawn to its own region's edge.
const EDGE_STRENGTH: f32 = 30.0;
// How far ahead of its group-mates it should end, toward the agent it talks to.
const EDGE_LEAD: f32 = 20.0;
// A group-mate farther than this to the side of the line is not in the way.
const EDGE_CORRIDOR: f32 = 80.0;
// The shortfall at which the pull to the edge reaches its full strength.
const EDGE_FULL_AT: f32 = 100.0;
// How hard two crossing dashed lines pull their own ends together.
const UNTANGLE_STRENGTH: f32 = 40.0;
// How hard the nearest end of two crossing lines is pushed across the other line.
const CROSS_STRENGTH: f32 = 50.0;
// Clear ground kept between a dashed line and what it does not join, beyond a region's painting.
pub(super) const LINE_GAP: f32 = 12.0;
// How much of a missing clearance one step restores, before cooling.
const LINE_STRENGTH: f32 = 1.0;
// The most one step asks of a line that is deep inside something.
const LINE_PUSH_MOST: f32 = 40.0;

struct InTheWay<'a, K> {
    // How far the group-mates reach along the way, measured from the agent's centre.
    front: f32,
    mates: Vec<&'a Hub<K>>,
}

struct Blocked<'a, K> {
    // How far the agent still has to come forward to be clear of its group-mates.
    short: f32,
    way: Point,
    mates: Vec<&'a Hub<K>>,
}

struct Crossing<'a, K> {
    hubs: [&'a Hub<K>; 4],
    spots: [Point; 4],
}

struct CrossedEnd {
    end: usize,
    // The end's distance from the other line, signed by the side of `normal` it is on.
    off: f32,
    normal: Point,
    line: [usize; 2],
}

struct Obstacle<'a, K> {
    hubs: Vec<&'a Hub<K>>,
    room: f32,
}

impl<K: Ord + Clone> Layout<K> {
    /// Draws each agent that talks across regions to its own region's edge on that side.
    pub(super) fn draw_to_the_edge(&mut self, ties: &Ties<K>) {
        for (first_key, second_key) in &ties.lines {
            let Some(first) = hub_named(ties, first_key) else {
                continue;
            };
            let Some(second) = hub_named(ties, second_key) else {
                continue;
            };
            if first.region == second.region {
                continue;
            }
            self.pull_to_the_edge(ties, first, second);
            self.pull_to_the_edge(ties, second, first);
        }
    }

    /// Pulls the agents of two crossing dashed lines round until the lines run clear of each other.
    pub(super) fn untangle(&mut self, ties: &Ties<K>) {
        for first_index in 0..ties.lines.len() {
            for second_index in (first_index + 1)..ties.lines.len() {
                let first = &ties.lines[first_index];
                let second = &ties.lines[second_index];
                let Some(crossing) = self.crossing_of(ties, first, second) else {
                    continue;
                };
                self.push_nearest_end_across(&crossing.hubs, &crossing.spots);
                self.pull_ends_together(ties, &crossing.hubs, &crossing.spots);
            }
        }
    }

    /// Whether a dashed line still crosses another, or an agent that talks across regions still has a group-mate in its way.
    pub(super) fn is_tangled(&self, ties: &Ties<K>) -> bool {
        for (index, first) in ties.lines.iter().enumerate() {
            for second in &ties.lines[index + 1..] {
                let crossing = self.crossing_of(ties, first, second);
                if crossing.is_some() {
                    return true;
                }
            }
        }
        for (first_key, second_key) in &ties.lines {
            let Some(first) = hub_named(ties, first_key) else {
                continue;
            };
            let Some(second) = hub_named(ties, second_key) else {
                continue;
            };
            if first.region == second.region {
                continue;
            }
            let first_blocked = self.blocked_way(ties, first, second);
            let second_blocked = self.blocked_way(ties, second, first);
            if first_blocked.is_some() || second_blocked.is_some() {
                return true;
            }
        }
        false
    }

    /// Pushes a dashed line and what it does not join apart sideways.
    pub(super) fn keep_lines_clear(&mut self, ties: &Ties<K>) {
        for (first_key, second_key) in &ties.lines {
            let Some(first) = hub_named(ties, first_key) else {
                continue;
            };
            let Some(second) = hub_named(ties, second_key) else {
                continue;
            };
            let Some(a) = self.ahead(&first.key) else {
                continue;
            };
            let Some(b) = self.ahead(&second.key) else {
                continue;
            };
            let length = (b.0 - a.0).hypot(b.1 - a.1);
            if length < SMALLEST_LINE {
                continue;
            }
            let along = ((b.0 - a.0) / length, (b.1 - a.1) / length);
            let sideways = (-along.1, along.0);
            let mut ends = keys_of(first);
            ends.extend(keys_of(second));

            let obstacles = obstacles_of(ties, first, second);
            for obstacle in &obstacles {
                self.push_off(obstacle, &ends, (a, b), (along, sideways));
            }
        }
    }

    fn spots_of(&self, hubs: &[&Hub<K>; 4]) -> Option<[Point; 4]> {
        let first = self.ahead(&hubs[0].key)?;
        let second = self.ahead(&hubs[1].key)?;
        let third = self.ahead(&hubs[2].key)?;
        let fourth = self.ahead(&hubs[3].key)?;
        Some([first, second, third, fourth])
    }

    fn pull_to_the_edge(&mut self, ties: &Ties<K>, own: &Hub<K>, peer: &Hub<K>) {
        let Some(blocked) = self.blocked_way(ties, own, peer) else {
            return;
        };
        let way = blocked.way;
        let share = (blocked.short / EDGE_FULL_AT).min(1.0);
        let pull = share * EDGE_STRENGTH * self.heat;
        let own_keys = keys_of(own);
        let mut their_keys = Vec::new();
        for mate in &blocked.mates {
            their_keys.extend(keys_of(mate));
        }
        let back = pull * own_keys.len() as f32 / their_keys.len() as f32;
        self.nudge(&own_keys, (way.0 * pull, way.1 * pull));
        self.nudge(&their_keys, (-way.0 * back, -way.1 * back));
    }

    fn blocked_way<'a>(
        &self,
        ties: &'a Ties<K>,
        own: &Hub<K>,
        peer: &Hub<K>,
    ) -> Option<Blocked<'a, K>> {
        let here = self.ahead(&own.key)?;
        let there = self.ahead(&peer.key)?;
        let apart = (there.0 - here.0).hypot(there.1 - here.1);
        if apart < SMALLEST_LINE {
            return None;
        }
        let way = ((there.0 - here.0) / apart, (there.1 - here.1) / apart);
        let in_the_way = self.mates_in_the_way(ties, own, here, way)?;
        let short = in_the_way.front + EDGE_LEAD;
        if short <= 0.0 {
            return None;
        }
        Some(Blocked {
            short,
            way,
            mates: in_the_way.mates,
        })
    }

    fn crossing_of<'a>(
        &self,
        ties: &'a Ties<K>,
        first: &Line<K>,
        second: &Line<K>,
    ) -> Option<Crossing<'a, K>> {
        let shares_an_end = first.0 == second.0
            || first.0 == second.1
            || first.1 == second.0
            || first.1 == second.1;
        if shares_an_end {
            return None;
        }
        let names = [&first.0, &first.1, &second.0, &second.1];
        let hubs = hubs_named(ties, names)?;
        let spots = self.spots_of(&hubs)?;
        if !segments_cross(spots[0], spots[1], spots[2], spots[3]) {
            return None;
        }
        Some(Crossing { hubs, spots })
    }

    fn mates_in_the_way<'a>(
        &self,
        ties: &'a Ties<K>,
        own: &Hub<K>,
        here: Point,
        way: Point,
    ) -> Option<InTheWay<'a, K>> {
        let mut front = f32::NEG_INFINITY;
        let mut mates = Vec::new();
        for mate in &ties.hubs {
            if mate.region != own.region || mate.key == own.key {
                continue;
            }
            let Some((middle, radius)) = self.bounds_of(&[mate]) else {
                continue;
            };
            let middle_aside = (middle.0 - here.0) * -way.1 + (middle.1 - here.1) * way.0;
            if middle_aside.abs() - radius > EDGE_CORRIDOR {
                continue;
            }
            let Some(shape) = self.shape_of(&[mate]) else {
                continue;
            };
            let mut reach = f32::NEG_INFINITY;
            for point in &shape {
                let toward = (point.0 - here.0, point.1 - here.1);
                let aside = toward.0 * -way.1 + toward.1 * way.0;
                if aside.abs() > EDGE_CORRIDOR {
                    continue;
                }
                let along = toward.0 * way.0 + toward.1 * way.1;
                reach = reach.max(along);
            }
            if reach == f32::NEG_INFINITY {
                continue;
            }
            front = front.max(reach);
            mates.push(mate);
        }
        if mates.is_empty() {
            return None;
        }
        Some(InTheWay { front, mates })
    }

    fn push_nearest_end_across(&mut self, hubs: &[&Hub<K>; 4], spots: &[Point; 4]) {
        // Each end of one line, with the two ends of the other line it is measured against.
        let ends = [(0, [2, 3]), (1, [2, 3]), (2, [0, 1]), (3, [0, 1])];
        let mut nearest: Option<CrossedEnd> = None;
        for (end, line) in ends {
            let from = spots[line[0]];
            let to = spots[line[1]];
            let line_x = to.0 - from.0;
            let line_y = to.1 - from.1;
            let length = line_x.hypot(line_y);
            if length < SMALLEST_LINE {
                continue;
            }
            let normal = (-line_y / length, line_x / length);
            let off = (spots[end].0 - from.0) * normal.0 + (spots[end].1 - from.1) * normal.1;
            let closer = match &nearest {
                Some(best) => off.abs() < best.off.abs(),
                None => true,
            };
            if closer {
                nearest = Some(CrossedEnd {
                    end,
                    off,
                    normal,
                    line,
                });
            }
        }
        let Some(nearest) = nearest else {
            return;
        };

        let mut side = 1.0;
        if nearest.off >= 0.0 {
            side = -1.0;
        }
        let push = CROSS_STRENGTH * self.heat;
        let across = (
            nearest.normal.0 * side * push,
            nearest.normal.1 * side * push,
        );
        let end_keys = keys_of(hubs[nearest.end]);
        self.nudge(&end_keys, across);
        let back = (-across.0 * 0.5, -across.1 * 0.5);
        for other in nearest.line {
            let other_keys = keys_of(hubs[other]);
            self.nudge(&other_keys, back);
        }
    }

    fn pull_ends_together(&mut self, ties: &Ties<K>, hubs: &[&Hub<K>; 4], spots: &[Point; 4]) {
        for (from, to) in [(0, 1), (1, 0), (2, 3), (3, 2)] {
            let dx = spots[to].0 - spots[from].0;
            let dy = spots[to].1 - spots[from].1;
            let apart = dx.hypot(dy);
            if apart < SMALLEST_LINE {
                continue;
            }
            let own = hubs[from];
            let way = (dx / apart, dy / apart);
            let pull = UNTANGLE_STRENGTH * self.heat;
            let own_keys = keys_of(own);
            let forward = (way.0 * pull, way.1 * pull);
            self.nudge(&own_keys, forward);

            let mut their_keys = Vec::new();
            for mate in &ties.hubs {
                if mate.region == own.region && mate.key != own.key {
                    their_keys.extend(keys_of(mate));
                }
            }
            if their_keys.is_empty() {
                continue;
            }
            let back = pull * own_keys.len() as f32 / their_keys.len() as f32;
            let backward = (-way.0 * back, -way.1 * back);
            self.nudge(&their_keys, backward);
        }
    }

    fn push_off(
        &mut self,
        obstacle: &Obstacle<K>,
        ends: &[K],
        segment: (Point, Point),
        axes: (Point, Point),
    ) {
        let (a, b) = segment;
        let (along, sideways) = axes;
        let room = obstacle.room;
        let Some((middle, radius)) = self.bounds_of(&obstacle.hubs) else {
            return;
        };
        let nearest = nearest_on_segment(a, b, middle);
        let middle_off = distance_between(nearest, middle);
        if middle_off - radius >= room {
            return;
        }
        let Some(shape) = self.shape_of(&obstacle.hubs) else {
            return;
        };
        let distance = segment_to_shape(a, b, &shape);
        if distance >= room {
            return;
        }

        let length = (b.0 - a.0).hypot(b.1 - a.1);
        let (low, high) = sideways_span(&shape, a, length, room, (along, sideways));
        let to_one_side = room - low;
        let to_the_other = room + high;
        let mut side = 1.0;
        let mut need = to_one_side;
        if to_the_other < to_one_side {
            side = -1.0;
            need = to_the_other;
        }
        if need <= 0.0 {
            return;
        }

        let push = need.min(LINE_PUSH_MOST) * LINE_STRENGTH * self.heat;
        let mut their_keys = Vec::new();
        for hub in &obstacle.hubs {
            their_keys.extend(keys_of(hub));
        }
        let (their_share, end_share) = split_by_weight(push, their_keys.len(), ends.len());
        let theirs = (
            sideways.0 * side * their_share,
            sideways.1 * side * their_share,
        );
        let ours = (
            -sideways.0 * side * end_share,
            -sideways.1 * side * end_share,
        );
        self.nudge(&their_keys, theirs);
        self.nudge(ends, ours);
    }
}

fn hub_named<'a, K: PartialEq>(ties: &'a Ties<K>, key: &K) -> Option<&'a Hub<K>> {
    ties.hubs.iter().find(|hub| hub.key == *key)
}

fn hubs_named<'a, K: PartialEq>(ties: &'a Ties<K>, keys: [&K; 4]) -> Option<[&'a Hub<K>; 4]> {
    let first = hub_named(ties, keys[0])?;
    let second = hub_named(ties, keys[1])?;
    let third = hub_named(ties, keys[2])?;
    let fourth = hub_named(ties, keys[3])?;
    Some([first, second, third, fourth])
}

// What a line must stay clear of: a region that holds neither of its ends, whole; and in a region that holds one, each other agent on its own, since the line has to run through that region.
fn obstacles_of<'a, K: Ord>(
    ties: &'a Ties<K>,
    first: &Hub<K>,
    second: &Hub<K>,
) -> Vec<Obstacle<'a, K>> {
    let mut found = Vec::new();
    for region in regions_of(&ties.hubs) {
        let mut holds_an_end = false;
        for hub in &region {
            if hub.key == first.key || hub.key == second.key {
                holds_an_end = true;
            }
        }
        if !holds_an_end {
            let room = LINE_GAP + region[0].padding;
            found.push(Obstacle { hubs: region, room });
            continue;
        }
        for hub in region {
            if hub.key == first.key || hub.key == second.key {
                continue;
            }
            found.push(Obstacle {
                hubs: vec![hub],
                room: LINE_GAP,
            });
        }
    }
    found
}

fn sideways_span(
    shape: &[Point],
    start: Point,
    length: f32,
    room: f32,
    axes: (Point, Point),
) -> (f32, f32) {
    let (along, sideways) = axes;
    let mut low = f32::INFINITY;
    let mut high = f32::NEG_INFINITY;
    for point in shape {
        let toward = (point.0 - start.0, point.1 - start.1);
        let far = toward.0 * along.0 + toward.1 * along.1;
        if far < -room || far > length + room {
            continue;
        }
        let off = toward.0 * sideways.0 + toward.1 * sideways.1;
        low = low.min(off);
        high = high.max(off);
    }
    if low != f32::INFINITY {
        return (low, high);
    }
    for point in shape {
        let toward = (point.0 - start.0, point.1 - start.1);
        let off = toward.0 * sideways.0 + toward.1 * sideways.1;
        low = low.min(off);
        high = high.max(off);
    }
    (low, high)
}
