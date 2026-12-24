//! AutoCAD DXF drawings (ASCII): the geometry read and drawn here, as lines on paper, in the
//! entities' colors. Read: LINE, LWPOLYLINE, POLYLINE/VERTEX (with bulges), CIRCLE, ARC, ELLIPSE,
//! SPLINE (through its fit or control points), POINT, SOLID/TRACE/3DFACE outlines, and INSERT and
//! DIMENSION (their blocks drawn in place, nested to a few levels). Text and hatches are not
//! drawn. Facts: the version, the units, the drawing's size, and how many entities, layers and
//! blocks it has.
//!
//! Binary DXF (rare) is not read.

use std::collections::HashMap;
use std::rc::Rc;

use super::{Fact, ModelInfo, Picture, group};

/// Files are read up to this size.
pub const MAX_BYTES: u64 = 256 << 20;
/// Blocks inside blocks are drawn to this depth.
const MAX_DEPTH: u32 = 8;
/// Segments drawn at most; past it the rest of the drawing is left out.
const MAX_SEGMENTS: usize = 4_000_000;
/// Entities looked at while drawing, those of blocks counted each time they are placed: blocks full
/// of blocks full of blocks would otherwise keep a processor busy for hours.
const MAX_VISITS: u32 = 20_000_000;
/// Segments per full circle.
const CIRCLE_STEPS: f64 = 96.0;

type P = [f64; 2];

/// One group code and its value.
struct Pair<'a> {
    code: i32,
    value: &'a str,
}

/// Whether anything here reads `code`. The rest (handles, owners, Z coordinates, text, styles) is
/// more than half of a drawing and isn't kept in memory.
const fn is_read(code: i32) -> bool {
    matches!(
        code,
        0 | 2 | 8 | 9 | 10..=13 | 20..=23 | 40..=42 | 50 | 51 | 62 | 67 | 70 | 999
    )
}

fn pairs(text: &str) -> Vec<Pair<'_>> {
    let mut out: Vec<Pair<'_>> = Vec::new();
    let mut lines = text.lines();
    while let (Some(code), Some(value)) = (lines.next(), lines.next()) {
        let Ok(code) = code.trim().parse::<i32>() else {
            break;
        };
        // A header variable's value has the code of its kind (1 for the version's text).
        let of_variable = || out.last().is_some_and(|p| p.code == 9);
        if !is_read(code) && !of_variable() {
            continue;
        }
        out.push(Pair {
            code,
            value: value.trim_end_matches('\r'),
        });
    }
    out
}

/// One entity: its type and its pairs (up to the next entity).
struct Entity<'a> {
    kind: &'a str,
    pairs: &'a [Pair<'a>],
}

impl Entity<'_> {
    fn f(&self, code: i32) -> Option<f64> {
        self.pairs
            .iter()
            .find(|p| p.code == code)
            .and_then(|p| p.value.trim().parse().ok())
    }

    fn fs(&self, code: i32, default: f64) -> f64 {
        self.f(code).unwrap_or(default)
    }

    fn s(&self, code: i32) -> Option<&str> {
        self.pairs
            .iter()
            .find(|p| p.code == code)
            .map(|p| p.value.trim())
    }

    fn i(&self, code: i32) -> Option<i64> {
        self.pairs
            .iter()
            .find(|p| p.code == code)
            .and_then(|p| p.value.trim().parse().ok())
    }

    /// Every value of `code`, in order.
    fn all(&self, code: i32) -> impl Iterator<Item = f64> + '_ {
        self.pairs
            .iter()
            .filter(move |p| p.code == code)
            .filter_map(|p| p.value.trim().parse().ok())
    }
}

