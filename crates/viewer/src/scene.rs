//! What a file is turned into before it is drawn: triangles, lines and flat shapes around a
//! center, with no camera and no pixels. Made in the model host process and sent to SH whole
//! ([`Scene::write`], [`Scene::read`]).

use std::collections::HashMap;
use std::io::{self, Read, Write};

/// A color: red, green, blue, opacity.
pub type Rgba = [u8; 4];

/// The most triangles kept of a model; the rest is left out ([`Scene::cut`]).
pub(crate) const MAX_TRIANGLES: usize = 12_000_000;
/// The most points kept of a drawing's lines and shapes.
pub(crate) const MAX_POINTS: usize = 24_000_000;
/// Triangles up to which a model's sharp edges are worked out.
const EDGE_TRIANGLES: usize = 1_500_000;

/// How a [`Path`] is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathKind {
    /// Its points joined in order, this many tenths of a pixel wide
    Line(u16),
    /// Its points are triangles, three by three
    Fill,
}

/// A line or a filled shape: a run of [`Scene::points`].
#[derive(Clone, Debug, PartialEq)]
pub struct Path {
    /// Line or fill
    pub kind: PathKind,
    /// Its color
    pub color: Rgba,
    /// The drawing's "white or black" color: whichever shows on the ground
    pub contrast: bool,
    /// First of its points
    pub start: u32,
    /// How many points
    pub len: u32,
    /// Its bounds seen from above: least x and y, most x and y
    pub bounds: [f64; 4],
}

/// A file's content, ready to be drawn from any side.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    /// A drawing on a plane: it is panned, not turned
    pub flat: bool,
    /// What all coordinates are relative to (kept small, so they stay exact)
    pub center: [f64; 3],
    /// Corners of the model's triangles
    pub verts: Vec<[f32; 3]>,
    /// The direction the surface faces at each corner; empty: every triangle is flat
    pub normals: Vec<[f32; 3]>,
    /// Triangles, as corners
    pub tris: Vec<[u32; 3]>,
    /// Each triangle's color
    pub colors: Vec<Rgba>,
    /// The points of [`Self::paths`]
    pub points: Vec<[f64; 3]>,
    /// Lines and flat shapes, in the order they are drawn
    pub paths: Vec<Path>,
    /// Bounds of everything
    pub bounds: Option<([f64; 3], [f64; 3])>,
    /// Bounds of the part worth showing first: without the few things far away from the rest
    pub home: Option<([f64; 3], [f64; 3])>,
    /// Something was left out: the file holds more than is drawn
    pub cut: bool,
    /// What is known of the file: a key the app translates, and a value
    pub facts: Vec<(String, String)>,
}

/// Collects a scene in the file's own coordinates.
#[derive(Default)]
pub struct Builder {
    /// Corners in the file's coordinates
    pub verts: Vec<[f64; 3]>,
    /// One per corner, or empty
    pub normals: Vec<[f32; 3]>,
    /// Triangles
    pub tris: Vec<[u32; 3]>,
    /// Their colors
    pub colors: Vec<Rgba>,
    /// Points of the paths
    pub points: Vec<[f64; 3]>,
    /// Lines and shapes
    pub paths: Vec<Path>,
    /// Draw the edges where two faces meet at an angle
    pub edges: bool,
    /// See [`Scene::flat`]
    pub flat: bool,
    /// See [`Scene::cut`]
    pub cut: bool,
    /// See [`Scene::facts`]
    pub facts: Vec<(String, String)>,
}

impl Builder {
    /// One triangle of its own corners.
    pub fn tri(&mut self, corners: [[f64; 3]; 3], color: Rgba) {
        if self.tris.len() >= MAX_TRIANGLES {
            self.cut = true;
            return;
        }
        let Ok(at) = u32::try_from(self.verts.len()) else {
            return;
        };
        self.verts.extend(corners);
        self.tris.push([at, at + 1, at + 2]);
        self.colors.push(color);
    }

