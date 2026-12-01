pub(crate) type Point = (f32, f32);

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
}
