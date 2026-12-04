use std::f32::consts::{PI, TAU};

use super::{Hub, Layout, SMALLEST_LINE, Ties, keys_of};
use crate::agent_map::geometry::{arc_half_width, arc_of};

// The numbers here were tuned by counting faults on random maps, not derived.
// Along the ring, the least room between the nearest dots of two batches.
pub(crate) const SPOKE_GAP: f32 = 46.0;
// Along the ring, the least room between a dashed line and the nearest dot.
pub(crate) const LINE_CLEARANCE: f32 = 56.0;
// How much of a missing gap between arcs one step restores.
const FLOOR_STRENGTH: f32 = 0.5;
// How hard neighbouring spokes turn away from each other.
const EVEN_STRENGTH: f32 = 0.05;
// Two spokes farther apart than this angle are left alone.
const EVEN_MOST: f32 = 2.1;
// The most the pull grows by as two spokes close on each other.
const EVEN_CAP: f32 = 6.0;
// The longest lever a dashed line turns its far agent with.
const EVEN_REACH: f32 = 320.0;
// The gap below which two spokes count as on top of each other.
const SMALLEST_GAP: f32 = 0.02;

enum Kind {
    Arc { radius: f32 },
    Line,
}

// One thing joined to a hub, as a direction from it: a batch's arc, or a dashed line to another hub.
struct Spoke<K> {
    kind: Kind,
    angle: f32,
    half: f32,
    // The distance at which a turn of the spoke becomes a push on its bodies.
    lever: f32,
    keys: Vec<K>,
    own_keys: Vec<K>,
    region: usize,
}

struct Pair {
    low: usize,
    high: usize,
    between: f32,
}

impl<K: Ord + Clone> Layout<K> {
    /// Turns each hub's arcs and dashed lines away from neighbours that are too close.
    pub(super) fn spread_spokes(&mut self, ties: &Ties<K>) {
        for hub in &ties.hubs {
            let spokes = self.spokes_around(hub, ties);
            if spokes.len() < 2 {
                continue;
            }
            let even = even_share(&spokes);
            let pairs = neighbouring_pairs(&spokes);
            for pair in pairs {
                let low = &spokes[pair.low];
                let high = &spokes[pair.high];
                let free = pair.between - low.half - high.half;
                self.keep_arcs_clear(low, high, free);
                self.turn_away(low, high, free, even);
            }
        }
    }

    fn spokes_around(&self, hub: &Hub<K>, ties: &Ties<K>) -> Vec<Spoke<K>> {
        let mut spokes = Vec::new();
        let Some(centre) = self.ahead(&hub.key) else {
            return spokes;
        };

        for fan in &hub.fans {
            let Some(anchor) = self.ahead(&fan.key) else {
                continue;
            };
            let arc = arc_of(centre, anchor, hub.least_arc);
            let half = arc_half_width(&arc, fan.count);
            spokes.push(Spoke {
                kind: Kind::Arc { radius: arc.radius },
                angle: arc.middle,
                half,
                lever: arc.radius,
                keys: vec![fan.key.clone()],
                own_keys: vec![fan.key.clone()],
                region: hub.region,
            });
        }

        for (first, second) in &ties.lines {
            let far_key = if *first == hub.key {
                second
            } else if *second == hub.key {
                first
            } else {
                continue;
            };
            let Some(far) = ties.hubs.iter().find(|other| other.key == *far_key) else {
                continue;
            };
            let Some(there) = self.ahead(&far.key) else {
                continue;
            };
            let across_x = there.0 - centre.0;
            let across_y = there.1 - centre.1;
            let distance = across_x.hypot(across_y);
            if distance < SMALLEST_LINE {
                continue;
            }

            // A far agent in another region turns with that whole region, so the region keeps its shape.
            let own_keys = keys_of(far);
            let mut keys = own_keys.clone();
            if far.region != hub.region {
                keys = Vec::new();
                for member in &ties.hubs {
                    if member.region == far.region {
                        keys.extend(keys_of(member));
                    }
                }
            }
            spokes.push(Spoke {
                kind: Kind::Line,
                angle: across_y.atan2(across_x),
                half: 0.0,
                lever: distance.min(EVEN_REACH),
                keys,
                own_keys,
                region: far.region,
            });
        }

        spokes.sort_by(|a, b| a.angle.total_cmp(&b.angle));
        spokes
    }