    /// A mesh: corners and the triangles among them.
    pub fn mesh(
        &mut self,
        verts: impl IntoIterator<Item = [f64; 3]>,
        tris: impl IntoIterator<Item = [u32; 3]>,
        color: Rgba,
    ) {
        let Ok(base) = u32::try_from(self.verts.len()) else {
            return;
        };
        self.verts.extend(verts);
        let count = u32::try_from(self.verts.len()).unwrap_or(u32::MAX) - base;
        for t in tris {
            if self.tris.len() >= MAX_TRIANGLES {
                self.cut = true;
                return;
            }
            if t.iter().all(|&i| i < count) {
                self.tris.push(t.map(|i| i + base));
                self.colors.push(color);
            }
        }
    }

    /// A line or shape of `points`.
    pub fn path(
        &mut self,
        kind: PathKind,
        color: Rgba,
        contrast: bool,
        points: impl IntoIterator<Item = [f64; 3]>,
    ) {
        if self.points.len() >= MAX_POINTS {
            self.cut = true;
            return;
        }
        let start = self.points.len();
        self.points.extend(
            points
                .into_iter()
                .filter(|p| p.iter().all(|c| c.is_finite() && c.abs() < 1e15)),
        );
        let len = self.points.len() - start;
        if len == 0 || (kind == PathKind::Fill && len < 3) {
            self.points.truncate(start);
            return;
        }
        let (Ok(start), Ok(len)) = (u32::try_from(start), u32::try_from(len)) else {
            return;
        };
        self.paths.push(Path {
            kind,
            color,
            contrast,
            start,
            len,
            bounds: [0.; 4],
        });
    }

    /// Whether there is anything to draw.
    pub fn is_empty(&self) -> bool {
        self.tris.is_empty() && self.paths.is_empty()
    }

    /// A row of the details: a key the app translates, and its value.
    pub fn fact(&mut self, key: &str, value: impl Into<String>) {
        self.facts.push((key.to_owned(), value.into()));
    }

    /// The scene: coordinates around their center, bounds, edges.
    pub fn finish(mut self) -> Scene {
        // A corner that isn't a number takes its triangles with it.
        let bad = |p: &[f64; 3]| p.iter().any(|c| !c.is_finite() || c.abs() > 1e15);
        if self.verts.iter().any(bad) {
            let verts = &self.verts;
            let keep: Vec<bool> = self
                .tris
                .iter()
                .map(|t| t.iter().all(|&i| !bad(&verts[i as usize])))
                .collect();
            let mut k = keep.iter();
            self.tris.retain(|_| *k.next().unwrap_or(&true));
            let mut k = keep.iter();
            self.colors.retain(|_| *k.next().unwrap_or(&true));
            for v in &mut self.verts {
                if v.iter().any(|c| !c.is_finite() || c.abs() > 1e15) {
                    *v = [0.; 3];
                }
            }
        }
        // Corners no triangle uses say nothing about the model's size.
        let mut used = vec![false; self.verts.len()];
        for t in &self.tris {
            for &i in t {
                used[i as usize] = true;
            }
        }
        let corners = || {
            self.verts
                .iter()
                .zip(&used)
                .filter(|(_, used)| **used)
                .map(|(v, _)| *v)
        };
        let all = bounds_of(corners().chain(self.points.iter().copied()));
        let center = all.map_or([0.; 3], |(a, b)| {
            std::array::from_fn(|i| f64::midpoint(a[i], b[i]))
        });
        let moved = |p: [f64; 3]| -> [f64; 3] { std::array::from_fn(|i| p[i] - center[i]) };
        let verts: Vec<[f32; 3]> = self
            .verts
            .iter()
            .map(|v| moved(*v).map(|c| c as f32))
            .collect();
        for p in &mut self.points {
            *p = moved(*p);
        }
        for path in &mut self.paths {
            let run = &self.points[path.start as usize..(path.start + path.len) as usize];
            path.bounds = run.iter().fold(
                [
                    f64::INFINITY,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    f64::NEG_INFINITY,
                ],
                |b, p| {
                    [
                        b[0].min(p[0]),
                        b[1].min(p[1]),
                        b[2].max(p[0]),
                        b[3].max(p[1]),
                    ]
                },
            );
        }
        let normals = if self.normals.len() == verts.len() {
            self.normals
        } else {
            Vec::new()
        };
        let mut scene = Scene {
            flat: self.flat,
            center,
            verts,
            normals,
            tris: self.tris,
            colors: self.colors,
            points: self.points,
            paths: self.paths,
            bounds: all.map(|(a, b)| (moved(a), moved(b))),
            home: None,
            cut: self.cut,
            facts: self.facts,
        };
        scene.home = scene.bounds;
        if scene.flat {
            scene.home = scene.near_home().or(scene.bounds);
        } else if self.edges && scene.tris.len() <= EDGE_TRIANGLES {
            scene.add_edges();
        }
        scene
    }
}

