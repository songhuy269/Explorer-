//! Curves and curved faces of STEP and IFC files as points and triangles.

use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

use crate::geo::{Body, P2, P3, Place, add, area, cut};
use crate::scene::{cross, dot, sub, unit};
use crate::step::{File, Record, Val};

/// Around a circle, in steps of this angle.
const STEP: f64 = PI / 16.;

/// Reads shapes out of a file's records.
pub(crate) struct Shapes<'f> {
    pub(crate) file: &'f File,
    /// An angle of the file in radians
    pub(crate) angle: f64,
}

fn steps(sweep: f64) -> usize {
    ((sweep.abs() / STEP - 1e-6).ceil() as usize).clamp(1, 400)
}

fn near(a: P3, b: P3) -> f64 {
    let d = sub(a, b);
    dot(d, d).sqrt()
}

/// A curve or a surface in one direction: its degree and its knots.
#[derive(Clone, Debug)]
struct Basis {
    degree: usize,
    knots: Vec<f64>,
    count: usize,
}

impl Basis {
    fn new(degree: usize, count: usize, times: &[f64], values: &[f64]) -> Option<Self> {
        let mut knots = Vec::new();
        for (n, v) in times.iter().zip(values) {
            knots.extend(std::iter::repeat_n(*v, (*n as usize).min(1000)));
        }
        (degree >= 1 && degree < 20 && count > degree && knots.len() == count + degree + 1)
            .then_some(Self {
                degree,
                knots,
                count,
            })
    }

    /// Evenly knotted, for curves that leave their knots out.
    fn even(degree: usize, count: usize) -> Option<Self> {
        let inner = count.checked_sub(degree)?;
        let mut times = vec![1.; inner + 1];
        times[0] = (degree + 1) as f64;
        times[inner] = (degree + 1) as f64;
        let values: Vec<f64> = (0..=inner).map(|i| i as f64).collect();
        Self::new(degree, count, &times, &values)
    }

    fn range(&self) -> (f64, f64) {
        (self.knots[self.degree], self.knots[self.count])
    }

    /// The first point that counts at `t`, and how much each from there on does.
    fn at(&self, t: f64) -> (usize, Vec<f64>) {
        let (low, high) = self.range();
        let t = t.clamp(low, high);
        let p = self.degree;
        let mut span = p;
        while span + 1 < self.count && t >= self.knots[span + 1] {
            span += 1;
        }
        let mut n = vec![1.];
        for d in 1..=p {
            let mut next = vec![0.; d + 1];
            for (i, v) in n.iter().enumerate() {
                let (a, b) = (self.knots[span + 1 + i - d], self.knots[span + 1 + i]);
                let k = if b > a { (t - a) / (b - a) } else { 0. };
                next[i] += v * (1. - k);
                next[i + 1] += v * k;
            }
            n = next;
        }
        (span - p, n)
    }

    /// Places to look at the curve: a few between each pair of knots.
    fn samples(&self, each: usize) -> Vec<f64> {
        let (low, high) = self.range();
        let mut out = vec![low];
        for pair in self.knots[self.degree..=self.count].windows(2) {
            if pair[1] > pair[0] {
                out.extend(
                    (1..=each).map(|i| pair[0] + (pair[1] - pair[0]) * i as f64 / each as f64),
                );
            }
        }
        if let Some(last) = out.last_mut() {
            *last = high;
        }
        out
    }
}

struct Spline {
    basis: Basis,
    points: Vec<P3>,
    weights: Vec<f64>,
}

impl Spline {
    fn at(&self, t: f64) -> P3 {
        let (from, parts) = self.basis.at(t);
        let (mut sum, mut whole) = ([0.; 3], 0.);
        for (i, k) in parts.iter().enumerate() {
            let w = k * self.weights.get(from + i).copied().unwrap_or(1.);
            sum = add(sum, self.points[from + i], w);
            whole += w;
        }
        sum.map(|c| c / whole)
    }

    fn points(&self) -> Vec<P3> {
        let each = if self.basis.degree == 1 {
            1
        } else {
            (48 / self.basis.count).clamp(4, 16)
        };
        self.basis
            .samples(each)
            .into_iter()
            .map(|t| self.at(t))
            .collect()
    }
}

/// A curved surface, and where a point of it lies on it.
enum Surface {
    Cylinder(Place, f64),
    Cone(Place, f64, f64),
    Sphere(Place, f64),
    Torus(Place, f64, f64),
    /// A line pushed along a way
    Pushed(Vec<P3>, P3),
    /// A line turned around an axis
    Turned(Place, Vec<P3>),
    Spline(Box<Patch>),
}

struct Patch {
    u: Basis,
    v: Basis,
    /// Row by row of `u`
    points: Vec<P3>,
    weights: Vec<f64>,
    /// Points looked up first when a place on it is searched
    grid: Vec<(P2, P3)>,
}

