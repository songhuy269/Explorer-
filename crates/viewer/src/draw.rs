//! Drawing a [`Scene`] in software: no graphics card is asked, so it looks the same everywhere and
//! can't take a driver down with it. The picture is cut into bands, one per thread.

use crate::scene::{PathKind, Rgba, Scene, cross, dot, normal};

/// Where a scene is looked at from. Parallel projection: sizes compare across the model.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// What the middle of the picture shows, in the scene's coordinates
    pub target: [f64; 3],
    /// How much of the scene the picture is high
    pub height: f64,
    /// Turned around the vertical axis, in radians
    pub yaw: f64,
    /// Looking down from this angle over the horizon, in radians
    pub pitch: f64,
}

/// A picture: red, green, blue, opacity per pixel, rows from the top.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    /// Pixels across
    pub width: u32,
    /// Pixels down
    pub height: u32,
    /// The pixels
    pub rgba: Vec<u8>,
}

/// How a picture is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// The ground at the top and at the bottom
    pub ground: [[u8; 3]; 2],
    /// A quick picture while the mouse moves: one sample per pixel, and the biggest triangles only
    /// of a very large model
    pub quick: bool,
}

/// The least and most of the scene a picture can be high, as parts of its whole size.
const ZOOM_RANGE: (f64, f64) = (1e-7, 8.);
/// Triangles drawn of a quick picture.
const QUICK_TRIANGLES: usize = 700_000;

impl Camera {
    /// The whole of `scene` in a picture `aspect` times as wide as high. `everything` also shows
    /// what lies far off ([`Scene::home`]).
    pub fn fit(scene: &Scene, aspect: f64, everything: bool) -> Self {
        let mut camera = Self {
            target: [0.; 3],
            height: 1.,
            yaw: if scene.flat { 0. } else { -35_f64.to_radians() },
            pitch: if scene.flat {
                std::f64::consts::FRAC_PI_2
            } else {
                28_f64.to_radians()
            },
        };
        camera.fit_again(scene, aspect, everything);
        camera
    }

    /// The whole scene again, from the side it is looked at now.
    pub fn fit_again(&mut self, scene: &Scene, aspect: f64, everything: bool) {
        let bounds = if everything { scene.bounds } else { scene.home };
        let Some((lo, hi)) = bounds else { return };
        self.target = std::array::from_fn(|i| f64::midpoint(lo[i], hi[i]));
        let (right, up, _) = self.axes();
        let (mut w, mut h) = (0_f64, 0_f64);
        for corner in 0..8 {
            let d: [f64; 3] = std::array::from_fn(|i| {
                (if corner >> i & 1 == 1 { hi[i] } else { lo[i] }) - self.target[i]
            });
            w = w.max(dot(d, right).abs() * 2.);
            h = h.max(dot(d, up).abs() * 2.);
        }
        self.height = (h.max(w / aspect.max(1e-3)) * 1.06).max(1e-9);
    }

    /// To the right, up, and toward the eye.
    pub fn axes(&self) -> ([f64; 3], [f64; 3], [f64; 3]) {
        let ((ys, yc), (ps, pc)) = (self.yaw.sin_cos(), self.pitch.sin_cos());
        let right = [yc, ys, 0.];
        // From above, up on the picture is the model's y.
        let eye = [pc * ys, -pc * yc, ps];
        (right, cross(eye, right), eye)
    }

    /// Turns the model under the mouse: `dx`, `dy` in parts of the picture's height.
    pub fn turn(&mut self, dx: f64, dy: f64) {
        self.yaw = (self.yaw - dx * 3.2).rem_euclid(std::f64::consts::TAU);
        let top = std::f64::consts::FRAC_PI_2;
        self.pitch = (self.pitch + dy * 3.2).clamp(-top, top);
    }

    /// Moves the picture with the mouse: `dx`, `dy` in parts of the picture's height.
    pub fn pan(&mut self, dx: f64, dy: f64) {
        let (right, up, _) = self.axes();
        for i in 0..3 {
            self.target[i] += (-right[i] * dx + up[i] * dy) * self.height;
        }
    }