/// The bounds of some points.
pub(crate) fn bounds_of(points: impl Iterator<Item = [f64; 3]>) -> Option<([f64; 3], [f64; 3])> {
    points.fold(None, |b, p| {
        let (mut lo, mut hi) = b.unwrap_or((p, p));
        for i in 0..3 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
        Some((lo, hi))
    })
}

impl Scene {
    /// Bounds of the drawing without the strays: a line left a hundred kilometers away would
    /// otherwise make the drawing itself a dot. `None` when nothing is far off.
    fn near_home(&self) -> Option<([f64; 3], [f64; 3])> {
        if self.paths.len() < 20 {
            return None;
        }
        let span = |axis: usize| {
            let mut lows: Vec<f64> = self.paths.iter().map(|p| p.bounds[axis]).collect();
            let mut highs: Vec<f64> = self.paths.iter().map(|p| p.bounds[axis + 2]).collect();
            lows.sort_by(f64::total_cmp);
            highs.sort_by(f64::total_cmp);
            let n = lows.len();
            let (q1, q3) = (lows[n / 50], highs[n - 1 - n / 50]);
            // Anything within once the middle part's own size of it belongs to it.
            let room = (q3 - q1).max(1e-9);
            let low = lows.iter().find(|v| **v >= q1 - room).copied();
            let high = highs.iter().rev().find(|v| **v <= q3 + room).copied();
            (low.unwrap_or(q1), high.unwrap_or(q3))
        };
        let ((x0, x1), (y0, y1)) = (span(0), span(1));
        let (lo, hi) = self.bounds?;
        let far = (hi[0] - lo[0]) > (x1 - x0) * 3. || (hi[1] - lo[1]) > (y1 - y0) * 3.;
        (far && x1 > x0 && y1 > y0).then_some(([x0, y0, lo[2]], [x1, y1, hi[2]]))
    }

