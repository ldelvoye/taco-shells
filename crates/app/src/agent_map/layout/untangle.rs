use super::ties::{hub_named, hubs_named, keys_of};
use super::{Hub, Layout, Line, SMALLEST_LINE, Ties};
use crate::agent_map::geometry::{Point, segments_cross};

// The numbers here were tuned by counting faults on random maps, not derived.
// How hard two crossing dashed lines pull their own ends together.
const UNTANGLE_STRENGTH: f32 = 40.0;
// How hard the nearest end of two crossing lines is pushed across the other line.
const CROSS_STRENGTH: f32 = 50.0;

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

impl<K: Ord + Clone> Layout<K> {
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

    fn spots_of(&self, hubs: &[&Hub<K>; 4]) -> Option<[Point; 4]> {
        let first = self.ahead(&hubs[0].key)?;
        let second = self.ahead(&hubs[1].key)?;
        let third = self.ahead(&hubs[2].key)?;
        let fourth = self.ahead(&hubs[3].key)?;
        Some([first, second, third, fourth])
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

    fn push_nearest_end_across(&mut self, hubs: &[&Hub<K>; 4], spots: &[Point; 4]) {
        let Some(nearest) = nearest_end(spots) else {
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
}

fn nearest_end(spots: &[Point; 4]) -> Option<CrossedEnd> {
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
    nearest
}

#[cfg(test)]
mod tests {
    use super::super::testing::{distance, hub, spring, wanted};
    use super::super::{Layout, Spring, Ties};
    use crate::agent_map::geometry::segments_cross;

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