/// Splits a section's pairs into entities (each starts at a code 0).
fn entities<'a>(pairs: &'a [Pair<'a>]) -> Vec<Entity<'a>> {
    let mut out = Vec::new();
    let mut start = None;
    for (ix, p) in pairs.iter().enumerate() {
        if p.code == 0 {
            if let Some(s) = start {
                let pair: &Pair<'_> = &pairs[s];
                out.push(Entity {
                    kind: pair.value.trim(),
                    pairs: &pairs[s + 1..ix],
                });
            }
            start = Some(ix);
        }
    }
    if let Some(s) = start {
        out.push(Entity {
            kind: pairs[s].value.trim(),
            pairs: &pairs[s + 1..],
        });
    }
    out
}

/// The sections by name (`HEADER`, `TABLES`, `BLOCKS`, `ENTITIES`): the pairs between
/// `0 SECTION / 2 name` and `0 ENDSEC`.
fn sections<'a>(pairs: &'a [Pair<'a>]) -> HashMap<String, &'a [Pair<'a>]> {
    let mut out = HashMap::new();
    let mut ix = 0;
    while ix + 1 < pairs.len() {
        if pairs[ix].code == 0 && pairs[ix].value.trim() == "SECTION" && pairs[ix + 1].code == 2 {
            let name = pairs[ix + 1].value.trim().to_string();
            let start = ix + 2;
            let mut end = start;
            while end < pairs.len()
                && !(pairs[end].code == 0 && pairs[end].value.trim() == "ENDSEC")
            {
                end += 1;
            }
            out.insert(name, &pairs[start..end]);
            ix = end;
        }
        ix += 1;
    }
    out
}

/// A block: its base point and entities.
struct Block<'a> {
    base: P,
    items: Vec<Entity<'a>>,
}

/// A 2D affine transform: (a, b, c, d, e, f) maps (x, y) to (a x + b y + e, c x + d y + f).
#[derive(Clone, Copy)]
struct Xf([f64; 6]);

impl Xf {
    const ID: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    fn apply(&self, p: P) -> P {
        let m = &self.0;
        [
            m[0] * p[0] + m[1] * p[1] + m[4],
            m[2] * p[0] + m[3] * p[1] + m[5],
        ]
    }

    /// `self` after `inner` (inner applied first).
    fn then(&self, inner: &Self) -> Self {
        let (a, b) = (&self.0, &inner.0);
        Self([
            a[0] * b[0] + a[1] * b[2],
            a[0] * b[1] + a[1] * b[3],
            a[2] * b[0] + a[3] * b[2],
            a[2] * b[1] + a[3] * b[3],
            a[0] * b[4] + a[1] * b[5] + a[4],
            a[2] * b[4] + a[3] * b[5] + a[5],
        ])
    }

    /// An INSERT's placement: to `at`, rotated `deg`, scaled `sx, sy`, around the block's `base`.
    fn insert(at: P, sx: f64, sy: f64, deg: f64, base: P) -> Self {
        let (s, c) = deg.to_radians().sin_cos();
        let (a, b, cc, d) = (c * sx, -s * sy, s * sx, c * sy);
        let e = at[0] - (a * base[0] + b * base[1]);
        let f = at[1] - (cc * base[0] + d * base[1]);
        Self([a, b, cc, d, e, f])
    }
}

/// A drawn segment: its ends and its color (RGB).
type Seg = (P, P, [u8; 3]);

/// AutoCAD's color index: the first ones by name, the rest as a hue wheel; 7 (white/black) draws
/// dark on the paper.
fn aci(index: i64) -> [u8; 3] {
    match index.unsigned_abs() {
        1 => [220, 40, 40],
        2 => [200, 170, 0],
        3 => [30, 160, 50],
        4 => [0, 160, 180],
        5 => [40, 70, 210],
        6 => [190, 40, 180],
        8 => [128, 128, 128],
        9 => [170, 170, 170],
        n @ 10..=249 => {
            // Hue in steps of 10 indices, lighter for odd ones: close enough for a preview.
            let hue = ((n - 10) / 10) as f64 * 15.0;
            let light = if n % 2 == 0 { 0.45 } else { 0.6 };
            hsl(hue, 0.7, light)
        }
        250..=255 => [100, 100, 100],
        _ => [30, 30, 30],
    }
}

fn hsl(h: f64, s: f64, l: f64) -> [u8; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = (h % 360.0) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let to = |v: f64| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    [to(r), to(g), to(b)]
}

struct Drawing<'a> {
    blocks: HashMap<String, Rc<Block<'a>>>,
    layers: HashMap<String, i64>,
    segs: Vec<Seg>,
    /// Entities that may still be looked at ([`MAX_VISITS`]).
    visits: u32,
}