    /// Lines along the edges where the surface turns sharply, or ends.
    fn add_edges(&mut self) {
        let Some((lo, hi)) = self.bounds else { return };
        let size = (0..3).map(|i| hi[i] - lo[i]).fold(0., f64::max);
        if size <= 0. {
            return;
        }
        // Corners at the same place count as one, however the file wrote them.
        let grid = (size * 2e-6) as f32;
        let mut ids: HashMap<[i32; 3], u32> = HashMap::with_capacity(self.verts.len() / 2);
        let mut places: Vec<[f32; 3]> = Vec::new();
        // From here on every triangle has its corners to itself, so each can face its own way.
        self.verts = self
            .tris
            .iter()
            .flatten()
            .map(|i| self.verts[*i as usize])
            .collect();
        self.tris = (0..self.tris.len() as u32)
            .map(|i| [i * 3, i * 3 + 1, i * 3 + 2])
            .collect();
        let welded: Vec<u32> = self
            .verts
            .iter()
            .map(|v| {
                let key = v.map(|c| (c / grid).round() as i32);
                *ids.entry(key).or_insert_with(|| {
                    places.push(*v);
                    u32::try_from(places.len() - 1).unwrap_or(0)
                })
            })
            .collect();
        self.smooth(&welded, places.len());
        let mut sides: HashMap<(u32, u32), ([f32; 3], u8)> =
            HashMap::with_capacity(self.tris.len() * 3 / 2);
        let mut sharp: Vec<(u32, u32)> = Vec::new();
        for ids in welded.as_chunks::<3>().0 {
            let Some(n) = normal(ids.map(|i| places[i as usize])) else {
                continue;
            };
            for (a, b) in [(ids[0], ids[1]), (ids[1], ids[2]), (ids[2], ids[0])] {
                if a == b {
                    continue;
                }
                let key = (a.min(b), a.max(b));
                match sides.entry(key) {
                    std::collections::hash_map::Entry::Vacant(e) => {
                        e.insert((n, 1));
                    }
                    std::collections::hash_map::Entry::Occupied(mut e) => {
                        let (first, count) = *e.get();
                        let dot = (0..3).map(|i| first[i] * n[i]).sum::<f32>();
                        // Faces may be wound either way: only the angle between planes counts.
                        if count == 1 && dot.abs() < 0.86 {
                            sharp.push(key);
                        }
                        e.get_mut().1 = count.saturating_add(1);
                    }
                }
            }
        }
        sharp.extend(
            sides
                .iter()
                .filter(|(_, (_, count))| *count == 1)
                .map(|(key, _)| *key),
        );
        // A surface of nothing but edges (an organic mesh cut small) is better without.
        if sharp.len() > self.tris.len().max(2000) * 5 / 4 {
            return;
        }
        for (a, b) in sharp {
            let Ok(start) = u32::try_from(self.points.len()) else {
                return;
            };
            for i in [a, b] {
                self.points.push(places[i as usize].map(f64::from));
            }
            self.paths.push(Path {
                kind: PathKind::Line(10),
                color: [45, 48, 54, 255],
                contrast: false,
                start,
                len: 2,
                bounds: [0.; 4],
            });
        }
    }