    /// Zooms in by `factor` with what is at `x`, `y` staying there: parts of the picture's height
    /// from its middle, `y` downwards.
    pub fn zoom(&mut self, scene: &Scene, factor: f64, x: f64, y: f64) {
        let whole = scene
            .size()
            .map_or(1., |s| s.into_iter().fold(0., f64::max))
            .max(1e-9);
        let next = (self.height / factor).clamp(whole * ZOOM_RANGE.0, whole * ZOOM_RANGE.1);
        let (right, up, _) = self.axes();
        for i in 0..3 {
            self.target[i] += (right[i] * x - up[i] * y) * (self.height - next);
        }
        self.height = next;
    }
}

/// A scene prepared for drawing: what each picture of it needs again.
pub struct Painter {
    scene: Scene,
    /// Which way each triangle faces
    faces: Vec<[f32; 3]>,
    /// The biggest triangles of a model too large to draw whole while it moves
    biggest: Vec<u32>,
    /// Triangles seen through, drawn last
    clear: Vec<u32>,
}

/// What a band's rows are drawn into.
struct Band<'a> {
    /// First row
    top: i32,
    rows: i32,
    width: i32,
    color: &'a mut [[u8; 4]],
    /// Empty for a flat drawing
    depth: &'a mut [f32],
}

fn threads() -> usize {
    std::thread::available_parallelism()
        .map_or(4, usize::from)
        .clamp(1, 12)
}

impl Painter {
    /// Prepares `scene`.
    pub fn new(scene: Scene) -> Self {
        let corners = |t: &[u32; 3]| t.map(|i| scene.verts[i as usize]);
        let faces: Vec<[f32; 3]> = scene
            .tris
            .iter()
            .map(|t| normal(corners(t)).unwrap_or([0., 0., 1.]))
            .collect();
        let biggest = if scene.tris.len() > QUICK_TRIANGLES * 3 / 2 {
            let size = |t: &[u32; 3]| {
                let c = corners(t);
                let side = |a: usize, b: usize| {
                    (0..3)
                        .map(|i| (c[a][i] - c[b][i]).abs())
                        .fold(0_f32, f32::max)
                };
                side(0, 1).max(side(1, 2)).max(side(2, 0))
            };
            let mut order: Vec<(f32, u32)> = scene.tris.iter().map(size).zip(0_u32..).collect();
            order.select_nth_unstable_by(QUICK_TRIANGLES, |a, b| b.0.total_cmp(&a.0));
            order.truncate(QUICK_TRIANGLES);
            order.into_iter().map(|(_, i)| i).collect()
        } else {
            Vec::new()
        };
        let clear = (0_u32..)
            .zip(&scene.colors)
            .filter(|(_, c)| c[3] < 250)
            .map(|(i, _)| i)
            .collect();
        Self {
            scene,
            faces,
            biggest,
            clear,
        }
    }

    /// The scene.
    pub const fn scene(&self) -> &Scene {
        &self.scene
    }

