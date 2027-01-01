//! What the readers of building and engineering models share: places, bodies, and taking one body
//! out of another.

use crate::scene::{cross, dot, sub, unit};

pub(crate) type P3 = [f64; 3];
pub(crate) type P2 = [f64; 2];

pub(crate) fn add(a: P3, b: P3, k: f64) -> P3 {
    std::array::from_fn(|i| a[i] + b[i] * k)
}

/// Turned, scaled and moved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Place {
    pub(crate) rows: [P3; 3],
    pub(crate) to: P3,
}

impl Place {
    pub(crate) const HERE: Self = Self {
        rows: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        to: [0.; 3],
    };

    /// With its own axes (as columns) and its own beginning.
    pub(crate) fn of(axes: [P3; 3], to: P3) -> Self {
        Self {
            rows: std::array::from_fn(|i| std::array::from_fn(|k| axes[k][i])),
            to,
        }
    }

    /// At `to` with its z along `z`, and x as near to `x` as that allows.
    pub(crate) fn along(to: P3, z: Option<P3>, x: Option<P3>) -> Self {
        let z = z.and_then(unit).unwrap_or([0., 0., 1.]);
        let rough = x.and_then(unit).filter(|x| dot(*x, z).abs() < 0.999_999);
        let rough = rough.unwrap_or(if z[0].abs() < 0.9 {
            [1., 0., 0.]
        } else {
            [0., 1., 0.]
        });
        let x = unit(add(rough, z, -dot(rough, z))).unwrap_or([1., 0., 0.]);
        Self::of([x, cross(z, x), z], to)
    }

    pub(crate) fn at(&self, p: P3) -> P3 {
        std::array::from_fn(|i| dot(self.rows[i], p) + self.to[i])
    }

    /// A direction, turned.
    pub(crate) fn way(&self, p: P3) -> P3 {
        std::array::from_fn(|i| dot(self.rows[i], p))
    }

    pub(crate) fn axis(&self, k: usize) -> P3 {
        std::array::from_fn(|i| self.rows[i][k])
    }

    /// This place inside `outer`.
    pub(crate) fn within(&self, outer: &Self) -> Self {
        Self {
            rows: std::array::from_fn(|i| {
                std::array::from_fn(|k| (0..3).map(|j| outer.rows[i][j] * self.rows[j][k]).sum())
            }),
            to: outer.at(self.to),
        }
    }

    /// Back from this place, when it only turns and moves.
    pub(crate) fn back(&self, p: P3) -> P3 {
        let d = sub(p, self.to);
        std::array::from_fn(|k| dot(self.axis(k), d))
    }
}

/// A body's surface.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Body {
    pub(crate) points: Vec<P3>,
    pub(crate) tris: Vec<[u32; 3]>,
}

impl Body {
    pub(crate) fn placed(&self, place: &Place) -> Self {
        Self {
            points: self.points.iter().map(|p| place.at(*p)).collect(),
            tris: self.tris.clone(),
        }
    }

    pub(crate) fn join(&mut self, other: &Self) {
        let base = self.points.len() as u32;
        self.points.extend(&other.points);
        self.tris
            .extend(other.tris.iter().map(|t| t.map(|i| i + base)));
    }

    pub(crate) fn bounds(&self) -> Option<(P3, P3)> {
        crate::scene::bounds_of(self.points.iter().copied())
    }

    /// A flat face: an outline and the holes in it, in space.
    pub(crate) fn face(&mut self, rings: &[Vec<P3>]) {
        let Some(outer) = rings.first().filter(|r| r.len() >= 3) else {
            return;
        };
        // The direction it faces, from all its corners (Newell).
        let mut n = [0.; 3];
        let mut last = outer[outer.len() - 1];
        for &p in outer {
            for i in 0..3 {
                let (j, k) = ((i + 1) % 3, (i + 2) % 3);
                n[i] += (last[j] - p[j]) * (last[k] + p[k] - 2. * outer[0][k]);
            }
            last = p;
        }
        if rings.len() == 1 && outer.len() == 3 {
            let base = self.points.len() as u32;
            self.points.extend(outer);
            self.tris.push([base, base + 1, base + 2]);
            return;
        }
        let Some(n) = unit(n) else { return };
        let view = Place::along(outer[0], Some(n), None);
        let flat = |p: &P3| {
            let p = view.back(*p);
            [p[0], p[1]]
        };
        let rings2: Vec<Vec<P2>> = rings.iter().map(|r| r.iter().map(flat).collect()).collect();
        let base = self.points.len() as u32;
        self.points.extend(rings.iter().flatten());
        for t in cut(&rings2) {
            self.tris.push(t.map(|i| i + base));
        }
    }
}

/// Triangles of an outline with holes, as numbers of its corners counted through all rings.
pub(crate) fn cut(rings: &[Vec<P2>]) -> Vec<[u32; 3]> {
    let mut points: Vec<P2> = Vec::new();
    let mut holes = Vec::new();
    for (i, ring) in rings.iter().enumerate() {
        if i > 0 {
            holes.push(points.len() as u32);
        }
        points.extend(ring);
    }
    let mut out: Vec<u32> = Vec::new();
    earcut::Earcut::new().earcut(points.iter().copied(), &holes, &mut out);
    // Facing one way, whatever way the outline goes round.
    out.as_chunks::<3>()
        .0
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| points[i as usize]);
            let area = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
            if area < 0. { [t[0], t[2], t[1]] } else { *t }
        })
        .collect()
}