impl Patch {
    fn at(&self, p: P2) -> P3 {
        let ((i0, a), (j0, b)) = (self.u.at(p[0]), self.v.at(p[1]));
        let (mut sum, mut whole) = ([0.; 3], 0.);
        for (i, ka) in a.iter().enumerate() {
            for (j, kb) in b.iter().enumerate() {
                let at = (i0 + i) * self.v.count + j0 + j;
                let w = ka * kb * self.weights.get(at).copied().unwrap_or(1.);
                sum = add(sum, self.points[at], w);
                whole += w;
            }
        }
        sum.map(|c| c / whole)
    }

    fn find(&self, p: P3, from: Option<P2>) -> P2 {
        let nearest = || {
            self.grid
                .iter()
                .min_by(|a, b| near(a.1, p).total_cmp(&near(b.1, p)))
                .map_or([0.; 2], |g| g.0)
        };
        let ((u0, u1), (v0, v1)) = (self.u.range(), self.v.range());
        let (du, dv) = ((u1 - u0) * 1e-5, (v1 - v0) * 1e-5);
        let refine = |mut at: P2| {
            for _ in 0..12 {
                let here = self.at(at);
                let off = sub(p, here);
                let su = if at[0] + du <= u1 { du } else { -du };
                let sv = if at[1] + dv <= v1 { dv } else { -dv };
                let a = sub(self.at([at[0] + su, at[1]]), here).map(|c| c / su);
                let b = sub(self.at([at[0], at[1] + sv]), here).map(|c| c / sv);
                let (aa, ab, bb) = (dot(a, a), dot(a, b), dot(b, b));
                let (pa, pb) = (dot(off, a), dot(off, b));
                let det = aa * bb - ab * ab;
                if det.abs() < 1e-300 {
                    break;
                }
                let next = [
                    (at[0] + (pa * bb - pb * ab) / det).clamp(u0, u1),
                    (at[1] + (pb * aa - pa * ab) / det).clamp(v0, v1),
                ];
                let moved = ((next[0] - at[0]) / du).abs() + ((next[1] - at[1]) / dv).abs();
                at = next;
                if moved < 1e-3 {
                    break;
                }
            }
            at
        };
        let size = self
            .grid
            .first()
            .zip(self.grid.last())
            .map_or(1., |(a, b)| near(a.1, b.1));
        if let Some(from) = from {
            let at = refine(from);
            if near(self.at(at), p) < size * 1e-3 + 1e-9 {
                return at;
            }
        }
        refine(nearest())
    }
}

/// How far along a line of points the nearest place to `p` is, and how far off.
fn along(line: &[P3], p: P3) -> f64 {
    let (mut best, mut at) = (f64::INFINITY, 0.);
    for (i, pair) in line.windows(2).enumerate() {
        let d = sub(pair[1], pair[0]);
        let t = (dot(sub(p, pair[0]), d) / dot(d, d).max(1e-300)).clamp(0., 1.);
        let off = near(add(pair[0], d, t), p);
        if off < best {
            (best, at) = (off, i as f64 + t);
        }
    }
    at
}

fn on(line: &[P3], at: f64) -> P3 {
    let at = at.clamp(0., (line.len() - 1) as f64);
    let i = (at.floor() as usize).min(line.len().saturating_sub(2));
    let next = line.get(i + 1).copied().unwrap_or(line[i]);
    add(line[i], sub(next, line[i]), at - i as f64)
}

impl Surface {
    fn at(&self, p: P2) -> P3 {
        let (sin, cos) = p[0].sin_cos();
        match self {
            Self::Cylinder(place, r) => place.at([r * cos, r * sin, p[1]]),
            Self::Cone(place, r, tan) => {
                let r = r + p[1] * tan;
                place.at([r * cos, r * sin, p[1]])
            }
            Self::Sphere(place, r) => {
                let (up, out) = p[1].sin_cos();
                place.at([r * out * cos, r * out * sin, r * up])
            }
            Self::Torus(place, big, small) => {
                let (up, out) = p[1].sin_cos();
                let r = big + small * out;
                place.at([r * cos, r * sin, small * up])
            }
            Self::Pushed(line, way) => add(on(line, p[0]), *way, p[1]),
            Self::Turned(place, line) => {
                let q = place.back(on(line, p[1]));
                place.at([q[0] * cos - q[1] * sin, q[0] * sin + q[1] * cos, q[2]])
            }
            Self::Spline(patch) => patch.at(p),
        }
    }