    /// The picture `camera` sees, `width` by `height` pixels.
    pub fn draw(&self, camera: &Camera, width: u32, height: u32, look: Look) -> Frame {
        let samples: u32 = if look.quick { 1 } else { 2 };
        let (width, height) = (width.clamp(1, 8192), height.clamp(1, 8192));
        let (w, h) = ((width * samples) as i32, (height * samples) as i32);
        let pixels = w as usize * h as usize;
        let mut color = ground(look.ground, w as usize, h as usize);
        let mut depth = if self.scene.flat {
            Vec::new()
        } else {
            vec![f32::NEG_INFINITY; pixels]
        };
        let view = View::new(camera, w, h);
        let n = threads();
        let band_rows = (h as usize).div_ceil(n).max(1);

        let corners = if self.scene.tris.is_empty() {
            Vec::new()
        } else {
            self.project(&view, n)
        };
        let some = look.quick && !self.biggest.is_empty();
        let count = if some {
            self.biggest.len()
        } else {
            self.scene.tris.len()
        };
        let nth = |i: usize| if some { self.biggest[i] as usize } else { i };
        // Which triangles touch which band, worked out in parts.
        let part = count.div_ceil(n).max(1);
        let bins: Vec<Vec<Vec<u32>>> = std::thread::scope(|s| {
            let jobs: Vec<_> = (0..count.div_ceil(part))
                .map(|k| {
                    let corners = &corners;
                    s.spawn(move || {
                        let mut bins = vec![Vec::new(); n];
                        for i in k * part..((k + 1) * part).min(count) {
                            let i = nth(i);
                            if self.scene.colors[i][3] < 250 {
                                continue;
                            }
                            let t = self.scene.tris[i].map(|c| corners[c as usize]);
                            let Some((from, to)) = rows_of(&t, w, h) else {
                                continue;
                            };
                            let (from, to) = (from as usize / band_rows, to as usize / band_rows);
                            for bin in &mut bins[from..=to.min(n - 1)] {
                                bin.push(i as u32);
                            }
                        }
                        bins
                    })
                })
                .collect();
            jobs.into_iter()
                .map(|j| j.join().unwrap_or_default())
                .collect()
        });

        let row = w as usize * band_rows;
        std::thread::scope(|s| {
            let mut depths = depth.chunks_mut(row);
            for (b, color) in color.chunks_mut(row).enumerate() {
                let mut band = Band {
                    top: (b * band_rows) as i32,
                    rows: (color.len() / w as usize) as i32,
                    width: w,
                    color,
                    depth: depths.next().unwrap_or_default(),
                };
                let (bins, corners, view) = (&bins, &corners, &view);
                s.spawn(move || {
                    for bin in bins {
                        for &i in bin.get(b).map_or(&[][..], Vec::as_slice) {
                            self.triangle(&mut band, i as usize, corners, view);
                        }
                    }
                    self.paths(&mut band, view, samples as i32, look.ground);
                    for &i in &self.clear {
                        self.triangle(&mut band, i as usize, corners, view);
                    }
                });
            }
        });
        Frame {
            width,
            height,
            rgba: if samples == 1 {
                color.into_flattened()
            } else {
                halved(&color, w as usize, h as usize)
            },
        }
    }

    /// Every corner on the picture, with its distance toward the eye.
    fn project(&self, view: &View, n: usize) -> Vec<[f32; 3]> {
        let verts = &self.scene.verts;
        let mut out = vec![[0_f32; 3]; verts.len()];
        let part = verts.len().div_ceil(n).max(1);
        std::thread::scope(|s| {
            for (from, to) in verts.chunks(part).zip(out.chunks_mut(part)) {
                s.spawn(move || {
                    for (v, o) in from.iter().zip(to) {
                        *o = view.at(v.map(f64::from)).map(|c| c as f32);
                    }
                });
            }
        });
        out
    }

    fn triangle(&self, band: &mut Band<'_>, i: usize, corners: &[[f32; 3]], view: &View) {
        let ids = self.scene.tris[i];
        let light = if self.scene.normals.is_empty() {
            [view.light(self.faces[i]); 3]
        } else {
            ids.map(|c| view.light(self.scene.normals[c as usize]))
        };
        fill(
            band,
            ids.map(|c| corners[c as usize]),
            light,
            self.scene.colors[i],
        );
    }