pub(crate) fn area(ring: &[P2]) -> f64 {
    let Some(mut last) = ring.last().copied() else {
        return 0.;
    };
    let mut sum = 0.;
    for &p in ring {
        sum += last[0] * p[1] - p[0] * last[1];
        last = p;
    }
    sum / 2.
}

/// `rings` pushed along `way`: a body closed at both ends, facing outwards.
pub(crate) fn pushed(rings: &[Vec<P2>], way: P3) -> Body {
    let mut body = Body::default();
    let mut rings: Vec<Vec<P2>> = rings.to_vec();
    for (i, ring) in rings.iter_mut().enumerate() {
        ring.dedup();
        if ring.len() > 1 && ring.first() == ring.last() {
            ring.pop();
        }
        if (area(ring) > 0.) != (i == 0) {
            ring.reverse();
        }
    }
    rings.retain(|r| r.len() >= 3);
    if rings.is_empty() {
        return body;
    }
    let up = way[2] >= 0.;
    let all: Vec<P2> = rings.iter().flatten().copied().collect();
    let n = all.len() as u32;
    body.points.extend(all.iter().map(|p| [p[0], p[1], 0.]));
    body.points
        .extend(all.iter().map(|p| [p[0] + way[0], p[1] + way[1], way[2]]));
    let turn = |t: [u32; 3], keep: bool| if keep { t } else { [t[0], t[2], t[1]] };
    for t in cut(&rings) {
        body.tris.push(turn(t, !up));
        body.tris.push(turn(t.map(|i| i + n), up));
    }
    let mut base = 0;
    for ring in &rings {
        let count = ring.len() as u32;
        for i in 0..count {
            let (a, b) = (base + i, base + (i + 1) % count);
            body.tris.push(turn([a, b, b + n], up));
            body.tris.push(turn([a, b + n, a + n], up));
        }
        base += count;
    }
    body
}

// ───────────────────────── Taking a body out of another ─────────────────────────

/// More triangles than this on either side, and a hole stays closed rather than taking seconds.
const MOST: usize = 4000;

#[derive(Clone)]
struct Plane {
    n: P3,
    w: f64,
}

#[derive(Clone)]
struct Side {
    corners: Vec<P3>,
    plane: Plane,
}

/// Space cut in two again and again by a body's faces: what is inside it, and what isn't.
#[derive(Default)]
struct Node {
    plane: Option<Plane>,
    front: Option<Box<Self>>,
    back: Option<Box<Self>>,
    sides: Vec<Side>,
}

impl Plane {
    fn flipped(&self) -> Self {
        Self {
            n: self.n.map(|c| -c),
            w: -self.w,
        }
    }

    /// Cuts `side`: what lies in this plane (facing its way, or the other), before it, behind it.
    fn split(&self, side: Side, near: f64, out: &mut [Vec<Side>; 4]) {
        let away: Vec<f64> = side
            .corners
            .iter()
            .map(|p| dot(self.n, *p) - self.w)
            .collect();
        let (front, back) = (
            away.iter().any(|d| *d > near),
            away.iter().any(|d| *d < -near),
        );
        match (front, back) {
            (false, false) => {
                let same = dot(self.n, side.plane.n) > 0.;
                out[usize::from(!same)].push(side);
            }
            (true, false) => out[2].push(side),
            (false, true) => out[3].push(side),
            (true, true) => {
                let (mut f, mut b) = (Vec::new(), Vec::new());
                let n = side.corners.len();
                for i in 0..n {
                    let k = (i + 1) % n;
                    let (p, q, dp, dq) = (side.corners[i], side.corners[k], away[i], away[k]);
                    if dp >= -near {
                        f.push(p);
                    }
                    if dp <= near {
                        b.push(p);
                    }
                    if (dp > near && dq < -near) || (dp < -near && dq > near) {
                        let t = dp / (dp - dq);
                        let m = std::array::from_fn(|i| p[i] + (q[i] - p[i]) * t);
                        f.push(m);
                        b.push(m);
                    }
                }
                for (corners, k) in [(f, 2), (b, 3)] {
                    if corners.len() >= 3 {
                        out[k].push(Side {
                            corners,
                            plane: side.plane.clone(),
                        });
                    }
                }
            }
        }
    }
}

impl Node {
    fn build(sides: Vec<Side>, near: f64) -> Self {
        let mut root = Self::default();
        root.add(sides, near);
        root
    }

