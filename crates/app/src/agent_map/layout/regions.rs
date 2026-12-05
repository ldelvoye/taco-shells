use super::ties::{keys_of, regions_of, split_by_weight};
use super::{Layout, Ties};
use crate::agent_map::geometry::gap_between;

// The numbers here were tuned by counting faults on random maps, not derived.
// Clear ground kept between two regions, beyond what each is painted.
const REGION_GAP: f32 = 24.0;
// How much of a missing gap one step restores.
const REGION_STRENGTH: f32 = 0.6;
// How far down the way from one region to another must point for the second to count as below the first.
const NAME_FACES: f32 = 0.5;

impl<K: Ord + Clone> Layout<K> {
    /// Pushes apart, whole, every two regions that are closer than they may be.
    pub(super) fn keep_regions_apart(&mut self, ties: &Ties<K>) {
        let regions = regions_of(&ties.hubs);
        let mut shapes = Vec::new();
        for region in &regions {
            shapes.push(self.shape_of(region));
        }

        for first in 0..regions.len() {
            for second in (first + 1)..regions.len() {
                let Some(first_shape) = &shapes[first] else {
                    continue;
                };
                let Some(second_shape) = &shapes[second] else {
                    continue;
                };
                let (gap, way) = gap_between(first_shape, second_shape);
                let first_padding = regions[first][0].padding;
                let second_padding = regions[second][0].padding;
                let mut wanted = REGION_GAP + first_padding + second_padding;
                // A region's name is written above it, so the lower of two regions needs room for it where it faces the upper one.
                if way.1 > NAME_FACES {
                    wanted += regions[second][0].name_room;
                }
                if way.1 < -NAME_FACES {
                    wanted += regions[first][0].name_room;
                }
                if gap >= wanted {
                    continue;
                }

                let mut first_keys = Vec::new();
                for hub in &regions[first] {
                    first_keys.extend(keys_of(hub));
                }
                let mut second_keys = Vec::new();
                for hub in &regions[second] {
                    second_keys.extend(keys_of(hub));
                }
                let push = (wanted - gap) * REGION_STRENGTH;
                let (first_share, second_share) =
                    split_by_weight(push, first_keys.len(), second_keys.len());
                let first_push = (-way.0 * first_share, -way.1 * first_share);
                let second_push = (way.0 * second_share, way.1 * second_share);
                self.nudge(&first_keys, first_push);
                self.nudge(&second_keys, second_push);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{distance, hub, spring, wanted};
    use super::super::{Hub, Layout, Ties};
    use crate::agent_map::geometry::gap_between;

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
}
