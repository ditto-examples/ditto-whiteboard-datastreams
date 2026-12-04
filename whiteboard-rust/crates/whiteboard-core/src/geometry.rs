//! Geometry follows BoardGeometry.swift/kt, including rounding and fragment lineage.
use crate::*;
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
type Segment = (Point, Point);
type Interval = (f64, f64);

pub fn sample(points: &[Point], max: usize) -> Vec<Point> {
    assert!(max >= 2);
    if points.len() <= max {
        return points.to_vec();
    }
    (0..max)
        .map(|i| points[i * (points.len() - 1) / (max - 1)])
        .collect()
}
pub fn simplify(points: &[Point], tolerance: f64) -> Vec<Point> {
    if points.len() <= 2 {
        let mut p = points.to_vec();
        p.dedup();
        return p;
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut pending = vec![(0, points.len() - 1)];
    while let Some((start, end)) = pending.pop() {
        let mut farthest = None;
        let mut distance = tolerance;
        for i in start + 1..end {
            let d = point_distance(points[i], points[start], points[end]);
            if d > distance {
                distance = d;
                farthest = Some(i);
            }
        }
        if let Some(i) = farthest {
            keep[i] = true;
            pending.push((start, i));
            pending.push((i, end));
        }
    }
    points
        .iter()
        .enumerate()
        .filter_map(|(i, p)| keep[i].then_some(*p))
        .collect()
}
pub fn child_id(parent: &ObjectId, eraser: &OperationId, index: usize) -> ObjectId {
    let mut h = Sha256::new();
    fn string(h: &mut Sha256, s: &str) {
        h.update((s.len() as u64).to_be_bytes());
        h.update(s.as_bytes());
    }
    string(&mut h, &parent.origin.sender_peer_key);
    h.update(parent.origin.sender_sequence.to_be_bytes());
    string(&mut h, &parent.fragment_digest);
    string(&mut h, &eraser.sender_peer_key);
    h.update(eraser.sender_sequence.to_be_bytes());
    h.update((index as u64).to_be_bytes());
    ObjectId {
        origin: parent.origin.clone(),
        fragment_digest: format!("{:x}", h.finalize()),
    }
}
pub fn object_order(a: &Object, b: &Object) -> Ordering {
    a.stamp()
        .cmp(b.stamp())
        .then_with(|| {
            utf16_cmp(
                &a.id().origin.sender_peer_key,
                &b.id().origin.sender_peer_key,
            )
        })
        .then(
            a.id()
                .origin
                .sender_sequence
                .cmp(&b.id().origin.sender_sequence),
        )
        .then_with(|| utf16_cmp(&a.id().fragment_digest, &b.id().fragment_digest))
}
pub fn path_segments(p: &[Point]) -> Vec<Segment> {
    if p.len() == 1 {
        vec![(p[0], p[0])]
    } else {
        p.windows(2).map(|w| (w[0], w[1])).collect()
    }
}
pub fn object_segments(o: &Object) -> Vec<Segment> {
    let rect = |left, top, right, bottom| {
        path_segments(&[
            Point::new(left, top),
            Point::new(right, top),
            Point::new(right, bottom),
            Point::new(left, bottom),
            Point::new(left, top),
        ])
    };
    match o {
        Object::Freehand { points, .. } => path_segments(points),
        Object::Line { start, end, .. } => vec![(*start, *end)],
        Object::Rectangle {
            start: s, end: e, ..
        } => rect(s.x.min(e.x), s.y.min(e.y), s.x.max(e.x), s.y.max(e.y)),
        Object::Ellipse {
            start: s, end: e, ..
        } => {
            let cx = (s.x + e.x) as f64 / 2.;
            let cy = (s.y + e.y) as f64 / 2.;
            let rx = (e.x - s.x).abs() as f64 / 2.;
            let ry = (e.y - s.y).abs() as f64 / 2.;
            let points: Vec<_> = (0..=32)
                .map(|i| {
                    let a = std::f64::consts::TAU * i as f64 / 32.;
                    Point::new((cx + rx * a.cos()) as i32, (cy + ry * a.sin()) as i32)
                })
                .collect();
            path_segments(&points)
        }
        Object::Text {
            anchor: a,
            text,
            size,
            ..
        } => rect(
            a.x,
            a.y - size * 5 / 4,
            a.x + size.max(&((utf16_len(text) as i32) * size * 3 / 5)),
            a.y,
        ),
    }
}
pub fn erase(objects: &[Object], id: &OperationId, path: &[Point], radius: i32) -> Vec<Object> {
    let segments = path_segments(path);
    let mut ordered = objects.to_vec();
    ordered.sort_by(object_order);
    let mut result = Vec::new();
    for (index, o) in ordered.iter().enumerate() {
        let cutoff = radius as f64 + o.width() as f64 / 2.;
        let mut survivors = if let Object::Freehand { points, .. } = o {
            if points.len() == 1 {
                if segments
                    .iter()
                    .any(|(a, b)| point_distance(points[0], *a, *b) <= cutoff)
                {
                    vec![]
                } else {
                    vec![o.clone()]
                }
            } else {
                split_stroke(o, id, &segments, cutoff)
            }
        } else if object_segments(o).iter().any(|(a, b)| {
            segments
                .iter()
                .any(|(c, d)| segment_distance(*a, *b, *c, *d) <= cutoff)
        }) {
            vec![]
        } else {
            vec![o.clone()]
        };
        let available = 512usize.saturating_sub(result.len() + ordered.len() - 1 - index);
        if survivors.len() > available {
            survivors.sort_by(|a, b| {
                point_count(b)
                    .cmp(&point_count(a))
                    .then_with(|| object_order(a, b))
            });
            survivors.truncate(available);
            survivors.sort_by(object_order);
        }
        result.extend(survivors);
    }
    result
}
fn point_count(o: &Object) -> usize {
    if let Object::Freehand { points, .. } = o {
        points.len()
    } else {
        i32::MAX as usize
    }
}
fn split_stroke(o: &Object, id: &OperationId, segments: &[Segment], radius: f64) -> Vec<Object> {
    let Object::Freehand { points, .. } = o else {
        unreachable!()
    };
    if segments.is_empty() {
        return vec![o.clone()];
    }
    let mut fragments = Vec::new();
    let mut current = Vec::new();
    let mut touched = false;
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let mut intervals: Vec<_> = segments
            .iter()
            .flat_map(|(c, d)| capsule_intervals(a, b, *c, *d, radius))
            .collect();
        intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut merged: Vec<Interval> = Vec::new();
        for interval in intervals {
            if let Some(last) = merged.last_mut().filter(|last| interval.0 <= last.1) {
                last.1 = last.1.max(interval.1);
            } else {
                merged.push(interval)
            }
        }
        if merged.is_empty() {
            append_segment(&mut current, a, b);
            continue;
        }
        touched = true;
        let mut cursor = 0f64;
        for (start, end) in merged {
            if start > cursor {
                append_segment(&mut current, along(a, b, cursor), along(a, b, start));
            }
            if current.len() >= 2 {
                fragments.push(current.clone());
            }
            current.clear();
            cursor = cursor.max(end);
        }
        if cursor < 1. {
            append_segment(&mut current, along(a, b, cursor), b);
        }
    }
    if current.len() >= 2 {
        fragments.push(current)
    }
    if !touched {
        return vec![o.clone()];
    }
    let mut indexed: Vec<_> = fragments.into_iter().enumerate().collect();
    indexed.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(&b.0)));
    indexed.truncate(16);
    indexed.sort_by_key(|v| v.0);
    indexed
        .into_iter()
        .map(|(i, p)| {
            let mut child = o.clone();
            if let Object::Freehand {
                id: oid, points, ..
            } = &mut child
            {
                *oid = child_id(oid, id, i);
                *points = p;
            }
            child
        })
        .collect()
}
fn append_segment(p: &mut Vec<Point>, a: Point, b: Point) {
    if p.last() != Some(&a) {
        p.push(a)
    }
    if p.last() != Some(&b) {
        p.push(b)
    }
}
fn along(a: Point, b: Point, t: f64) -> Point {
    Point::new(
        (a.x as f64 + (b.x - a.x) as f64 * t + 0.5).floor() as i32,
        (a.y as f64 + (b.y - a.y) as f64 * t + 0.5).floor() as i32,
    )
    .clamped()
}
fn intersect(a: Option<Interval>, b: Option<Interval>) -> Option<Interval> {
    let (a, b) = (a?, b?);
    let s = a.0.max(b.0);
    let e = a.1.min(b.1);
    (s <= e).then_some((s, e))
}
fn linear(o: f64, s: f64, l: f64, u: f64) -> Option<Interval> {
    if s == 0. {
        return (l..=u).contains(&o).then_some((0., 1.));
    }
    let a = (l - o) / s;
    let b = (u - o) / s;
    Some((a.min(b), a.max(b)))
}
fn circle(a: Point, b: Point, c: Point, r: f64) -> Option<Interval> {
    let dx = (b.x - a.x) as f64;
    let dy = (b.y - a.y) as f64;
    let fx = (a.x - c.x) as f64;
    let fy = (a.y - c.y) as f64;
    let aa = dx * dx + dy * dy;
    if aa == 0. {
        return (fx * fx + fy * fy <= r * r).then_some((0., 1.));
    }
    let bb = 2. * (fx * dx + fy * dy);
    let cc = fx * fx + fy * fy - r * r;
    let disc = bb * bb - 4. * aa * cc;
    if disc < 0. {
        return None;
    }
    let root = disc.sqrt();
    intersect(
        Some(((-bb - root) / (2. * aa), (-bb + root) / (2. * aa))),
        Some((0., 1.)),
    )
}
fn capsule_intervals(a: Point, b: Point, c: Point, d: Point, r: f64) -> Vec<Interval> {
    let mut out = vec![circle(a, b, c, r), circle(a, b, d, r)];
    let vx = (d.x - c.x) as f64;
    let vy = (d.y - c.y) as f64;
    let len = vx * vx + vy * vy;
    if len > 0. {
        let dx = (b.x - a.x) as f64;
        let dy = (b.y - a.y) as f64;
        let rx = (a.x - c.x) as f64;
        let ry = (a.y - c.y) as f64;
        out.push(intersect(
            linear(rx * vx + ry * vy, dx * vx + dy * vy, 0., len),
            linear(
                rx * vy - ry * vx,
                dx * vy - dy * vx,
                -r * len.sqrt(),
                r * len.sqrt(),
            ),
        ));
    }
    out.into_iter()
        .filter_map(|i| intersect(i, Some((0., 1.))))
        .filter(|i| i.1 - i.0 > 1e-9)
        .collect()
}
fn point_distance(p: Point, a: Point, b: Point) -> f64 {
    let dx = (b.x - a.x) as f64;
    let dy = (b.y - a.y) as f64;
    let t = if dx == 0. && dy == 0. {
        0.
    } else {
        (((p.x - a.x) as f64 * dx + (p.y - a.y) as f64 * dy) / (dx * dx + dy * dy)).clamp(0., 1.)
    };
    (p.x as f64 - a.x as f64 - t * dx).hypot(p.y as f64 - a.y as f64 - t * dy)
}
fn segment_distance(a: Point, b: Point, c: Point, d: Point) -> f64 {
    fn orient(p: Point, q: Point, r: Point) -> i64 {
        (q.y - p.y) as i64 * (r.x - q.x) as i64 - (q.x - p.x) as i64 * (r.y - q.y) as i64
    }
    fn on(p: Point, q: Point, r: Point) -> bool {
        (p.x.min(r.x)..=p.x.max(r.x)).contains(&q.x) && (p.y.min(r.y)..=p.y.max(r.y)).contains(&q.y)
    }
    let (o1, o2, o3, o4) = (
        orient(a, b, c),
        orient(a, b, d),
        orient(c, d, a),
        orient(c, d, b),
    );
    if ((o1 > 0) != (o2 > 0) && (o3 > 0) != (o4 > 0))
        || (o1 == 0 && on(a, c, b))
        || (o2 == 0 && on(a, d, b))
        || (o3 == 0 && on(c, a, d))
        || (o4 == 0 && on(c, b, d))
    {
        return 0.;
    }
    point_distance(a, c, d)
        .min(point_distance(b, c, d))
        .min(point_distance(c, a, b))
        .min(point_distance(d, a, b))
}
