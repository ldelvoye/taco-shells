use super::ties::{hub_named, keys_of, regions_of, split_by_weight};
use super::{Hub, Layout, SMALLEST_LINE, Ties};
use crate::agent_map::geometry::{Point, distance_between, nearest_on_segment, segment_to_shape};

// The numbers here were tuned by counting faults on random maps, not derived.
// Clear ground kept between a dashed line and what it does not join, beyond a region's painting.
const LINE_GAP: f32 = 12.0;
// How much of a missing clearance one step restores, before cooling.
const LINE_STRENGTH: f32 = 1.0;
// The most one step asks of a line that is deep inside something.
const LINE_PUSH_MOST: f32 = 40.0;

struct Obstacle<'a, K> {
    hubs: Vec<&'a Hub<K>>,
    room: f32,
}

impl<K: Ord + Clone> Layout<K> {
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

#[cfg(test)]
mod tests {
    use super::super::testing::{hub, spring, wanted};
    use super::super::{Layout, Spring, Ties};
    use super::LINE_GAP;
    use crate::agent_map::geometry::segment_to_shape;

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
            clear >= LINE_GAP - 2.0,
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
}