    fn find(&self, p: P3, from: Option<P2>) -> P2 {
        let turn = |q: P3| q[1].atan2(q[0]);
        match self {
            Self::Cylinder(place, _) | Self::Cone(place, ..) => {
                let q = place.back(p);
                [turn(q), q[2]]
            }
            Self::Sphere(place, _) => {
                let q = place.back(p);
                [turn(q), q[2].atan2(q[0].hypot(q[1]))]
            }
            Self::Torus(place, big, _) => {
                let q = place.back(p);
                [turn(q), q[2].atan2(q[0].hypot(q[1]) - big)]
            }
            Self::Pushed(line, way) => {
                let flat = |q: P3| add(q, *way, -dot(q, *way));
                let level: Vec<P3> = line.iter().map(|q| flat(*q)).collect();
                let at = along(&level, flat(p));
                [at, dot(sub(p, on(line, at)), *way)]
            }
            Self::Turned(place, line) => {
                let level = |q: P3| {
                    let q = place.back(q);
                    [q[0].hypot(q[1]), 0., q[2]]
                };
                let flat: Vec<P3> = line.iter().map(|q| level(*q)).collect();
                let at = along(&flat, level(p));
                [turn(place.back(p)) - turn(place.back(on(line, at))), at]
            }
            Self::Spline(patch) => patch.find(p, from),
        }
    }

    /// After how much each way begins again (nought: never).
    fn periods(&self) -> P2 {
        match self {
            Self::Torus(..) => [TAU, TAU],
            Self::Pushed(..) | Self::Spline(_) => [0., 0.],
            _ => [TAU, 0.],
        }
    }

    /// The longest step a triangle may take each way and still follow the surface.
    fn steps(&self) -> P2 {
        match self {
            Self::Cylinder(..) | Self::Cone(..) => [STEP * 1.01, f64::INFINITY],
            Self::Sphere(..) | Self::Torus(..) => [STEP * 1.01, STEP * 1.01],
            Self::Pushed(..) => [1.01, f64::INFINITY],
            Self::Turned(..) => [STEP * 1.01, 1.01],
            Self::Spline(patch) => {
                let step = |b: &Basis| {
                    let (low, high) = b.range();
                    let parts = if b.degree == 1 {
                        (b.count - 1) as f64
                    } else {
                        ((b.count - b.degree) * 4).clamp(6, 60) as f64
                    };
                    (high - low) / parts * 1.01
                };
                [step(&patch.u), step(&patch.v)]
            }
        }
    }
}