    fn add(&mut self, sides: Vec<Side>, near: f64) {
        // A list of work, not calls in calls: a round body makes a deep tree.
        let mut work: Vec<(&mut Self, Vec<Side>)> = vec![(self, sides)];
        while let Some((node, sides)) = work.pop() {
            if sides.is_empty() {
                continue;
            }
            let plane = node
                .plane
                .get_or_insert_with(|| sides[sides.len() / 2].plane.clone())
                .clone();
            let mut out: [Vec<Side>; 4] = Default::default();
            for side in sides {
                plane.split(side, near, &mut out);
            }
            let [same, other, front, back] = out;
            node.sides.extend(same);
            node.sides.extend(other);
            if !front.is_empty() {
                work.push((&mut **node.front.get_or_insert_default(), front));
            }
            if !back.is_empty() {
                work.push((&mut **node.back.get_or_insert_default(), back));
            }
        }
    }

    fn turn_inside_out(&mut self) {
        let mut work = vec![self];
        while let Some(node) = work.pop() {
            for side in &mut node.sides {
                side.corners.reverse();
                side.plane = side.plane.flipped();
            }
            node.plane = node.plane.as_ref().map(Plane::flipped);
            std::mem::swap(&mut node.front, &mut node.back);
            work.extend(node.front.as_deref_mut());
            work.extend(node.back.as_deref_mut());
        }
    }

    /// The parts of `sides` that are not inside this body.
    fn outside(&self, sides: Vec<Side>, near: f64) -> Vec<Side> {
        let mut kept = Vec::new();
        let mut work = vec![(self, sides)];
        while let Some((node, sides)) = work.pop() {
            let Some(plane) = &node.plane else {
                kept.extend(sides);
                continue;
            };
            let mut out: [Vec<Side>; 4] = Default::default();
            for side in sides {
                plane.split(side, near, &mut out);
            }
            let [same, other, mut front, mut back] = out;
            front.extend(same);
            back.extend(other);
            match &node.front {
                Some(next) => work.push((next, front)),
                None => kept.extend(front),
            }
            if let Some(next) = &node.back {
                work.push((next, back));
            }
        }
        kept
    }

    fn clip(&mut self, by: &Self, near: f64) {
        let mut work = vec![self];
        while let Some(node) = work.pop() {
            node.sides = by.outside(std::mem::take(&mut node.sides), near);
            work.extend(node.front.as_deref_mut());
            work.extend(node.back.as_deref_mut());
        }
    }

    fn all(self) -> Vec<Side> {
        let mut out = Vec::new();
        let mut work = vec![self];
        while let Some(mut node) = work.pop() {
            out.append(&mut node.sides);
            work.extend(node.front.take().map(|n| *n));
            work.extend(node.back.take().map(|n| *n));
        }
        out
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        // One after another: a deep tree dropped by calls in calls would overrun the stack.
        let mut work: Vec<Box<Self>> = Vec::new();
        work.extend(self.front.take());
        work.extend(self.back.take());
        while let Some(mut node) = work.pop() {
            work.extend(node.front.take());
            work.extend(node.back.take());
        }
    }
}

fn sides(body: &Body) -> Vec<Side> {
    body.tris
        .iter()
        .filter_map(|t| {
            let corners = t.map(|i| body.points[i as usize]);
            let n = unit(cross(
                sub(corners[1], corners[0]),
                sub(corners[2], corners[0]),
            ))?;
            Some(Side {
                plane: Plane {
                    n,
                    w: dot(n, corners[0]),
                },
                corners: corners.to_vec(),
            })
        })
        .collect()
}

/// Whether the boxes around two bodies meet.
fn meet(a: &Body, b: &Body) -> bool {
    let (Some((a0, a1)), Some((b0, b1))) = (a.bounds(), b.bounds()) else {
        return false;
    };
    (0..3).all(|i| a0[i] <= b1[i] && b0[i] <= a1[i])
}

/// `body` without what of it is in `hole` (or, with `keep`, only that).
pub(crate) fn without(body: &Body, hole: &Body, keep: bool) -> Body {
    if !meet(body, hole) {
        return if keep { Body::default() } else { body.clone() };
    }
    if body.tris.len() > MOST || hole.tris.len() > MOST {
        return body.clone();
    }
    let size = body.bounds().map_or(1., |(a, b)| {
        (0..3).map(|i| b[i] - a[i]).fold(1e-9, f64::max)
    });
    let near = size * 1e-7;
    let mut a = Node::build(sides(body), near);
    let mut b = Node::build(sides(hole), near);
    let parts = if keep {
        a.turn_inside_out();
        b.clip(&a, near);
        b.turn_inside_out();
        a.clip(&b, near);
        b.clip(&a, near);
        let mut whole = a;
        whole.add(b.all(), near);
        whole.turn_inside_out();
        whole.all()
    } else {
        a.turn_inside_out();
        a.clip(&b, near);
        b.clip(&a, near);
        b.turn_inside_out();
        b.clip(&a, near);
        b.turn_inside_out();
        let mut whole = a;
        whole.add(b.all(), near);
        whole.turn_inside_out();
        whole.all()
    };
    let mut out = Body::default();
    for side in parts {
        let base = out.points.len() as u32;
        let n = side.corners.len() as u32;
        out.points.extend(side.corners);
        out.tris
            .extend((1..n - 1).map(|i| [base, base + i, base + i + 1]));
    }
    out
}