impl<'a> Drawing<'a> {
    /// The entity's layer: inside a block, layer 0 stands for the INSERT's layer, as in AutoCAD.
    fn layer<'e>(e: &'e Entity<'_>, outer: &'e str) -> &'e str {
        match e.s(8).unwrap_or("0") {
            "0" => outer,
            layer => layer,
        }
    }

    fn color(&self, e: &Entity<'_>, inherited: [u8; 3], outer: &str) -> [u8; 3] {
        match e.i(62) {
            // BYBLOCK
            Some(0) => inherited,
            Some(n) if n != 256 => aci(n),
            _ => match self.layers.get(Self::layer(e, outer)) {
                Some(&n) => aci(n),
                None => aci(7),
            },
        }
    }

    fn push(&mut self, xf: &Xf, a: P, b: P, color: [u8; 3]) {
        if self.segs.len() < MAX_SEGMENTS && a.iter().chain(&b).all(|v| v.is_finite()) {
            self.segs.push((xf.apply(a), xf.apply(b), color));
        }
    }

    fn polyline(&mut self, xf: &Xf, pts: &[(P, f64)], closed: bool, color: [u8; 3]) {
        let n = pts.len();
        if n < 2 {
            return;
        }
        let count = if closed { n } else { n - 1 };
        for i in 0..count {
            let (a, bulge) = pts[i];
            let (b, _) = pts[(i + 1) % n];
            if bulge.abs() < 1e-9 {
                self.push(xf, a, b, color);
            } else {
                self.bulge_arc(xf, a, b, bulge, color);
            }
        }
    }

    /// The arc between `a` and `b` whose bulge is the tangent of a quarter of its angle.
    fn bulge_arc(&mut self, xf: &Xf, a: P, b: P, bulge: f64, color: [u8; 3]) {
        let theta = 4.0 * bulge.atan();
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let chord = (dx * dx + dy * dy).sqrt();
        if chord < 1e-12 {
            return;
        }
        let r = chord / (2.0 * (theta / 2.0).sin());
        let mid = [f64::midpoint(a[0], b[0]), f64::midpoint(a[1], b[1])];
        let h = r * (theta / 2.0).cos();
        let center = [mid[0] - dy / chord * h, mid[1] + dx / chord * h];
        let start = (a[1] - center[1]).atan2(a[0] - center[0]);
        let steps = ((theta.abs() / std::f64::consts::TAU) * CIRCLE_STEPS)
            .ceil()
            .max(2.0) as usize;
        let r = r.abs();
        let mut prev = a;
        for k in 1..=steps {
            let t = start + theta * k as f64 / steps as f64;
            let p = if k == steps {
                b
            } else {
                [center[0] + r * t.cos(), center[1] + r * t.sin()]
            };
            self.push(xf, prev, p, color);
            prev = p;
        }
    }

    /// An arc from `a0` to `a1` (radians, counterclockwise) on an ellipse with axes `major` (a
    /// vector) and `ratio` times as long minor.
    fn arc(&mut self, xf: &Xf, c: P, major: P, ratio: f64, a0: f64, a1: f64, color: [u8; 3]) {
        // At most a full turn, whatever a broken file says; adding turns to a huge angle never
        // brought it above zero.
        let mut sweep = (a1 - a0).rem_euclid(std::f64::consts::TAU);
        if !sweep.is_finite() {
            return;
        }
        if sweep < 1e-9 {
            sweep = std::f64::consts::TAU;
        }
        let minor = [-major[1] * ratio, major[0] * ratio];
        let steps = ((sweep / std::f64::consts::TAU) * CIRCLE_STEPS)
            .ceil()
            .max(2.0) as usize;
        let at = |t: f64| {
            let (s, co) = t.sin_cos();
            [
                c[0] + major[0] * co + minor[0] * s,
                c[1] + major[1] * co + minor[1] * s,
            ]
        };
        let mut prev = at(a0);
        for k in 1..=steps {
            let p = at(a0 + sweep * k as f64 / steps as f64);
            self.push(xf, prev, p, color);
            prev = p;
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one arm per entity type, read in order"
    )]
    fn draw(&mut self, items: &[Entity<'a>], xf: &Xf, inherited: [u8; 3], outer: &str, depth: u32) {
        let mut ix = 0;
        while ix < items.len() {
            if self.visits == 0 || self.segs.len() >= MAX_SEGMENTS {
                return;
            }
            self.visits -= 1;
            let e = &items[ix];
            ix += 1;
            // Paper space (layouts) is not the drawing: model space is drawn, as AutoCAD opens it.
            if depth == 0 && e.i(67) == Some(1) {
                continue;
            }
            let color = self.color(e, inherited, outer);
            let p = |cx: i32, cy: i32| [e.fs(cx, 0.0), e.fs(cy, 0.0)];
            match e.kind {
                "LINE" => self.push(xf, p(10, 20), p(11, 21), color),
                "LWPOLYLINE" => {
                    let mut pts: Vec<(P, f64)> = Vec::new();
                    for pair in e.pairs {
                        match pair.code {
                            10 => pts.push(([pair.value.trim().parse().unwrap_or(0.0), 0.0], 0.0)),
                            20 => {
                                if let Some(last) = pts.last_mut() {
                                    last.0[1] = pair.value.trim().parse().unwrap_or(0.0);
                                }
                            }
                            42 => {
                                if let Some(last) = pts.last_mut() {
                                    last.1 = pair.value.trim().parse().unwrap_or(0.0);
                                }
                            }
                            _ => {}
                        }
                    }
                    let closed = e.i(70).unwrap_or(0) & 1 == 1;
                    self.polyline(xf, &pts, closed, color);
                }
                "POLYLINE" => {
                    let closed = e.i(70).unwrap_or(0) & 1 == 1;
                    let mut pts = Vec::new();
                    while ix < items.len() && items[ix].kind == "VERTEX" {
                        let v = &items[ix];
                        // Skip spline frame control points (flag 16).
                        if v.i(70).unwrap_or(0) & 16 == 0 {
                            pts.push(([v.fs(10, 0.0), v.fs(20, 0.0)], v.fs(42, 0.0)));
                        }
                        ix += 1;
                    }
                    if ix < items.len() && items[ix].kind == "SEQEND" {
                        ix += 1;
                    }
                    self.polyline(xf, &pts, closed, color);
                }
                "CIRCLE" => {
                    let r = e.fs(40, 0.0);
                    self.arc(
                        xf,
                        p(10, 20),
                        [r, 0.0],
                        1.0,
                        0.0,
                        std::f64::consts::TAU,
                        color,
                    );
                }
                "ARC" => {
                    let r = e.fs(40, 0.0);
                    let (a0, a1) = (e.fs(50, 0.0).to_radians(), e.fs(51, 360.0).to_radians());
                    self.arc(xf, p(10, 20), [r, 0.0], 1.0, a0, a1, color);
                }
                "ELLIPSE" => {
                    let (a0, a1) = (e.fs(41, 0.0), e.fs(42, std::f64::consts::TAU));
                    self.arc(xf, p(10, 20), p(11, 21), e.fs(40, 1.0), a0, a1, color);
                }
                "SPLINE" => {
                    // Fit points when it has them (the curve passes through), else the control
                    // polygon, which a preview's scale hides the difference of.
                    let (xs, ys) = if e.f(11).is_some() {
                        (11, 21)
                    } else {
                        (10, 20)
                    };
                    let pts: Vec<(P, f64)> = e
                        .all(xs)
                        .zip(e.all(ys))
                        .map(|(x, y)| ([x, y], 0.0))
                        .collect();
                    let closed = e.i(70).unwrap_or(0) & 1 == 1;
                    self.polyline(xf, &pts, closed, color);
                }
                "POINT" => {
                    let c = p(10, 20);
                    self.push(xf, c, c, color);
                }
                "SOLID" | "TRACE" | "3DFACE" => {
                    // SOLID's third and fourth corners are swapped against a polygon's order.
                    let mut pts = vec![p(10, 20), p(11, 21)];
                    if e.kind == "3DFACE" {
                        pts.extend([p(12, 22), p(13, 23)]);
                    } else {
                        pts.extend([p(13, 23), p(12, 22)]);
                    }
                    let pts: Vec<(P, f64)> = pts.into_iter().map(|q| (q, 0.0)).collect();
                    self.polyline(xf, &pts, true, color);
                }
                "INSERT" | "DIMENSION" if depth < MAX_DEPTH => {
                    let Some(name) = e.s(2) else {
                        continue;
                    };
                    let Some(block) = self.blocks.get(name).map(Rc::clone) else {
                        continue;
                    };
                    let inner = if e.kind == "DIMENSION" {
                        // A dimension's block is already in place.
                        Xf::ID
                    } else {
                        Xf::insert(
                            p(10, 20),
                            e.fs(41, 1.0),
                            e.fs(42, 1.0),
                            e.fs(50, 0.0),
                            block.base,
                        )
                    };
                    let xf = xf.then(&inner);
                    let layer = Self::layer(e, outer).to_string();
                    self.draw(&block.items, &xf, color, &layer, depth + 1);
                }
                _ => {}
            }
        }
    }
}

