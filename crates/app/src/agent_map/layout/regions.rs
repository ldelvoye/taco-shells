use super::{Layout, keys_of, regions_of};
use crate::agent_map::geometry::gap_between;

// Clear ground kept between two regions, beyond what each is painted.
const REGION_GAP: f32 = 24.0;
// How much of a missing gap one step restores.
const REGION_STRENGTH: f32 = 0.6;

impl<K: Ord + Clone> Layout<K> {
    /// Pushes apart, whole, every two regions that are closer than they may be.
    pub(super) fn keep_regions_apart(&mut self) {
        let ties = self.ties.clone();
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
                let first_count = first_keys.len() as f32;
                let second_count = second_keys.len() as f32;
                let weight = first_count + second_count;
                let push = (wanted - gap) * REGION_STRENGTH;
                let first_share = push * second_count / weight;
                let second_share = push * first_count / weight;
                self.nudge(&first_keys, (-way.0 * first_share, -way.1 * first_share));
                self.nudge(&second_keys, (way.0 * second_share, way.1 * second_share));
            }
        }
    }
}