impl Shapes<'_> {
    fn lead(&self) -> usize {
        self.file.lead
    }

    pub(crate) fn point(&self, id: u32) -> Option<P3> {
        self.file.triple(id)
    }

    /// An axis placement of two or three dimensions.
    pub(crate) fn place(&self, id: u32) -> Option<Place> {
        let record = self.file.get(id)?;
        let k = self.lead();
        let to = self.point(record.id(k)?)?;
        let way = |i: usize| record.id(k + i).and_then(|id| self.point(id));
        Some(if record.name == "AXIS2PLACEMENT2D" {
            Place::along(to, None, way(1))
        } else {
            Place::along(to, way(1), way(2))
        })
    }

    /// The corners a list of points names.
    fn points_of(&self, list: &Val) -> Vec<P3> {
        list.ids().iter().filter_map(|id| self.point(*id)).collect()
    }

    fn spline(&self, r: &Record) -> Option<Spline> {
        let k = self.lead();
        if !r.parts.is_empty() {
            let base = r.part("BSPLINECURVE")?;
            let points = self.points_of(base.get(1)?);
            let degree = base.first()?.num()? as usize;
            let basis = match r.part("BSPLINECURVEWITHKNOTS") {
                Some(knots) => Basis::new(
                    degree,
                    points.len(),
                    &knots.first()?.numbers(),
                    &knots.get(1)?.numbers(),
                )?,
                None => Basis::even(degree, points.len())?,
            };
            let weights = r
                .part("RATIONALBSPLINECURVE")
                .and_then(|w| w.first())
                .map(Val::numbers)
                .unwrap_or_default();
            return Some(Spline {
                basis,
                points,
                weights,
            });
        }
        let points = self.points_of(r.arg(k + 1));
        let degree = r.num(k)? as usize;
        let basis = Basis::new(
            degree,
            points.len(),
            &r.arg(k + 5).numbers(),
            &r.arg(k + 6).numbers(),
        )
        .or_else(|| Basis::even(degree, points.len()))?;
        Some(Spline {
            basis,
            points,
            weights: r.arg(k + 8).numbers(),
        })
    }

    /// The points along a curve. A closed one ends where it began.
    pub(crate) fn curve(&self, id: u32, deep: u8) -> Option<Vec<P3>> {
        if deep > 12 {
            return None;
        }
        let r = self.file.get(id)?;
        let k = self.lead();
        match r.name.as_str() {
            "POLYLINE" => Some(self.points_of(r.arg(k))),
            "CIRCLE" | "ELLIPSE" => {
                let (place, a, b) = self.round(&r)?;
                Some(arc(&place, a, b, 0., TAU))
            }
            "LINE" => {
                let from = self.point(r.id(k)?)?;
                let way = self.file.get(r.id(k + 1)?)?;
                let to = add(from, self.point(way.id(k)?)?, way.num(k + 1)?);
                Some(vec![from, to])
            }
            "TRIMMEDCURVE" => self.trimmed(&r, deep),
            "COMPOSITECURVE" | "2DCOMPOSITECURVE" | "COMPOSITECURVEONSURFACE" => {
                let mut out: Vec<P3> = Vec::new();
                for part in r.arg(k).ids() {
                    let part = self.file.get(part)?;
                    // A segment has no name in STEP either.
                    let mut points = self.curve(part.id(2)?, deep + 1)?;
                    if !part.arg(1).yes() {
                        points.reverse();
                    }
                    let skip = usize::from(
                        out.last()
                            .zip(points.first())
                            .is_some_and(|(a, b)| near(*a, *b) < 1e-9 * (1. + near(*a, [0.; 3]))),
                    );
                    out.extend(points.into_iter().skip(skip));
                }
                Some(out)
            }
            "INDEXEDPOLYCURVE" => self.indexed(&r),
            "SURFACECURVE" | "SEAMCURVE" | "INTERSECTIONCURVE" => self.curve(r.id(k)?, deep + 1),
            "OFFSETCURVE2D" | "OFFSETCURVE3D" => self.curve(r.id(k)?, deep + 1),
            "EDGECURVE" => self.edge(&r, deep),
            _ => self.spline(&r).map(|s| s.points()),
        }
    }

    fn round(&self, r: &Record) -> Option<(Place, f64, f64)> {
        let k = self.lead();
        let a = r.num(k + 1)?;
        let b = if r.name == "ELLIPSE" {
            r.num(k + 2)?
        } else {
            a
        };
        Some((self.place(r.id(k)?)?, a, b))
    }

    fn trimmed(&self, r: &Record, deep: u8) -> Option<Vec<P3>> {
        let k = self.lead();
        let base = self.file.get(r.id(k)?)?;
        let same = r.arg(k + 3).yes();
        let end = |i: usize| {
            let list = r.arg(k + i).list();
            (
                list.iter().find_map(Val::num),
                list.iter().find_map(Val::id).and_then(|id| self.point(id)),
            )
        };
        let ((t0, p0), (t1, p1)) = (end(1), end(2));
        if matches!(base.name.as_str(), "CIRCLE" | "ELLIPSE") {
            let (place, a, b) = self.round(&base)?;
            let angle = |t: Option<f64>, p: Option<P3>| {
                t.map(|t| t * self.angle).or_else(|| {
                    let q = place.back(p?);
                    Some((q[1] / b).atan2(q[0] / a))
                })
            };
            let (from, to) = (angle(t0, p0)?, angle(t1, p1)?);
            let sweep = sweep(from, to, same);
            return Some(arc(&place, a, b, from, sweep));
        }
        if base.name == "LINE" {
            let from = self.point(base.id(k)?)?;
            let way = self.file.get(base.id(k + 1)?)?;
            let (way, length) = (self.point(way.id(k)?)?, way.num(k + 1)?);
            let at = |t: Option<f64>, p: Option<P3>| {
                p.or_else(|| Some(add(from, unit(way)?, t? * length)))
            };
            return Some(vec![at(t0, p0)?, at(t1, p1)?]);
        }
        let mut points = if let Some(spline) = self.spline(&base)
            && let (Some(t0), Some(t1)) = (t0, t1)
        {
            (0..=40)
                .map(|i| spline.at(t0 + (t1 - t0) * f64::from(i) / 40.))
                .collect()
        } else {
            self.curve(r.id(k)?, deep + 1)?
        };
        if let (Some(a), Some(b)) = (p0, p1) {
            points = between(&points, a, b);
        } else if !same {
            points.reverse();
        }
        Some(points)
    }

    fn indexed(&self, r: &Record) -> Option<Vec<P3>> {
        let list = self.file.get(r.id(0)?)?;
        let points: Vec<P3> = list
            .arg(0)
            .list()
            .iter()
            .map(|p| {
                let p = p.numbers();
                std::array::from_fn(|i| p.get(i).copied().unwrap_or(0.))
            })
            .collect();
        if r.arg(1).list().is_empty() {
            return Some(points);
        }
        let mut out: Vec<P3> = Vec::new();
        for part in r.arg(1).list() {
            let Val::Typed(kind, args) = part else {
                continue;
            };
            let corners: Vec<P3> = args
                .first()?
                .numbers()
                .iter()
                .filter_map(|i| points.get((*i as usize).checked_sub(1)?).copied())
                .collect();
            let line = match corners[..] {
                [a, b, c] if kind == "ARCINDEX" => through(a, b, c),
                _ => corners,
            };
            out.extend(line.into_iter().skip(usize::from(!out.is_empty())));
        }
        Some(out)
    }

    /// An edge: its curve from one end to the other.
    fn edge(&self, r: &Record, deep: u8) -> Option<Vec<P3>> {
        let k = self.lead();
        let end = |i: usize| {
            let vertex = self.file.get(r.id(k + i)?)?;
            self.point(vertex.id(k)?)
        };
        let (a, b) = (end(0)?, end(1)?);
        let same = r.arg(k + 3).yes();
        let mut id = r.id(k + 2)?;
        let mut curve = self.file.get(id)?;
        while matches!(
            curve.name.as_str(),
            "SURFACECURVE" | "SEAMCURVE" | "INTERSECTIONCURVE"
        ) {
            id = curve.id(k)?;
            curve = self.file.get(id)?;
        }
        match curve.name.as_str() {
            "LINE" => Some(vec![a, b]),
            "CIRCLE" | "ELLIPSE" => {
                let (place, rx, ry) = self.round(&curve)?;
                let angle = |p: P3| {
                    let q = place.back(p);
                    (q[1] / ry).atan2(q[0] / rx)
                };
                let sweep = if near(a, b) < 1e-7 * rx.max(ry) {
                    if same { TAU } else { -TAU }
                } else {
                    sweep(angle(a), angle(b), same)
                };
                let mut points = arc(&place, rx, ry, angle(a), sweep);
                let last = points.len() - 1;
                (points[0], points[last]) = (a, b);
                Some(points)
            }
            _ => {
                let mut points = self.curve(id, deep + 1)?;
                if !same {
                    points.reverse();
                }
                if points.len() < 2 {
                    return Some(vec![a, b]);
                }
                let mut points = between(&points, a, b);
                let last = points.len() - 1;
                (points[0], points[last]) = (a, b);
                Some(points)
            }
        }
    }

    /// A face's boundary as points, the last one joined to the first.
    fn ring(&self, id: u32) -> Option<Vec<P3>> {
        let r = self.file.get(id)?;
        let k = self.lead();
        let mut out: Vec<P3> = Vec::new();
        match r.name.as_str() {
            "POLYLOOP" => out = self.points_of(r.arg(k)),
            "EDGELOOP" => {
                for edge in r.arg(k).ids() {
                    let oriented = self.file.get(edge)?;
                    let edge = self.file.get(oriented.id(k + 2)?)?;
                    let mut points = self.edge(&edge, 0)?;
                    if !oriented.arg(k + 3).yes() {
                        points.reverse();
                    }
                    points.pop();
                    out.extend(points);
                }
            }
            // A loop that is a single point, on a cone's tip or a whole ball: no boundary.
            _ => {}
        }
        Some(out)
    }

    fn surface(&self, id: u32) -> Option<Option<Surface>> {
        let r = self.file.get(id)?;
        let k = self.lead();
        let place = || self.place(r.id(k)?);
        Some(Some(match r.name.as_str() {
            "PLANE" => return Some(None),
            "CYLINDRICALSURFACE" => Surface::Cylinder(place()?, r.num(k + 1)?),
            "CONICALSURFACE" => {
                Surface::Cone(place()?, r.num(k + 1)?, (r.num(k + 2)? * self.angle).tan())
            }
            "SPHERICALSURFACE" => Surface::Sphere(place()?, r.num(k + 1)?),
            "TOROIDALSURFACE" => Surface::Torus(place()?, r.num(k + 1)?, r.num(k + 2)?),
            "SURFACEOFLINEAREXTRUSION" => {
                let (line, way) = if self.lead() == 1 {
                    // A vector: its direction inside it.
                    let way = self.file.get(r.id(k + 1)?)?;
                    (self.curve(r.id(k)?, 0)?, self.point(way.id(k)?)?)
                } else {
                    let line = self.profile(r.id(0)?)?.into_iter().next()?;
                    let place = r.id(1).and_then(|p| self.place(p)).unwrap_or(Place::HERE);
                    (
                        line.iter().map(|p| place.at([p[0], p[1], 0.])).collect(),
                        place.way(self.point(r.id(2)?)?),
                    )
                };
                Surface::Pushed(line, unit(way)?)
            }
            "SURFACEOFREVOLUTION" => {
                let (line, axis) = if self.lead() == 1 {
                    (self.curve(r.id(k)?, 0)?, r.id(k + 1)?)
                } else {
                    let line = self.profile(r.id(0)?)?.into_iter().next()?;
                    let place = r.id(1).and_then(|p| self.place(p)).unwrap_or(Place::HERE);
                    (
                        line.iter().map(|p| place.at([p[0], p[1], 0.])).collect(),
                        r.id(2)?,
                    )
                };
                Surface::Turned(self.place(axis)?, line)
            }
            "RECTANGULARTRIMMEDSURFACE" | "OFFSETSURFACE" => return self.surface(r.id(k)?),
            _ => Surface::Spline(Box::new(self.patch(&r)?)),
        }))
    }

    fn patch(&self, r: &Record) -> Option<Patch> {
        let k = self.lead();
        let empty = Vec::new();
        let (base, knots, weights) = if r.parts.is_empty() {
            if !r.name.starts_with("BSPLINESURFACE") && !r.name.starts_with("RATIONALBSPLINESURF") {
                return None;
            }
            (
                r.args.get(k..)?,
                r.args.get(k + 7..)?,
                r.arg(k + 12).list().to_vec(),
            )
        } else {
            (
                r.part("BSPLINESURFACE")?,
                r.part("BSPLINESURFACEWITHKNOTS").unwrap_or(&empty),
                r.part("RATIONALBSPLINESURFACE")
                    .and_then(|w| w.first())
                    .map(|w| w.list().to_vec())
                    .unwrap_or_default(),
            )
        };
        let rows: Vec<Vec<P3>> = base
            .get(2)?
            .list()
            .iter()
            .map(|row| self.points_of(row))
            .collect();
        let (nu, nv) = (rows.len(), rows.first()?.len());
        if rows.iter().any(|r| r.len() != nv) {
            return None;
        }
        let degree = |i: usize| base.get(i)?.num().map(|d| d as usize);
        let basis = |i: usize, degree: usize, count: usize| match (knots.get(i), knots.get(i + 2)) {
            (Some(times), Some(values)) => {
                Basis::new(degree, count, &times.numbers(), &values.numbers())
            }
            _ => Basis::even(degree, count),
        };
        let (u, v) = (basis(0, degree(0)?, nu)?, basis(1, degree(1)?, nv)?);
        let mut patch = Patch {
            u,
            v,
            points: rows.into_iter().flatten().collect(),
            weights: weights.iter().flat_map(Val::numbers).collect(),
            grid: Vec::new(),
        };
        let (us, vs) = (patch.u.samples(3), patch.v.samples(3));
        patch.grid = us
            .iter()
            .flat_map(|u| vs.iter().map(|v| [*u, *v]))
            .map(|p| (p, patch.at(p)))
            .collect();
        Some(patch)
    }

    /// Adds a face to `body`.
    pub(crate) fn face(&self, id: u32, body: &mut Body) -> Option<()> {
        let r = self.file.get(id)?;
        let k = self.lead();
        let mut rings: Vec<(bool, Vec<P3>)> = Vec::new();
        for bound in r.arg(k).ids() {
            let bound = self.file.get(bound)?;
            let mut ring = self.ring(bound.id(k)?)?;
            if !bound.arg(k + 1).yes() {
                ring.reverse();
            }
            rings.push((bound.name == "FACEOUTERBOUND", ring));
        }
        let surface = match r.id(k + 1).map(|s| self.surface(s)) {
            None => None,
            // A kind of surface unknown here: as flat as its boundary is.
            Some(s) => s.flatten(),
        };
        let Some(surface) = surface else {
            let mut rings: Vec<(bool, Vec<P3>)> =
                rings.into_iter().filter(|r| r.1.len() >= 3).collect();
            rings.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| reach(&b.1).total_cmp(&reach(&a.1)))
            });
            if !rings.iter().any(|r| r.0) || rings.iter().filter(|r| r.0).count() > 1 {
                rings.sort_by(|a, b| reach(&b.1).total_cmp(&reach(&a.1)));
            }
            let rings: Vec<Vec<P3>> = rings.into_iter().map(|r| r.1).collect();
            body.face(&rings);
            return Some(());
        };
        curved(
            &surface,
            rings
                .into_iter()
                .map(|r| r.1)
                .filter(|r| r.len() >= 2)
                .collect(),
            body,
        );
        Some(())
    }
}