    fn keep_arcs_clear(&mut self, low: &Spoke<K>, high: &Spoke<K>, free: f32) {
        let low_is_arc = matches!(low.kind, Kind::Arc { .. });
        let high_is_arc = matches!(high.kind, Kind::Arc { .. });
        let mut arcs = 0.0;
        if low_is_arc {
            arcs += 1.0;
        }
        if high_is_arc {
            arcs += 1.0;
        }
        if arcs == 0.0 {
            return;
        }
        let floor = floor_between(low, high);
        if free >= floor {
            return;
        }
        // Only arcs give way here: a dashed line's direction is set by where its agents are.
        let turn = (floor - free) * FLOOR_STRENGTH / arcs;
        if low_is_arc {
            self.turn_spoke(low, &low.keys, turn, -1.0);
        }
        if high_is_arc {
            self.turn_spoke(high, &high.keys, turn, 1.0);
        }
    }

    fn turn_away(&mut self, low: &Spoke<K>, high: &Spoke<K>, free: f32, even: f32) {
        if free >= even {
            return;
        }
        let closest = free.max(SMALLEST_GAP);
        let closeness = (even / closest - 1.0).min(EVEN_CAP);
        let turn = closeness * EVEN_STRENGTH * self.heat;
        let both_lines = matches!(low.kind, Kind::Line) && matches!(high.kind, Kind::Line);
        let into_one_region = both_lines && low.region == high.region;
        let mut low_keys = &low.keys;
        let mut high_keys = &high.keys;
        // Two lines into one region would turn that region both ways at once, so each turns its own agent only.
        if into_one_region {
            low_keys = &low.own_keys;
            high_keys = &high.own_keys;
        }
        self.turn_spoke(low, low_keys, turn, -1.0);
        self.turn_spoke(high, high_keys, turn, 1.0);
    }

    // A turn is a push across the spoke, the angle times the lever; a positive sign is toward larger angles.
    fn turn_spoke(&mut self, spoke: &Spoke<K>, keys: &[K], turn: f32, sign: f32) {
        let along = spoke.lever * turn * sign;
        let push_x = -spoke.angle.sin() * along;
        let push_y = spoke.angle.cos() * along;
        self.nudge(keys, (push_x, push_y));
    }
}

// The angle each spoke would have to itself if the room the arcs leave were shared out evenly.
fn even_share<K>(spokes: &[Spoke<K>]) -> f32 {
    let mut taken = 0.0;
    for spoke in spokes {
        taken += 2.0 * spoke.half;
    }
    let free = (TAU - taken).max(0.0);
    let share = free / spokes.len() as f32;
    share.min(EVEN_MOST)
}

// Each spoke with the next one round; two spokes are one pair, taken the shorter way round.
fn neighbouring_pairs<K>(spokes: &[Spoke<K>]) -> Vec<Pair> {
    let count = spokes.len();
    let mut pairs = Vec::new();
    for index in 0..count {
        if count == 2 && index == 1 {
            break;
        }
        let mut low = index;
        let mut high = (index + 1) % count;
        let mut between = (spokes[high].angle - spokes[low].angle + TAU) % TAU;
        if count == 2 && between > PI {
            between = TAU - between;
            std::mem::swap(&mut low, &mut high);
        }
        pairs.push(Pair { low, high, between });
    }
    pairs
}

fn floor_between<K>(low: &Spoke<K>, high: &Spoke<K>) -> f32 {
    match (&low.kind, &high.kind) {
        (Kind::Arc { radius: first }, Kind::Arc { radius: second }) => {
            SPOKE_GAP / first.min(*second)
        }
        (Kind::Arc { radius }, Kind::Line) | (Kind::Line, Kind::Arc { radius }) => {
            LINE_CLEARANCE / radius
        }
        (Kind::Line, Kind::Line) => 0.0,
    }
}
