use super::ties::{hub_named, keys_of};
use super::{Hub, Layout, SMALLEST_LINE, Ties};
use crate::agent_map::geometry::Point;

// The numbers here were tuned by counting faults on random maps, not derived.
// How hard an agent that talks across regions is drawn to its own region's edge.
const EDGE_STRENGTH: f32 = 30.0;
// How far ahead of its group-mates it should end, toward the agent it talks to.
const EDGE_LEAD: f32 = 20.0;
// A group-mate farther than this to the side of the line is not in the way.
const EDGE_CORRIDOR: f32 = 80.0;
// The shortfall at which the pull to the edge reaches its full strength.
const EDGE_FULL_AT: f32 = 100.0;

struct InTheWay<'a, K> {
    // How far the group-mates reach along the way, measured from the agent's centre.
    front: f32,
    mates: Vec<&'a Hub<K>>,
}

pub(super) struct Blocked<'a, K> {
    // How far the agent still has to come forward to be clear of its group-mates.
    short: f32,
    way: Point,
    mates: Vec<&'a Hub<K>>,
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

    pub(super) fn blocked_way<'a>(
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
}

#[cfg(test)]
mod tests {
    use super::super::testing::{distance, hub, spring, wanted};
    use super::super::{Layout, Spring, Ties};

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
}