/// How far a ring reaches across.
fn reach(ring: &[P3]) -> f64 {
    crate::scene::bounds_of(ring.iter().copied()).map_or(0., |(a, b)| near(a, b))
}

/// The part of `line` from the point nearest `a` to the one nearest `b`. Round a closed one when
/// it has to.
fn between(line: &[P3], a: P3, b: P3) -> Vec<P3> {
    let closed = near(line[0], line[line.len() - 1]) < 1e-9 + reach(line) * 1e-6;
    let (ta, tb) = (along(line, a), along(line, b));
    let same = near(a, b) < 1e-9 + reach(line) * 1e-6;
    let whole = (line.len() - 1) as f64;
    let mut out = vec![a];
    let mut take = |from: f64, to: f64| {
        let first = (from + 1e-6).floor() as usize + 1;
        out.extend(
            (first..line.len())
                .filter(|i| (*i as f64) < to - 1e-6)
                .map(|i| line[i]),
        );
    };
    if same && closed {
        take(ta, whole);
        take(-1e-6, ta);
    } else if ta <= tb {
        take(ta, tb);
    } else if closed {
        take(ta, whole);
        take(-1e-6 - 1., tb);
    } else {
        // It runs the other way.
        take(tb, ta);
        out[1..].reverse();
    }
    out.push(b);
    out
}

