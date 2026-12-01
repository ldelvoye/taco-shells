pub(crate) type Point = (f32, f32);

/// One rounded corner of an outline: a straight run to `enter`, then a curve bending at `at` to `leave`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Corner {
    pub(crate) enter: Point,
    pub(crate) at: Point,
    pub(crate) leave: Point,
}

/// The corners of a convex hull, rounded so each curve stays within `depth` of its point and no cut is longer than `most`.
pub(crate) fn rounded(outline: &[Point], depth: f32, most: f32) -> Vec<Corner> {
    let mut corners = Vec::new();
    if outline.len() < 3 {
        for at in outline {
            corners.push(Corner {
                enter: *at,
                at: *at,
                leave: *at,
            });
        }
        return corners;
    }

    let count = outline.len();
    for (index, at) in outline.iter().enumerate() {
        let before = outline[(index + count - 1) % count];
        let after = outline[(index + 1) % count];
        let d_in = distance_between(*at, before);
        let d_out = distance_between(*at, after);
        if d_in <= 0.0 || d_out <= 0.0 {
            corners.push(Corner {
                enter: *at,
                at: *at,
                leave: *at,
            });
            continue;
        }
        let u_in = ((before.0 - at.0) / d_in, (before.1 - at.1) / d_in);
        let u_out = ((after.0 - at.0) / d_out, (after.1 - at.1) / d_out);

        let mut cut = most.min(d_in / 2.0).min(d_out / 2.0);
        let alignment = u_in.0 * u_out.0 + u_in.1 * u_out.1;
        let half_cos = ((1.0 + alignment) / 2.0).sqrt();
        // Edges that double back give no curve to bound.
        if half_cos >= 1e-3 {
            let deepest_cut = 2.0 * depth / half_cos;
            cut = cut.min(deepest_cut);
        }
        corners.push(Corner {
            enter: (at.0 + u_in.0 * cut, at.1 + u_in.1 * cut),
            at: *at,
            leave: (at.0 + u_out.0 * cut, at.1 + u_out.1 * cut),
        });
    }
    corners
}

/// The convex hull of these points, counter-clockwise from the lowest-x point; fewer than three distinct points come back as they are.
pub(crate) fn convex_hull(points: &[Point]) -> Vec<Point> {
    let mut sorted = points.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    sorted.dedup();
    if sorted.len() < 3 {
        return sorted;
    }

    let mut lower: Vec<Point> = Vec::new();
    for point in &sorted {
        extend_chain(&mut lower, *point);
    }
    let mut upper: Vec<Point> = Vec::new();
    for point in sorted.iter().rev() {
        extend_chain(&mut upper, *point);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

pub(crate) fn mean_of(places: &[Point]) -> Point {
    let count = places.len() as f32;
    let sum_x: f32 = places.iter().map(|place| place.0).sum();
    let sum_y: f32 = places.iter().map(|place| place.1).sum();
    (sum_x / count, sum_y / count)
}

pub(crate) fn distance_between(a: Point, b: Point) -> f32 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

pub(crate) fn nearest_on_segment(start: Point, end: Point, from: Point) -> Point {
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

pub(crate) fn nearest_on_outline(outline: &[Point], from: Point) -> Point {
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

// The outline must be wound as convex_hull returns it.
pub(crate) fn is_inside(outline: &[Point], place: Point) -> bool {
    if outline.len() < 3 {
        return false;
    }
    for (index, start) in outline.iter().enumerate() {
        let end = outline[(index + 1) % outline.len()];
        let along = (end.0 - start.0, end.1 - start.1);
        let toward = (place.0 - start.0, place.1 - start.1);
        let turn = along.0 * toward.1 - along.1 * toward.0;
        if turn < 0.0 {
            return false;
        }
    }
    true
}

fn turn(origin: Point, a: Point, b: Point) -> f32 {
    (a.0 - origin.0) * (b.1 - origin.1) - (a.1 - origin.1) * (b.0 - origin.0)
}

fn extend_chain(chain: &mut Vec<Point>, next: Point) {
    while chain.len() >= 2 {
        let last = chain[chain.len() - 1];
        let before = chain[chain.len() - 2];
        let bends_left = turn(before, last, next) > 0.0;
        if bends_left {
            break;
        }
        chain.pop();
    }
    chain.push(next);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hull_keeps_only_the_corners_of_the_shape_around_the_points() {
        let square = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        let mut crowded = square.to_vec();
        crowded.push((5.0, 5.0));
        crowded.push((5.0, 0.0));
        let hull = convex_hull(&crowded);
        assert_eq!(hull, square.to_vec());
        assert!(is_inside(&hull, (5.0, 5.0)));
        assert!(!is_inside(&hull, (15.0, 5.0)));

        let pair = [(3.0, 1.0), (8.0, 4.0)];
        assert_eq!(convex_hull(&pair), pair.to_vec());
        assert_eq!(convex_hull(&[]), Vec::<Point>::new());
    }

    #[test]
    fn a_rounded_corner_is_cut_by_the_smallest_of_its_limits_and_its_curve_stays_within_depth() {
        let square = |side: f32| [(0.0, 0.0), (side, 0.0), (side, side), (0.0, side)];
        let curve_middle = |corner: &Corner| {
            let sum_x = corner.enter.0 + 2.0 * corner.at.0 + corner.leave.0;
            let sum_y = corner.enter.1 + 2.0 * corner.at.1 + corner.leave.1;
            (sum_x / 4.0, sum_y / 4.0)
        };

        let generous = rounded(&square(100.0), 100.0, 1000.0);
        assert_eq!(generous[0].enter, (0.0, 50.0));
        assert_eq!(generous[0].leave, (50.0, 0.0));
        assert_eq!(generous[1].enter, generous[0].leave);

        let tight = rounded(&square(100.0), 5.0, 1000.0);
        let cut = 2.0 * 5.0 / std::f32::consts::FRAC_1_SQRT_2;
        assert!((tight[0].enter.1 - cut).abs() < 1e-3);
        assert!((tight[0].leave.0 - cut).abs() < 1e-3);

        let capped = rounded(&square(1000.0), 100.0, 140.0);
        assert_eq!(capped[0].enter, (0.0, 140.0));

        for (corners, depth) in [(&generous, 100.0), (&tight, 5.0), (&capped, 100.0)] {
            for corner in corners {
                let nearest = curve_middle(corner);
                let from_corner = distance_between(nearest, corner.at);
                assert!(from_corner <= depth + 1e-3);
            }
        }

        let pair = [(3.0, 1.0), (8.0, 4.0)];
        let flat = rounded(&pair, 10.0, 140.0);
        let expected: Vec<Corner> = pair
            .iter()
            .map(|at| Corner {
                enter: *at,
                at: *at,
                leave: *at,
            })
            .collect();
        assert_eq!(flat, expected);
    }
}