    fn paths(&self, band: &mut Band<'_>, view: &View, samples: i32, ground: [[u8; 3]; 2]) {
        let flat = self.scene.flat;
        let dark = ground[0].iter().map(|c| u32::from(*c)).sum::<u32>() < 384;
        let (top, bottom) = (f64::from(band.top), f64::from(band.top + band.rows));
        let mut run: Vec<[f64; 3]> = Vec::new();
        for path in &self.scene.paths {
            let color = if path.contrast {
                let c = if dark { 255 } else { 0 };
                [c, c, c, path.color[3]]
            } else {
                path.color
            };
            let half = match path.kind {
                // No thinner than a pixel, and no wider than a pen looks.
                PathKind::Line(tenths) => {
                    (f64::from(tenths) / 10. * f64::from(samples)).clamp(f64::from(samples), 40.)
                }
                PathKind::Fill => 0.,
            };
            if flat {
                let a = view.at([path.bounds[0], path.bounds[3], 0.]);
                let b = view.at([path.bounds[2], path.bounds[1], 0.]);
                if b[0] < -half
                    || a[0] > f64::from(band.width) + half
                    || b[1] < top - half
                    || a[1] > bottom + half
                {
                    continue;
                }
                // Too small to have a shape: a dot where it is.
                if b[0] - a[0] < 1. && b[1] - a[1] < 1. {
                    dot_at(band, a, color);
                    continue;
                }
            }
            let points = &self.scene.points[path.start as usize..(path.start + path.len) as usize];
            match path.kind {
                PathKind::Line(_) => {
                    let width = half.round().max(1.) as i32;
                    let mut last = view.at(points[0]);
                    if points.len() == 1 {
                        dot_at(band, last, color);
                    }
                    for p in &points[1..] {
                        let next = view.at(*p);
                        // Steps smaller than a pixel join the next one.
                        if flat
                            && (next[0] - last[0]).abs() < 0.5
                            && (next[1] - last[1]).abs() < 0.5
                            && !std::ptr::eq(p, &raw const points[points.len() - 1])
                        {
                            continue;
                        }
                        line(band, last, next, width, color);
                        last = next;
                    }
                }
                PathKind::Fill => {
                    run.clear();
                    run.extend(points.iter().map(|p| view.at(*p)));
                    for t in run.as_chunks::<3>().0 {
                        fill(band, t.map(|c| c.map(|v| v as f32)), [1.; 3], color);
                    }
                }
            }
        }
    }
}

/// A camera worked out for one picture.
struct View {
    right: [f64; 3],
    up: [f64; 3],
    eye: [f64; 3],
    target: [f64; 3],
    /// Pixels per unit of the scene
    scale: f64,
    middle: [f64; 2],
}

impl View {
    fn new(camera: &Camera, w: i32, h: i32) -> Self {
        let (right, up, eye) = camera.axes();
        Self {
            right,
            up,
            eye,
            target: camera.target,
            scale: f64::from(h) / camera.height.max(1e-12),
            middle: [f64::from(w) / 2., f64::from(h) / 2.],
        }
    }

    /// Where a point is on the picture, and how near (in pixels, more is nearer).
    fn at(&self, p: [f64; 3]) -> [f64; 3] {
        let d: [f64; 3] = std::array::from_fn(|i| p[i] - self.target[i]);
        [
            self.middle[0] + dot(d, self.right) * self.scale,
            self.middle[1] - dot(d, self.up) * self.scale,
            dot(d, self.eye) * self.scale,
        ]
    }

    /// How bright a surface facing `n` is: a light over the left shoulder and a weaker one from
    /// the right, moving with the eye. Both sides of a face are lit.
    fn light(&self, n: [f32; 3]) -> f32 {
        let n = n.map(f64::from);
        let mut v = [dot(n, self.right), dot(n, self.up), dot(n, self.eye)];
        if v[2] < 0. {
            v = v.map(|c| -c);
        }
        let from = |l: [f64; 3]| dot(v, l).max(0.);
        (0.34 + 0.56 * from([-0.45, 0.55, 0.70]) + 0.20 * from([0.7, 0.1, 0.7])).min(1.) as f32
    }
}

fn ground([top, bottom]: [[u8; 3]; 2], w: usize, h: usize) -> Vec<Rgba> {
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        let t = y as f32 / h.max(1) as f32;
        let c: [u8; 3] = std::array::from_fn(|i| {
            (f32::from(top[i]) * (1. - t) + f32::from(bottom[i]) * t).round() as u8
        });
        out.resize(out.len() + w, [c[0], c[1], c[2], 255]);
    }
    out
}