/// From one angle to another, the way round that is asked for.
fn sweep(from: f64, to: f64, forward: bool) -> f64 {
    let d = (to - from).rem_euclid(TAU);
    if forward {
        if d < 1e-9 { TAU } else { d }
    } else if d < 1e-9 {
        -TAU
    } else {
        d - TAU
    }
}

fn arc(place: &Place, a: f64, b: f64, from: f64, sweep: f64) -> Vec<P3> {
    let n = steps(sweep);
    (0..=n)
        .map(|i| {
            let (sin, cos) = (from + sweep * i as f64 / n as f64).sin_cos();
            place.at([a * cos, b * sin, 0.])
        })
        .collect()
}

/// The arc from `a` through `b` to `c`.
fn through(a: P3, b: P3, c: P3) -> Vec<P3> {
    let (ab, ac) = (sub(b, a), sub(c, a));
    let n = cross(ab, ac);
    let nn = dot(n, n);
    if nn < 1e-18 * dot(ac, ac) * dot(ac, ac) {
        return vec![a, b, c];
    }
    let part = add(
        cross(cross(ab, ac), ab).map(|v| v * dot(ac, ac)),
        cross(ac, cross(ab, ac)),
        dot(ab, ab),
    );
    let middle = add(a, part, 1. / (2. * nn));
    let place = Place::along(middle, Some(n), Some(sub(a, middle)));
    let end = place.back(c);
    let r = near(a, middle);
    let mut out = arc(&place, r, r, 0., sweep(0., end[1].atan2(end[0]), true));
    let last = out.len() - 1;
    (out[0], out[last]) = (a, c);
    out
}