    /// Which way each corner faces, where a surface is round: together with its neighbors that turn
    /// only a little from it.
    fn smooth(&mut self, welded: &[u32], places: usize) {
        if !self.normals.is_empty() {
            return;
        }
        let corner = |t: &[u32; 3]| t.map(|i| self.verts[i as usize]);
        let faces: Vec<Option<[f32; 3]>> = self.tris.iter().map(|t| normal(corner(t))).collect();
        // The triangles around each place, one list after another.
        let mut starts = vec![0_u32; places + 1];
        for w in welded {
            starts[*w as usize + 1] += 1;
        }
        for i in 1..starts.len() {
            starts[i] += starts[i - 1];
        }
        let mut next = starts.clone();
        let mut around = vec![0_u32; welded.len()];
        for (i, w) in welded.iter().enumerate() {
            let at = &mut next[*w as usize];
            around[*at as usize] = (i / 3) as u32;
            *at += 1;
        }
        self.normals = welded
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let Some(own) = faces[i / 3] else {
                    return [0., 0., 1.];
                };
                let range = starts[*w as usize] as usize..starts[*w as usize + 1] as usize;
                // A place where very many meet is no round surface.
                if range.len() > 64 {
                    return own;
                }
                let mut sum = own;
                for t in &around[range] {
                    let Some(n) = faces[*t as usize].filter(|_| *t as usize != i / 3) else {
                        continue;
                    };
                    let along = (0..3).map(|k| own[k] * n[k]).sum::<f32>();
                    if along.abs() > 0.86 && along.abs() < 0.999_99 {
                        for k in 0..3 {
                            sum[k] += n[k] * along.signum();
                        }
                    }
                }
                let length = sum.iter().map(|c| c * c).sum::<f32>().sqrt().max(1e-12);
                sum.map(|c| c / length)
            })
            .collect();
    }

    /// Width, depth and height.
    pub fn size(&self) -> Option<[f64; 3]> {
        self.bounds
            .map(|(lo, hi)| std::array::from_fn(|i| hi[i] - lo[i]))
    }

    /// Writes the scene for [`Self::read`].
    pub fn write(&self, out: &mut impl Write) -> io::Result<()> {
        out.write_all(BEGINS)?;
        out.write_all(&[u8::from(self.flat), u8::from(self.cut)])?;
        numbers(out, self.center)?;
        for b in [self.bounds, self.home] {
            let (lo, hi) = b.unwrap_or(([f64::NAN; 3], [f64::NAN; 3]));
            numbers(out, lo)?;
            numbers(out, hi)?;
        }
        count(out, self.facts.len())?;
        for (key, value) in &self.facts {
            for text in [key, value] {
                count(out, text.len())?;
                out.write_all(text.as_bytes())?;
            }
        }
        list(out, &self.verts, |v| bytes3(v.map(f32::to_le_bytes)))?;
        list(out, &self.normals, |v| bytes3(v.map(f32::to_le_bytes)))?;
        list(out, &self.tris, |v| bytes3(v.map(u32::to_le_bytes)))?;
        list(out, &self.colors, |c| *c)?;
        list(out, &self.points, |p| {
            let mut b = [0; 24];
            for (i, c) in p.iter().enumerate() {
                b[i * 8..i * 8 + 8].copy_from_slice(&c.to_le_bytes());
            }
            b
        })?;
        list(out, &self.paths, |p| {
            let mut b = [0; 48];
            let (kind, width) = match p.kind {
                PathKind::Line(w) => (0, w),
                PathKind::Fill => (1, 0),
            };
            b[0] = kind;
            b[1] = u8::from(p.contrast);
            b[2..4].copy_from_slice(&width.to_le_bytes());
            b[4..8].copy_from_slice(&p.color);
            b[8..12].copy_from_slice(&p.start.to_le_bytes());
            b[12..16].copy_from_slice(&p.len.to_le_bytes());
            for (i, c) in p.bounds.iter().enumerate() {
                b[16 + i * 8..24 + i * 8].copy_from_slice(&c.to_le_bytes());
            }
            b
        })
    }

    /// Reads what [`Self::write`] wrote. Counts that can't be, and indexes past the end, are
    /// errors: what comes from the host is not trusted to be whole.
    pub fn read(from: &mut impl Read) -> io::Result<Self> {
        let mut head = [0; 10];
        from.read_exact(&mut head)?;
        if head[..8] != *BEGINS {
            return Err(broken());
        }
        let center = read_numbers(from)?;
        let mut two = [None; 2];
        for b in &mut two {
            let (lo, hi) = (read_numbers(from)?, read_numbers(from)?);
            *b = lo[0].is_finite().then_some((lo, hi));
        }
        let mut facts = Vec::new();
        for _ in 0..read_count(from, 1000)? {
            let mut texts = [String::new(), String::new()];
            for text in &mut texts {
                let mut b = vec![0; read_count(from, 100_000)?];
                from.read_exact(&mut b)?;
                *text = String::from_utf8_lossy(&b).into_owned();
            }
            let [key, value] = texts;
            facts.push((key, value));
        }
        let f3 = |b: &[u8; 12]| thirds(b).map(f32::from_le_bytes);
        let verts = read_list(from, MAX_TRIANGLES * 3, f3)?;
        let normals = read_list(from, MAX_TRIANGLES * 3, f3)?;
        let tris = read_list(from, MAX_TRIANGLES, |b| thirds(b).map(u32::from_le_bytes))?;
        let colors: Vec<Rgba> = read_list(from, MAX_TRIANGLES, |b: &[u8; 4]| *b)?;
        let points = read_list(from, MAX_POINTS * 3, |b: &[u8; 24]| {
            std::array::from_fn(|i| f64::from_le_bytes(eight(b, i * 8)))
        })?;
        let paths = read_list(from, MAX_POINTS * 3, |b: &[u8; 48]| Path {
            kind: if b[0] == 0 {
                PathKind::Line(u16::from_le_bytes([b[2], b[3]]))
            } else {
                PathKind::Fill
            },
            contrast: b[1] != 0,
            color: [b[4], b[5], b[6], b[7]],
            start: u32::from_le_bytes([b[8], b[9], b[10], b[11]]),
            len: u32::from_le_bytes([b[12], b[13], b[14], b[15]]),
            bounds: std::array::from_fn(|i| f64::from_le_bytes(eight(b, 16 + i * 8))),
        })?;
        let whole = colors.len() == tris.len()
            && (normals.is_empty() || normals.len() == verts.len())
            && tris.iter().flatten().all(|&i| (i as usize) < verts.len())
            && paths
                .iter()
                .all(|p| p.start as usize + p.len as usize <= points.len());
        if !whole {
            return Err(broken());
        }
        Ok(Self {
            flat: head[8] != 0,
            cut: head[9] != 0,
            center,
            verts,
            normals,
            tris,
            colors,
            points,
            paths,
            bounds: two[0],
            home: two[1],
            facts,
        })
    }
}