/// Two by two samples into one pixel.
fn halved(from: &[Rgba], w: usize, h: usize) -> Vec<u8> {
    let (ow, oh) = (w / 2, h / 2);
    let mut out = vec![0; ow * oh * 4];
    let n = threads();
    let rows = oh.div_ceil(n).max(1);
    std::thread::scope(|s| {
        for (k, part) in out.chunks_mut(rows * ow * 4).enumerate() {
            s.spawn(move || {
                for (y, row) in part.chunks_exact_mut(ow * 4).enumerate() {
                    let y = (k * rows + y) * 2;
                    let (a, b) = (&from[y * w..][..w], &from[(y + 1) * w..][..w]);
                    let pairs = a.as_chunks::<2>().0.iter().zip(b.as_chunks::<2>().0);
                    for (out, (a, b)) in row.as_chunks_mut::<4>().0.iter_mut().zip(pairs) {
                        for (i, o) in out.iter_mut().enumerate() {
                            let sum = u16::from(a[0][i])
                                + u16::from(a[1][i])
                                + u16::from(b[0][i])
                                + u16::from(b[1][i]);
                            *o = ((sum + 2) / 4) as u8;
                        }
                    }
                }
            });
        }
    });
    out
}

fn put(pixel: &mut Rgba, color: Rgba) {
    if color[3] == 255 {
        *pixel = color;
        return;
    }
    let a = u32::from(color[3]);
    for i in 0..3 {
        let mixed = u32::from(color[i]) * a + u32::from(pixel[i]) * (255 - a);
        pixel[i] = ((mixed + 127) / 255) as u8;
    }
}

/// The rows a triangle touches, or `None` when it is off the picture.
fn rows_of(t: &[[f32; 3]; 3], w: i32, h: i32) -> Option<(i32, i32)> {
    let low = |i: usize| t[0][i].min(t[1][i]).min(t[2][i]);
    let high = |i: usize| t[0][i].max(t[1][i]).max(t[2][i]);
    let (from, to) = (low(1).floor().max(0.), high(1).ceil().min((h - 1) as f32));
    let seen = from <= to && high(0) >= 0. && low(0) <= w as f32;
    seen.then_some((from as i32, to as i32))
}

/// A triangle, lit from corner to corner, behind what is nearer.
fn fill(band: &mut Band<'_>, t: [[f32; 3]; 3], light: [f32; 3], color: Rgba) {
    let (x, y) = (t.map(|c| c[0]), t.map(|c| c[1]));
    let area = (x[1] - x[0]) * (y[2] - y[0]) - (x[2] - x[0]) * (y[1] - y[0]);
    if area == 0. || !area.is_finite() {
        return;
    }
    let low = |v: [f32; 3]| v[0].min(v[1]).min(v[2]);
    let high = |v: [f32; 3]| v[0].max(v[1]).max(v[2]);
    let top = (low(y) - 0.5).ceil().max(band.top as f32) as i32;
    let bottom = (high(y) - 0.5)
        .floor()
        .min((band.top + band.rows - 1) as f32) as i32;
    let flat = light[0] == light[1] && light[1] == light[2];
    let lit = |l: f32| -> Rgba {
        [
            (f32::from(color[0]) * l) as u8,
            (f32::from(color[1]) * l) as u8,
            (f32::from(color[2]) * l) as u8,
            color[3],
        ]
    };
    let even = lit(light[0]);
    let deep = !band.depth.is_empty();
    // How the distance and the light change along a row and from row to row.
    let slope = |v: [f32; 3]| {
        let (a, b) = (v[1] - v[0], v[2] - v[0]);
        (
            (a * (y[2] - y[0]) - b * (y[1] - y[0])) / area,
            (b * (x[1] - x[0]) - a * (x[2] - x[0])) / area,
        )
    };
    let z = t.map(|c| c[2]);
    let (zx, zy) = slope(z);
    let (lx, ly) = slope(light);
    for row in top..=bottom {
        let cy = row as f32 + 0.5;
        // Where the row enters and leaves the triangle.
        let (mut from, mut to) = (f32::INFINITY, f32::NEG_INFINITY);
        for (a, b) in [(0, 1), (1, 2), (2, 0)] {
            let (y0, y1) = (y[a], y[b]);
            if (y0 <= cy) != (y1 <= cy) {
                let at = x[a] + (x[b] - x[a]) * ((cy - y0) / (y1 - y0));
                from = from.min(at);
                to = to.max(at);
            }
        }
        if from > to {
            continue;
        }
        let first = (from - 0.5).ceil().max(0.) as i32;
        let end = ((to - 0.5).ceil().min(band.width as f32)) as i32;
        if first >= end {
            continue;
        }
        let base = (row - band.top) as usize * band.width as usize;
        let (a, b) = (base + first as usize, base + end as usize);
        let cx = first as f32 + 0.5;
        if !deep {
            for pixel in &mut band.color[a..b] {
                put(pixel, even);
            }
            continue;
        }
        let mut near = z[0] + zx * (cx - x[0]) + zy * (cy - y[0]);
        let mut shine = light[0] + lx * (cx - x[0]) + ly * (cy - y[0]);
        for (pixel, depth) in band.color[a..b].iter_mut().zip(&mut band.depth[a..b]) {
            if near > *depth {
                if color[3] >= 250 {
                    *depth = near;
                }
                put(pixel, if flat { even } else { lit(shine.clamp(0., 1.)) });
            }
            near += zx;
            shine += lx;
        }
    }
}