/// Triangles over a curved face: its boundary laid out on the surface's own two directions, cut
/// into triangles there, and those cut smaller until they follow the surface.
fn curved(surface: &Surface, rings: Vec<Vec<P3>>, body: &mut Body) {
    let periods = surface.periods();
    let mut points: Vec<P3> = Vec::new();
    let mut flat: Vec<Vec<P2>> = Vec::new();
    // Rings that go round the surface rather than around a part of it.
    let mut round: Vec<(Vec<P2>, Vec<P3>, f64)> = Vec::new();
    for ring in rings {
        let mut out: Vec<P2> = Vec::with_capacity(ring.len() + 1);
        for p in &ring {
            let mut q = surface.find(*p, out.last().copied());
            if let Some(last) = out.last() {
                for i in 0..2 {
                    if periods[i] > 0. {
                        q[i] -= ((q[i] - last[i]) / periods[i]).round() * periods[i];
                    }
                }
            }
            out.push(q);
        }
        pole_fixed(surface, &ring, &mut out);
        let first = out[0];
        let last = out[out.len() - 1];
        // Once around: the step back to the start is a whole turn off.
        let gap = if periods[0] > 0. {
            ((last[0] - first[0]) / periods[0]).round() * periods[0]
        } else {
            0.
        };
        if gap.abs() > 1e-6 {
            let mut ring = ring;
            out.push([first[0] + gap, first[1]]);
            ring.push(ring[0]);
            round.push((out, ring, gap));
        } else {
            points.extend(ring);
            flat.push(out);
        }
    }
    round.sort_by(|a, b| a.0[0][1].total_cmp(&b.0[0][1]));
    let mut pairs = round.into_iter();
    while let Some((mut a, mut pa, gap)) = pairs.next() {
        let other = pairs.next();
        let (mut b, mut pb) = match other {
            Some((b, pb, gap)) => {
                let (mut b, mut pb) = (b, pb);
                if gap < 0. {
                    b.reverse();
                    pb.reverse();
                }
                (b, pb)
            }
            None => {
                // One ring around a tip: of the ball or the cone.
                let v = match surface {
                    Surface::Sphere(..) => {
                        if gap > 0. {
                            PI / 2.
                        } else {
                            -PI / 2.
                        }
                    }
                    Surface::Cone(_, r, tan) if tan.abs() > 1e-9 => -r / tan,
                    _ => continue,
                };
                let b: Vec<P2> = a.iter().map(|p| [p[0], v]).collect();
                let mut b = b;
                if gap < 0. {
                    b.reverse();
                }
                let pb = b.iter().map(|p| surface.at(*p)).collect();
                (b, pb)
            }
        };
        if gap < 0. {
            a.reverse();
            pa.reverse();
        }
        // Side by side, then one against the other: a band.
        let off = ((b[0][0] - a[0][0]) / periods[0]).round() * periods[0];
        for p in &mut b {
            p[0] -= off;
        }
        b.reverse();
        pb.reverse();
        a.extend(b);
        pa.extend(pb);
        points.extend(pa);
        flat.push(a);
    }
    if flat.is_empty() {
        // No boundary at all: the whole ball, or the whole ring.
        let (v0, v1) = match surface {
            Surface::Sphere(..) => (-PI / 2., PI / 2.),
            Surface::Torus(..) => (0., TAU),
            _ => return,
        };
        let ring = vec![[0., v0], [TAU, v0], [TAU, v1], [0., v1]];
        points.extend(ring.iter().map(|p| surface.at(*p)));
        flat.push(ring);
    }
    // The outline first, and the holes moved a turn to where they lie in it.
    let biggest = (0..flat.len())
        .max_by(|a, b| area(&flat[*a]).abs().total_cmp(&area(&flat[*b]).abs()))
        .unwrap_or(0);
    let counts: Vec<usize> = flat.iter().map(Vec::len).collect();
    let starts: Vec<usize> = counts
        .iter()
        .scan(0, |at, n| {
            let from = *at;
            *at += n;
            Some(from)
        })
        .collect();
    let mut order: Vec<usize> = (0..flat.len()).collect();
    order.swap(0, biggest);
    let middle = |r: &[P2], i: usize| {
        let (low, high) = r
            .iter()
            .fold((f64::MAX, f64::MIN), |(l, h), p| (l.min(p[i]), h.max(p[i])));
        f64::midpoint(low, high)
    };
    let home = [middle(&flat[biggest], 0), middle(&flat[biggest], 1)];
    let mut uv: Vec<P2> = Vec::new();
    let mut xyz: Vec<P3> = Vec::new();
    let mut laid: Vec<Vec<P2>> = Vec::new();
    for &i in &order {
        let mut ring = flat[i].clone();
        for k in 0..2 {
            if periods[k] > 0. {
                let off = ((middle(&ring, k) - home[k]) / periods[k]).round() * periods[k];
                for p in &mut ring {
                    p[k] -= off;
                }
            }
        }
        uv.extend(&ring);
        xyz.extend(&points[starts[i]..starts[i] + counts[i]]);
        laid.push(ring);
    }
    let mut tris = cut(&laid);
    for (axis, step) in surface.steps().into_iter().enumerate() {
        tris = sliced(surface, &mut uv, &mut xyz, &tris, axis, step);
    }
    let base = body.points.len() as u32;
    body.points.extend(xyz);
    body.tris
        .extend(tris.into_iter().map(|t| t.map(|i| i + base)));
}