/// Facts and a drawing of a DXF file.
#[expect(
    clippy::too_many_lines,
    reason = "the sections read in order, then the facts"
)]
pub fn info(bytes: &[u8], max_side: u32) -> Option<ModelInfo> {
    let text = String::from_utf8_lossy(bytes);
    let all = pairs(&text);
    // A DXF starts with a section, after optional comments (999).
    let first = all.iter().find(|p| p.code != 999)?;
    if !(first.code == 0 && first.value.trim() == "SECTION") {
        return None;
    }
    let secs = sections(&all);
    let header = secs.get("HEADER").copied().unwrap_or(&[]);
    let var = |name: &str| -> Option<&str> {
        let ix = header
            .iter()
            .position(|p| p.code == 9 && p.value.trim() == name)?;
        header.get(ix + 1).map(|p| p.value.trim())
    };
    let mut layers = HashMap::new();
    if let Some(tables) = secs.get("TABLES") {
        for e in entities(tables) {
            if e.kind == "LAYER"
                && let (Some(name), Some(color)) = (e.s(2), e.i(62))
            {
                layers.insert(name.to_string(), color);
            }
        }
    }
    let mut blocks = HashMap::new();
    if let Some(section) = secs.get("BLOCKS") {
        let list = entities(section);
        let mut ix = 0;
        while ix < list.len() {
            if list[ix].kind == "BLOCK" {
                let name = list[ix].s(2).unwrap_or_default().to_string();
                let base = [list[ix].fs(10, 0.0), list[ix].fs(20, 0.0)];
                let start = ix + 1;
                let mut end = start;
                while end < list.len() && list[end].kind != "ENDBLK" {
                    end += 1;
                }
                let items: Vec<Entity<'_>> = list[start..end]
                    .iter()
                    .map(|e| Entity {
                        kind: e.kind,
                        pairs: e.pairs,
                    })
                    .collect();
                blocks.insert(name, Rc::new(Block { base, items }));
                ix = end;
            }
            ix += 1;
        }
    }
    let items = secs
        .get("ENTITIES")
        .map(|s| entities(s))
        .unwrap_or_default();
    let count = items
        .iter()
        .filter(|e| !matches!(e.kind, "VERTEX" | "SEQEND") && e.i(67) != Some(1))
        .count();
    let block_count = blocks.keys().filter(|n| !n.starts_with('*')).count();
    let mut drawing = Drawing {
        blocks,
        layers,
        segs: Vec::new(),
        visits: MAX_VISITS,
    };
    drawing.draw(&items, &Xf::ID, aci(7), "0", 0);

    let mut facts = Vec::new();
    let version = var("$ACADVER").unwrap_or("");
    facts.push(Fact::key(
        "dwg_version",
        match super::dwg::release(version) {
            Some(r) => format!("DXF · {r} ({version})"),
            None if version.is_empty() => "DXF".to_string(),
            None => format!("DXF ({version})"),
        },
    ));
    let units = var("$INSUNITS")
        .and_then(|u| u.parse::<i64>().ok())
        .and_then(|u| {
            Some(match u {
                1 => "in",
                2 => "ft",
                4 => "mm",
                5 => "cm",
                6 => "m",
                _ => return None,
            })
        });
    if let Some(u) = units {
        facts.push(Fact::key("units", u));
    }
    let picture = bounds(&drawing.segs).map(|(lo, hi)| {
        let size = [hi[0] - lo[0], hi[1] - lo[1]];
        let unit = units.map(|u| format!(" {u}")).unwrap_or_default();
        facts.push(Fact::key(
            "bounds",
            format!("{} × {}{unit}", num(size[0]), num(size[1])),
        ));
        render(&drawing.segs, lo, hi, max_side.clamp(64, 2048))
    });
    facts.push(Fact::key("entities", group(count as u64)));
    if !drawing.layers.is_empty() {
        facts.push(Fact::key("layers", group(drawing.layers.len() as u64)));
    }
    if block_count > 0 {
        facts.push(Fact::key("blocks", group(block_count as u64)));
    }
    Some(ModelInfo { picture, facts })
}