fn dot_at(band: &mut Band<'_>, at: [f64; 3], color: Rgba) {
    let (x, y) = (at[0].floor(), at[1].floor() - f64::from(band.top));
    if x >= 0. && x < f64::from(band.width) && y >= 0. && y < f64::from(band.rows) {
        let i = y as usize * band.width as usize + x as usize;
        if band.depth.is_empty() || at[2] as f32 > band.depth[i] {
            put(&mut band.color[i], color);
        }
    }
}

/// How much nearer a line counts than the surface it lies on, in samples.
const LINE_LIFT: f64 = 1.6;

/// A straight line `width` samples wide.
fn line(band: &mut Band<'_>, a: [f64; 3], b: [f64; 3], width: i32, color: Rgba) {
    let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let steep = d[1].abs() > d[0].abs();
    // Along its longer way, one sample at a time.
    let (long, short) = if steep { (1, 0) } else { (0, 1) };
    if d[long].abs() < 1e-9 {
        dot_at(band, a, color);
        return;
    }
    let (a, d) = if d[long] < 0. {
        (b, d.map(|c| -c))
    } else {
        (a, d)
    };
    let end = a[long] + d[long];
    let (top, rows, wide) = (
        f64::from(band.top),
        f64::from(band.rows),
        f64::from(band.width),
    );
    let (low, high) = if steep { (top, top + rows) } else { (0., wide) };
    let mut from = a[long].max(low);
    let mut to = end.min(high);
    // Only the part that is inside the band the other way too.
    let slope = d[short] / d[long];
    let room = f64::from(width) + 1.;
    let (near, far) = if steep {
        (-room, wide + room)
    } else {
        (top - room, top + rows + room)
    };
    if slope.abs() > 1e-12 {
        let (p, q) = (
            a[long] + (near - a[short]) / slope,
            a[long] + (far - a[short]) / slope,
        );
        from = from.max(p.min(q));
        to = to.min(p.max(q));
    } else if a[short] < near || a[short] > far {
        return;
    }
    if from > to {
        return;
    }
    let (first, last) = (from.floor() as i32, to.floor() as i32);
    let deep = !band.depth.is_empty();
    let before = (width - 1) / 2;
    for step in first..=last {
        let along = (f64::from(step) + 0.5).clamp(a[long], end) - a[long];
        let across = (a[short] + slope * along).floor() as i32 - before;
        let near = (a[2] + d[2] * (along / d[long]) + LINE_LIFT) as f32;
        for k in across..across + width {
            let (x, y) = if steep { (k, step) } else { (step, k) };
            let y = y - band.top;
            if x < 0 || x >= band.width || y < 0 || y >= band.rows {
                continue;
            }
            let i = y as usize * band.width as usize + x as usize;
            if !deep || near > band.depth[i] {
                put(&mut band.color[i], color);
            }
        }
    }
}