/// Triangles cut along lines `step` apart one way over the surface. Neighbors are cut at the same
/// places, so they stay joined.
fn sliced(
    surface: &Surface,
    uv: &mut Vec<P2>,
    xyz: &mut Vec<P3>,
    tris: &[[u32; 3]],
    axis: usize,
    step: f64,
) -> Vec<[u32; 3]> {
    let (low, high) = uv.iter().fold((f64::MAX, f64::MIN), |(l, h), p| {
        (l.min(p[axis]), h.max(p[axis]))
    });
    if !step.is_finite() || high - low <= step || !(high - low).is_finite() {
        return tris.to_vec();
    }
    let n = ((high - low) / step).ceil().min(2000.);
    let wide = (high - low) / n;
    let strip = |v: f64| (v - low) / wide;
    let mut cuts: HashMap<(u32, u32, u32), u32> = HashMap::new();
    let mut out = Vec::with_capacity(tris.len() * 2);
    for t in tris {
        let at = t.map(|i| strip(uv[i as usize][axis]));
        let from = at[0].min(at[1]).min(at[2]);
        let to = at[0].max(at[1]).max(at[2]);
        let mut rest = t.to_vec();
        let (first, last) = ((from + 1e-4).floor() as u32 + 1, (to - 1e-4).ceil() as u32);
        for line in first..last {
            if out.len() > 2_000_000 {
                break;
            }
            let side = |i: u32, uv: &[P2]| strip(uv[i as usize][axis]) - f64::from(line);
            let (mut before, mut after) = (Vec::new(), Vec::new());
            for k in 0..rest.len() {
                let (a, b) = (rest[k], rest[(k + 1) % rest.len()]);
                let (da, db) = (side(a, uv), side(b, uv));
                if da <= 1e-4 {
                    before.push(a);
                }
                if da >= -1e-4 {
                    after.push(a);
                }
                if (da > 1e-4 && db < -1e-4) || (da < -1e-4 && db > 1e-4) {
                    let m = *cuts.entry((a.min(b), a.max(b), line)).or_insert_with(|| {
                        let t = da / (da - db);
                        let (p, q) = (uv[a as usize], uv[b as usize]);
                        let m: P2 = std::array::from_fn(|i| p[i] + (q[i] - p[i]) * t);
                        uv.push(m);
                        xyz.push(surface.at(m));
                        (uv.len() - 1) as u32
                    });
                    before.push(m);
                    after.push(m);
                }
            }
            out.extend(
                (1..before.len().saturating_sub(1)).map(|i| [before[0], before[i], before[i + 1]]),
            );
            rest = after;
        }
        out.extend((1..rest.len().saturating_sub(1)).map(|i| [rest[0], rest[i], rest[i + 1]]));
    }
    out
}

/// At a ball's pole or a cone's tip every direction is the same one: take the neighbor's.
fn pole_fixed(surface: &Surface, ring: &[P3], flat: &mut [P2]) {
    let (Surface::Sphere(place, r) | Surface::Cone(place, r, _)) = surface else {
        return;
    };
    for i in 0..flat.len() {
        let q = place.back(ring[i]);
        if q[0].hypot(q[1]) < r.abs().max(1e-12) * 1e-6 && flat.len() > 1 {
            let k = if i == 0 { 1 } else { i - 1 };
            flat[i][0] = flat[k][0];
        }
    }
}