/// What a scene that is written begins with.
pub const BEGINS: &[u8; 8] = b"SHscene1";

fn broken() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "not a whole scene")
}

/// The direction a triangle faces, or `None` when it has no area.
pub(crate) fn normal(t: [[f32; 3]; 3]) -> Option<[f32; 3]> {
    let side =
        |i: usize| -> [f64; 3] { std::array::from_fn(|k| f64::from(t[i][k]) - f64::from(t[0][k])) };
    let n = cross(side(1), side(2));
    let length = dot(n, n).sqrt();
    (length > 0.).then(|| n.map(|c| (c / length) as f32))
}

pub(crate) fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(crate) fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

pub(crate) fn unit(a: [f64; 3]) -> Option<[f64; 3]> {
    let length = dot(a, a).sqrt();
    (length > 1e-300 && length.is_finite()).then(|| a.map(|c| c / length))
}

fn numbers(out: &mut impl Write, n: [f64; 3]) -> io::Result<()> {
    n.iter().try_for_each(|c| out.write_all(&c.to_le_bytes()))
}

fn read_numbers(from: &mut impl Read) -> io::Result<[f64; 3]> {
    let mut b = [0; 24];
    from.read_exact(&mut b)?;
    Ok(std::array::from_fn(|i| {
        f64::from_le_bytes(eight(&b, i * 8))
    }))
}

fn count(out: &mut impl Write, n: usize) -> io::Result<()> {
    out.write_all(&(n as u64).to_le_bytes())
}

fn read_count(from: &mut impl Read, most: usize) -> io::Result<usize> {
    let mut b = [0; 8];
    from.read_exact(&mut b)?;
    usize::try_from(u64::from_le_bytes(b))
        .ok()
        .filter(|n| *n <= most)
        .ok_or_else(broken)
}

/// Items per write: a buffer of a few hundred kilobytes.
const BLOCK: usize = 16 * 1024;

fn list<T, const N: usize>(
    out: &mut impl Write,
    items: &[T],
    bytes: impl Fn(&T) -> [u8; N],
) -> io::Result<()> {
    count(out, items.len())?;
    let mut buffer = Vec::with_capacity(BLOCK * N);
    for block in items.chunks(BLOCK) {
        buffer.clear();
        for item in block {
            buffer.extend_from_slice(&bytes(item));
        }
        out.write_all(&buffer)?;
    }
    Ok(())
}

fn read_list<T, const N: usize>(
    from: &mut impl Read,
    most: usize,
    item: impl Fn(&[u8; N]) -> T,
) -> io::Result<Vec<T>> {
    let n = read_count(from, most)?;
    let mut items = Vec::with_capacity(n.min(1 << 20));
    let mut buffer = vec![0; BLOCK * N];
    let mut left = n;
    while left > 0 {
        let now = left.min(BLOCK);
        from.read_exact(&mut buffer[..now * N])?;
        let (whole, _) = buffer[..now * N].as_chunks::<N>();
        items.extend(whole.iter().map(&item));
        left -= now;
    }
    Ok(items)
}

fn bytes3(parts: [[u8; 4]; 3]) -> [u8; 12] {
    std::array::from_fn(|i| parts[i / 4][i % 4])
}

fn thirds(b: &[u8; 12]) -> [[u8; 4]; 3] {
    std::array::from_fn(|i| std::array::from_fn(|k| b[i * 4 + k]))
}

fn eight(b: &[u8], at: usize) -> [u8; 8] {
    std::array::from_fn(|i| b[at + i])
}
