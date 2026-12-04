use super::{Layout, Ties, keys_of, regions_of, split_by_weight};
use crate::agent_map::geometry::gap_between;

// The numbers here were tuned by counting faults on random maps, not derived.
// Clear ground kept between two regions, beyond what each is painted.
const REGION_GAP: f32 = 24.0;
// How much of a missing gap one step restores.
const REGION_STRENGTH: f32 = 0.6;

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
                let wanted = REGION_GAP + first_padding + second_padding;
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
