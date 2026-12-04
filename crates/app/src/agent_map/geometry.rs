// The room one dot takes along its arc.
pub(crate) const ARC_GAP: f32 = 30.0;
// The widest angle between two neighbouring dots, for arcs close to their agent.
pub(crate) const MAX_ARC_STEP: f32 = 0.5;

pub(crate) type Point = (f32, f32);

/// One rounded corner of an outline: a straight run to `enter`, then a curve bending at `at` to `leave`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Corner {
    pub(crate) enter: Point,
    pub(crate) at: Point,
    pub(crate) leave: Point,
}

/// An arc of dots around an agent: its radius, the angle of its middle, and the angle between neighbours.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Arc {
    pub(crate) radius: f32,
    pub(crate) middle: f32,
    pub(crate) step: f32,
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

/// The four corners of a box, from its centre and half sizes.
pub(crate) fn box_corners(centre: Point, half_width: f32, half_height: f32) -> [Point; 4] {
    let left = centre.0 - half_width;
    let right = centre.0 + half_width;
    let top = centre.1 - half_height;
    let bottom = centre.1 + half_height;
    [(left, top), (right, top), (right, bottom), (left, bottom)]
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

#[cfg(test)]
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

/// The arc a batch is drawn on, from its agent's place, its own body's place and the least radius allowed.
pub(crate) fn arc_of(hub: Point, anchor: Point, least: f32) -> Arc {
    let reach = (anchor.0 - hub.0).hypot(anchor.1 - hub.1);
    let radius = reach.max(least);
    let middle = (anchor.1 - hub.1).atan2(anchor.0 - hub.0);
    let step = MAX_ARC_STEP.min(ARC_GAP / radius);
    Arc {
        radius,
        middle,
        step,
    }
}

/// The angle of each of `count` dots on an arc, in order.
pub(crate) fn arc_angles(arc: &Arc, count: usize) -> Vec<f32> {
    let middle_index = (count as f32 - 1.0) / 2.0;
    let mut angles = Vec::new();
    for index in 0..count {
        let angle = arc.middle + (index as f32 - middle_index) * arc.step;
        angles.push(angle);
    }
    angles
}

/// The point at an angle on an arc around a hub.
pub(crate) fn arc_point(hub: Point, arc: &Arc, angle: f32) -> Point {
    let x = hub.0 + arc.radius * angle.cos();
    let y = hub.1 + arc.radius * angle.sin();
    (x, y)
}

/// Half the angle an arc of `count` dots spans.
pub(crate) fn arc_half_width(arc: &Arc, count: usize) -> f32 {
    let gaps = count.saturating_sub(1) as f32;
    gaps * arc.step / 2.0
}

/// The widest gap any edge of either convex shape can prove, and the unit direction from the first to the second across it; negative when they overlap.
pub(crate) fn gap_between(first: &[Point], second: &[Point]) -> (f32, Point) {
    let mut best_gap = f32::NEG_INFINITY;
    let mut best_way = (1.0, 0.0);
    let sides = [(first, second, 1.0_f32), (second, first, -1.0_f32)];
    for (owner, other, sign) in sides {
        let centre = mean_of(owner);
        for (index, a) in owner.iter().enumerate() {
            let b = owner[(index + 1) % owner.len()];
            let mut normal = (b.1 - a.1, -(b.0 - a.0));
            let length = normal.0.hypot(normal.1);
            if length == 0.0 {
                continue;
            }
            normal = (normal.0 / length, normal.1 / length);
            let inward = (centre.0 - a.0) * normal.0 + (centre.1 - a.1) * normal.1;
            if inward > 0.0 {
                normal = (-normal.0, -normal.1);
            }
            let mut least = f32::INFINITY;
            for vertex in other {
                let offset = (vertex.0 - a.0) * normal.0 + (vertex.1 - a.1) * normal.1;
                least = least.min(offset);
            }
            if least > best_gap {
                best_gap = least;
                best_way = (normal.0 * sign, normal.1 * sign);
            }
        }
    }
    (best_gap, best_way)
}

/// Whether two segments cross.
pub(crate) fn segments_cross(a: Point, b: Point, c: Point, d: Point) -> bool {
    let d1 = turn(a, b, c);
    let d2 = turn(a, b, d);
    let d3 = turn(c, d, a);
    let d4 = turn(c, d, b);
    let splits_cd = (d1 > 0.0) != (d2 > 0.0);
    let splits_ab = (d3 > 0.0) != (d4 > 0.0);
    splits_cd && splits_ab
}

/// How far a segment stays from a convex shape; zero when it runs through it.
pub(crate) fn segment_to_shape(a: Point, b: Point, shape: &[Point]) -> f32 {
    if is_inside(shape, a) || is_inside(shape, b) {
        return 0.0;
    }
    let mut best = f32::INFINITY;
    for (index, c) in shape.iter().enumerate() {
        let d = shape[(index + 1) % shape.len()];
        if segments_cross(a, b, *c, d) {
            return 0.0;
        }
        let on_line = nearest_on_segment(a, b, *c);
        let corner_off_line = distance_between(on_line, *c);
        best = best.min(corner_off_line);
        for end in [a, b] {
            let on_edge = nearest_on_segment(*c, d, end);
            let end_off_edge = distance_between(on_edge, end);
            best = best.min(end_off_edge);
        }
    }
    best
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
    fn the_gap_between_two_shapes_points_from_the_first_and_is_negative_when_they_overlap() {
        let square = |x: f32, y: f32| {
            convex_hull(&[(x, y), (x + 10.0, y), (x + 10.0, y + 10.0), (x, y + 10.0)])
        };
        let (apart, way) = gap_between(&square(0.0, 0.0), &square(25.0, 0.0));
        assert!((apart - 15.0).abs() < 1e-3);
        assert!((way.0 - 1.0).abs() < 1e-3 && way.1.abs() < 1e-3);

        let (overlap, _) = gap_between(&square(0.0, 0.0), &square(6.0, 2.0));
        assert!((overlap + 4.0).abs() < 1e-3);

        // A wedge pointing at a square: the widest gap is proved by an edge of the second shape.
        let wedge = convex_hull(&[(0.0, 0.0), (10.0, 5.0), (0.0, 10.0)]);
        let (from_wedge, toward) = gap_between(&wedge, &square(25.0, 0.0));
        assert!((from_wedge - 15.0).abs() < 1e-3);
        assert!((toward.0 - 1.0).abs() < 1e-3 && toward.1.abs() < 1e-3);

        // A plus sign: neither shape holds a corner of the other, and they still overlap.
        let upright = convex_hull(&[(-5.0, -50.0), (5.0, -50.0), (5.0, 50.0), (-5.0, 50.0)]);
        let flat = convex_hull(&[(-50.0, -5.0), (50.0, -5.0), (50.0, 5.0), (-50.0, 5.0)]);
        let (crossed, _) = gap_between(&upright, &flat);
        assert!(crossed < 0.0);
    }

    #[test]
    fn a_segment_through_a_shape_is_at_no_distance_and_one_beside_it_at_its_nearest_approach() {
        let square = convex_hull(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]);
        assert_eq!(segment_to_shape((-5.0, 5.0), (15.0, 5.0), &square), 0.0);
        assert_eq!(segment_to_shape((2.0, 2.0), (30.0, 2.0), &square), 0.0);
        let beside = segment_to_shape((-5.0, 14.0), (15.0, 14.0), &square);
        assert!((beside - 4.0).abs() < 1e-3);
        assert!(segments_cross(
            (0.0, 0.0),
            (10.0, 10.0),
            (0.0, 10.0),
            (10.0, 0.0)
        ));
        assert!(!segments_cross(
            (0.0, 0.0),
            (10.0, 0.0),
            (0.0, 5.0),
            (10.0, 5.0)
        ));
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