fn num(x: f64) -> String {
    let digits = if x.abs() >= 100.0 {
        0
    } else if x.abs() >= 1.0 {
        2
    } else {
        3
    };
    let s = format!("{x:.digits$}");
    if digits == 0 {
        return s;
    }
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The box around the segments. Some drawings have strays far out (a block with a wrong scale,
/// a point left at a huge coordinate) that would shrink the rest to a dot. Along each axis the
/// box starts from the middle 98 % of the points and grows outward one point at a time, stopping
/// at a gap wider than what it has grown to: the drawing's own edges are kept, strays aren't.
fn bounds(segs: &[Seg]) -> Option<(P, P)> {
    if segs.is_empty() {
        return None;
    }
    // One axis at a time: a big drawing has millions of ends.
    let along = |axis: usize| {
        let mut ends: Vec<f64> = segs
            .iter()
            .flat_map(|(a, b, _)| [a[axis], b[axis]])
            .collect();
        ends.sort_unstable_by(f64::total_cmp);
        extent(&ends)
    };
    let (x0, x1) = along(0);
    let (y0, y1) = along(1);
    (x1 >= x0 && y1 >= y0).then_some(([x0, y0], [x1, y1]))
}

/// The extent of sorted `v` without strays: see [`bounds`].
fn extent(v: &[f64]) -> (f64, f64) {
    let last = v.len() - 1;
    let cut = v.len() / 100;
    let (mut lo, mut hi) = (cut, last - cut);
    loop {
        let span = (v[hi] - v[lo]).max(1e-9);
        let mut grew = false;
        if hi < last && v[hi + 1] - v[hi] <= span {
            hi += 1;
            grew = true;
        }
        if lo > 0 && v[lo] - v[lo - 1] <= span {
            lo -= 1;
            grew = true;
        }
        if !grew {
            return (v[lo], v[hi]);
        }
    }
}

/// Draws the segments on white paper, 2×2 supersampled.
fn render(segs: &[Seg], lo: P, hi: P, side: u32) -> Picture {
    const SS: u32 = 2;
    let span = [(hi[0] - lo[0]).max(1e-9), (hi[1] - lo[1]).max(1e-9)];
    let aspect = (span[0] / span[1]).clamp(0.25, 4.0);
    let (w, h) = if aspect >= 1.0 {
        (side, ((f64::from(side) / aspect) as u32).max(1))
    } else {
        (((f64::from(side) * aspect) as u32).max(1), side)
    };
    let (bw, bh) = (w * SS, h * SS);
    let margin = 0.04;
    let scale = (f64::from(bw) / span[0]).min(f64::from(bh) / span[1]) * (1.0 - 2.0 * margin);
    let off = [
        (f64::from(bw) - span[0] * scale) / 2.0,
        (f64::from(bh) - span[1] * scale) / 2.0,
    ];
    let to = |p: P| -> (f64, f64) {
        (
            (p[0] - lo[0]) * scale + off[0],
            f64::from(bh) - ((p[1] - lo[1]) * scale + off[1]),
        )
    };
    let mut ink = vec![[255u8; 3]; (bw * bh) as usize];
    let mut plot = |x: i64, y: i64, c: [u8; 3]| {
        if x >= 0 && y >= 0 && (x as u32) < bw && (y as u32) < bh {
            ink[(y as u32 * bw + x as u32) as usize] = c;
        }
    };
    let limit = f64::from(bw.max(bh)) * 4.0;
    for (a, b, c) in segs {
        let (x0, y0) = to(*a);
        let (x1, y1) = to(*b);
        // Far off the paper (clipped stray points): skip rather than walk millions of pixels.
        if [x0, y0, x1, y1].iter().any(|v| v.abs() > limit) {
            continue;
        }
        let steps = (x1 - x0).abs().max((y1 - y0).abs()).ceil().max(1.0) as i64;
        for k in 0..=steps {
            let t = k as f64 / steps as f64;
            let x = (x0 + (x1 - x0) * t).round() as i64;
            let y = (y0 + (y1 - y0) * t).round() as i64;
            // Two supersampled pixels wide: a line about one pixel wide, solid.
            plot(x, y, *c);
            plot(x + 1, y, *c);
            plot(x, y + 1, *c);
            plot(x + 1, y + 1, *c);
        }
    }
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0u32; 3];
            for dy in 0..SS {
                for dx in 0..SS {
                    let c = ink[((y * SS + dy) * bw + x * SS + dx) as usize];
                    for k in 0..3 {
                        sum[k] += u32::from(c[k]);
                    }
                }
            }
            let o = ((y * w + x) * 4) as usize;
            for k in 0..3 {
                rgba[o + k] = (sum[k] / (SS * SS)) as u8;
            }
            rgba[o + 3] = 255;
        }
    }
    Picture::Rgba {
        width: w,
        height: h,
        rgba,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_broken_arc_ends() {
        for angle in ["-1e300", "1e300", "NaN", "inf"] {
            let text = format!(
                "0\nSECTION\n2\nENTITIES\n0\nARC\n10\n0\n20\n0\n40\n5\n50\n0\n51\n{angle}\n0\nLINE\n10\n0\n20\n0\n11\n4\n21\n3\n0\nENDSEC\n0\nEOF\n"
            );
            assert!(info(text.as_bytes(), 64).is_some(), "{angle}");
        }
    }

    #[test]
    fn blocks_within_blocks_end() {
        use std::fmt::Write as _;
        // Seven levels of 30 inserts each: 30^7 placements if nothing stopped it.
        let mut text = String::from("0\nSECTION\n2\nBLOCKS\n");
        for level in 0..7 {
            let _ = write!(text, "0\nBLOCK\n2\nB{level}\n10\n0\n20\n0\n");
            for i in 0..30 {
                if level == 6 {
                    text.push_str("0\nTEXT\n8\n0\n");
                } else {
                    let _ = write!(text, "0\nINSERT\n2\nB{}\n10\n{i}\n20\n0\n", level + 1);
                }
            }
            text.push_str("0\nENDBLK\n");
        }
        text.push_str("0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nLINE\n10\n0\n20\n0\n11\n4\n21\n3\n0\nINSERT\n2\nB0\n10\n0\n20\n0\n0\nENDSEC\n0\nEOF\n");
        let info = info(text.as_bytes(), 64).unwrap();
        assert!(info.picture.is_some());
    }

    const SQUARE: &str = "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n0\nLAYER\n2\nWalls\n62\n1\n0\nENDTAB\n0\nENDSEC\n0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nDOT\n10\n0\n20\n0\n0\nCIRCLE\n8\n0\n10\n0\n20\n0\n40\n1\n0\nENDBLK\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nLWPOLYLINE\n8\nWalls\n90\n4\n70\n1\n10\n0\n20\n0\n10\n100\n20\n0\n10\n100\n20\n50\n10\n0\n20\n50\n0\nINSERT\n8\n0\n2\nDOT\n10\n50\n20\n25\n41\n10\n42\n10\n0\nENDSEC\n0\nEOF\n";

    #[test]
    fn reads_and_draws() {
        let info = info(SQUARE.as_bytes(), 200).unwrap();
        let get = |k: &str| {
            info.facts
                .iter()
                .find(|f| {
                    f.label
                        == super::super::Label::Key(match k {
                            "v" => "dwg_version",
                            "u" => "units",
                            "b" => "bounds",
                            "e" => "entities",
                            "l" => "layers",
                            _ => "blocks",
                        })
                })
                .map(|f| f.value.clone())
        };
        assert_eq!(
            get("v").as_deref(),
            Some("DXF · AutoCAD 2000–2002 (AC1015)")
        );
        assert_eq!(get("u").as_deref(), Some("mm"));
        assert_eq!(get("b").as_deref(), Some("100 × 50 mm"));
        assert_eq!(get("e").as_deref(), Some("2"));
        assert_eq!(get("l").as_deref(), Some("1"));
        assert_eq!(get("k").as_deref(), Some("1"));
        let Some(Picture::Rgba {
            width,
            height,
            rgba,
        }) = info.picture
        else {
            panic!("no picture");
        };
        assert_eq!((width, height), (200, 100));
        // The walls are red (layer color 1); the circle is drawn in the middle.
        let reddish = rgba
            .chunks_exact(4)
            .filter(|p| p[0] > 150 && p[1] < 150 && p[2] < 150)
            .count();
        assert!(reddish > 100, "{reddish}");
        let mid = ((50 * width + 100) * 4) as usize;
        let dark_near_center = (0..30).any(|dx| {
            let o = mid + dx * 4;
            rgba[o] < 200
        });
        assert!(dark_near_center);
    }

    #[test]
    fn bulge_makes_an_arc() {
        let mut d = Drawing {
            blocks: HashMap::new(),
            layers: HashMap::new(),
            segs: Vec::new(),
            visits: MAX_VISITS,
        };
        // A half circle from (0,0) to (2,0): bulge 1.
        d.polyline(
            &Xf::ID,
            &[([0.0, 0.0], 1.0), ([2.0, 0.0], 0.0)],
            false,
            [0; 3],
        );
        let lowest = d
            .segs
            .iter()
            .flat_map(|(a, b, _)| [a[1], b[1]])
            .fold(f64::INFINITY, f64::min);
        // Counterclockwise from (0,0) to (2,0) dips below the chord to y = -1.
        assert!((lowest + 1.0).abs() < 0.01, "{lowest}");
    }

    #[test]
    fn not_dxf() {
        assert!(info(b"hello", 64).is_none());
        assert!(info(b"0\nLINE\n", 64).is_none());
    }
}
