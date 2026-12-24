//! STL meshes (ASCII and binary): read the triangles and draw them shaded from above and to the
//! front, in a small software renderer (a depth buffer, one directional light, 2×2
//! supersampling). No GPU, no third-party code.

use super::{Fact, ModelInfo, Picture, group, u32_le};

/// Files are read up to this size (a binary STL of about 5 million triangles).
pub const MAX_BYTES: u64 = 256 << 20;
/// Triangles drawn at most; a bigger mesh is drawn from every n-th triangle (the facts still
/// count all).
const MAX_DRAWN: usize = 2_000_000;

/// Pixels looked at while drawing, at most: a mesh of millions of triangles that each cover much of
/// the picture (scan noise, a broken file) would otherwise be drawn for minutes.
const MAX_PIXELS: u64 = 1_500_000_000;

type V3 = [f32; 3];

/// A mesh's triangles: a binary file's are read where they are in it, so a big file isn't in
/// memory twice.
pub enum Mesh<'a> {
    /// A binary file's records, 50 bytes each
    Binary(&'a [u8]),
    /// An ASCII file's, read out of its text
    Ascii(Vec<[V3; 3]>),
}

impl Mesh<'_> {
    /// How many there are.
    pub fn len(&self) -> usize {
        match self {
            Self::Binary(records) => records.len() / 50,
            Self::Ascii(tris) => tris.len(),
        }
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether the file is text.
    pub const fn is_ascii(&self) -> bool {
        matches!(self, Self::Ascii(_))
    }

    /// Gives every `step`th triangle to `each`.
    pub fn each(&self, step: usize, mut each: impl FnMut(&[V3; 3])) {
        match self {
            Self::Binary(records) => {
                for rec in records.chunks_exact(50).step_by(step) {
                    let f =
                        |i: usize| f32::from_le_bytes([rec[i], rec[i + 1], rec[i + 2], rec[i + 3]]);
                    let v = |o: usize| [f(o), f(o + 4), f(o + 8)];
                    each(&[v(12), v(24), v(36)]);
                }
            }
            Self::Ascii(tris) => tris.iter().step_by(step).for_each(each),
        }
    }
}

/// The triangles of an STL file, or `None` when it isn't one.
pub fn parse(bytes: &[u8]) -> Option<Mesh<'_>> {
    let binary_len = u32_le(bytes, 80)
        .and_then(|n| usize::try_from(n).ok())
        .and_then(|n| n.checked_mul(50))
        .and_then(|n| n.checked_add(84));
    // Some binary files start with "solid" too; the length tells them apart.
    let looks_ascii =
        bytes.trim_ascii_start().starts_with(b"solid") && binary_len != Some(bytes.len());
    if looks_ascii && let Some(tris) = parse_ascii(bytes) {
        return Some(Mesh::Ascii(tris));
    }
    let count = usize::try_from(u32_le(bytes, 80)?).ok()?;
    let body = bytes.get(84..)?;
    let count = count.min(body.len() / 50);
    (count > 0).then(|| Mesh::Binary(&body[..count * 50]))
}

fn parse_ascii(bytes: &[u8]) -> Option<Vec<[V3; 3]>> {
    let text = String::from_utf8_lossy(bytes);
    let mut tris = Vec::new();
    let mut cur: Vec<V3> = Vec::with_capacity(3);
    for line in text.lines() {
        let mut words = line.split_ascii_whitespace();
        if words.next() != Some("vertex") {
            continue;
        }
        let mut n = || words.next().and_then(|w| w.parse::<f32>().ok());
        let (Some(x), Some(y), Some(z)) = (n(), n(), n()) else {
            continue;
        };
        cur.push([x, y, z]);
        if cur.len() == 3 {
            tris.push([cur[0], cur[1], cur[2]]);
            cur.clear();
        }
    }
    (!tris.is_empty()).then_some(tris)
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn norm(a: V3) -> V3 {
    let l = dot(a, a).sqrt();
    if l > 0.0 {
        [a[0] / l, a[1] / l, a[2] / l]
    } else {
        a
    }
}

/// A number for the Info list: up to 3 significant decimals, no trailing zeros.
fn num(x: f64) -> String {
    let digits = if x.abs() >= 100.0 {
        1
    } else if x.abs() >= 1.0 {
        2
    } else {
        3
    };
    let s = format!("{x:.digits$}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// Facts and a drawing of an STL file.
pub fn info(bytes: &[u8], max_side: u32) -> Option<ModelInfo> {
    let mesh = parse(bytes)?;
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    let (mut area, mut volume) = (0.0f64, 0.0f64);
    mesh.each(1, |t| {
        for v in t {
            if v.iter().any(|c| !c.is_finite()) {
                continue;
            }
            for k in 0..3 {
                lo[k] = lo[k].min(v[k]);
                hi[k] = hi[k].max(v[k]);
            }
        }
        let c = cross(sub(t[1], t[0]), sub(t[2], t[0]));
        let a = f64::from(dot(c, c).sqrt()) / 2.0;
        if a.is_finite() {
            area += a;
        }
        let v = f64::from(dot(t[0], cross(t[1], t[2]))) / 6.0;
        if v.is_finite() {
            volume += v;
        }
    });
    if lo
        .iter()
        .zip(&hi)
        .any(|(l, h)| l.partial_cmp(h).is_none_or(std::cmp::Ordering::is_gt))
    {
        return None;
    }
    let size = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
    let mut facts = vec![
        Fact::key(
            "format",
            if mesh.is_ascii() {
                "STL (ASCII)"
            } else {
                "STL (binary)"
            },
        ),
        Fact::key("triangles", group(mesh.len() as u64)),
        Fact::key(
            "bounds",
            format!(
                "{} × {} × {}",
                num(f64::from(size[0])),
                num(f64::from(size[1])),
                num(f64::from(size[2]))
            ),
        ),
        Fact::key("area", num(area)),
    ];
    // A closed mesh has a volume; an open one gives a meaningless number.
    if volume.abs() > 1e-9 {
        facts.push(Fact::key("volume", num(volume.abs())));
    }
    let picture = render(&mesh, lo, hi, max_side.clamp(64, 2048));
    Some(ModelInfo {
        picture: Some(picture),
        facts,
    })
}

/// Draw the mesh seen from the front-right, a little above (Z up, as most CAD exports are).
pub fn render(mesh: &Mesh<'_>, lo: V3, hi: V3, side: u32) -> Picture {
    const SS: u32 = 2;
    let center = [
        f32::midpoint(lo[0], hi[0]),
        f32::midpoint(lo[1], hi[1]),
        f32::midpoint(lo[2], hi[2]),
    ];
    // View: turn -35° about Z, then look from 30° above. The camera is on the -Y side looking
    // toward +Y, so X goes right and Z up. Returns (right, up, nearness).
    let (yaw, elev) = ((-35f32).to_radians(), 30f32.to_radians());
    let (sy, cy, se, ce) = (yaw.sin(), yaw.cos(), elev.sin(), elev.cos());
    let view = |v: V3| -> V3 {
        let p = sub(v, center);
        let x = p[0] * cy - p[1] * sy;
        let y = p[0] * sy + p[1] * cy;
        let z = p[2];
        [x, y * se + z * ce, -y * ce + z * se]
    };
    // Screen bounds of the box's corners.
    let mut s_lo = [f32::INFINITY; 2];
    let mut s_hi = [f32::NEG_INFINITY; 2];
    for i in 0..8 {
        let c = [
            if i & 1 == 0 { lo[0] } else { hi[0] },
            if i & 2 == 0 { lo[1] } else { hi[1] },
            if i & 4 == 0 { lo[2] } else { hi[2] },
        ];
        let p = view(c);
        s_lo = [s_lo[0].min(p[0]), s_lo[1].min(-p[1])];
        s_hi = [s_hi[0].max(p[0]), s_hi[1].max(-p[1])];
    }
    let span = [(s_hi[0] - s_lo[0]).max(1e-9), (s_hi[1] - s_lo[1]).max(1e-9)];
    let aspect = (span[0] / span[1]).clamp(0.5, 2.0);
    let (w, h) = if aspect >= 1.0 {
        (side, ((side as f32 / aspect) as u32).max(1))
    } else {
        (((side as f32 * aspect) as u32).max(1), side)
    };
    let (bw, bh) = (w * SS, h * SS);
    let margin = 0.06;
    let scale = ((bw as f32) / span[0]).min(bh as f32 / span[1]) * (1.0 - 2.0 * margin);
    let off = [
        (bw as f32 - span[0] * scale) / 2.0,
        (bh as f32 - span[1] * scale) / 2.0,
    ];
    let to_screen = |p: V3| -> V3 {
        [
            (p[0] - s_lo[0]) * scale + off[0],
            (-p[1] - s_lo[1]) * scale + off[1],
            p[2],
        ]
    };
    let light = norm([-0.4, 0.5, 0.75]);
    let mut depth = vec![f32::NEG_INFINITY; (bw * bh) as usize];
    let mut shade = vec![0u8; (bw * bh) as usize];
    let mut left = MAX_PIXELS;
    let step = mesh.len().div_ceil(MAX_DRAWN).max(1);
    mesh.each(step, |t| {
        let v = [view(t[0]), view(t[1]), view(t[2])];
        let n = norm(cross(sub(v[1], v[0]), sub(v[2], v[0])));
        if !n.iter().all(|c| c.is_finite()) {
            return;
        }
        // Two-sided: meshes often have flipped normals.
        let lit = dot(n, light).abs();
        let level = (70.0 + 185.0 * lit).clamp(1.0, 255.0) as u8;
        let p = [to_screen(v[0]), to_screen(v[1]), to_screen(v[2])];
        fill(&p, level, bw, bh, &mut depth, &mut shade, &mut left);
    });
    drop(depth);
    // Downsample: base color a cool steel blue, scaled by the light.
    let base = [150.0f32, 178.0, 210.0];
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let (mut sum, mut hits) = (0.0f32, 0u32);
            for dy in 0..SS {
                for dx in 0..SS {
                    let s = shade[((y * SS + dy) * bw + x * SS + dx) as usize];
                    if s > 0 {
                        sum += f32::from(s);
                        hits += 1;
                    }
                }
            }
            if hits == 0 {
                continue;
            }
            let l = sum / hits as f32 / 255.0;
            let o = ((y * w + x) * 4) as usize;
            for k in 0..3 {
                rgba[o + k] = (base[k] * l * 1.15).clamp(0.0, 255.0) as u8;
            }
            rgba[o + 3] = (255 * hits / (SS * SS)) as u8;
        }
    }
    Picture::Rgba {
        width: w,
        height: h,
        rgba,
    }
}

/// Fill one triangle into the buffers (bigger z is nearer), out of the `left` pixels to look at.
fn fill(
    p: &[V3; 3],
    level: u8,
    w: u32,
    h: u32,
    depth: &mut [f32],
    shade: &mut [u8],
    left: &mut u64,
) {
    let area =
        (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
    if area.abs() < 1e-12 || !area.is_finite() {
        return;
    }
    let min_x = p
        .iter()
        .map(|v| v[0])
        .fold(f32::INFINITY, f32::min)
        .floor()
        .max(0.0) as u32;
    let max_x = p
        .iter()
        .map(|v| v[0])
        .fold(f32::NEG_INFINITY, f32::max)
        .ceil()
        .min(w as f32 - 1.0);
    let min_y = p
        .iter()
        .map(|v| v[1])
        .fold(f32::INFINITY, f32::min)
        .floor()
        .max(0.0) as u32;
    let max_y = p
        .iter()
        .map(|v| v[1])
        .fold(f32::NEG_INFINITY, f32::max)
        .ceil()
        .min(h as f32 - 1.0);
    if max_x < 0.0 || max_y < 0.0 {
        return;
    }
    let (max_x, max_y) = (max_x as u32, max_y as u32);
    let pixels =
        u64::from(max_x.saturating_sub(min_x) + 1) * u64::from(max_y.saturating_sub(min_y) + 1);
    let Some(rest) = left.checked_sub(pixels) else {
        return;
    };
    *left = rest;
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let w0 = ((p[1][0] - px) * (p[2][1] - py) - (p[2][0] - px) * (p[1][1] - py)) / area;
            let w1 = ((p[2][0] - px) * (p[0][1] - py) - (p[0][0] - px) * (p[2][1] - py)) / area;
            let w2 = 1.0 - w0 - w1;
            if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                continue;
            }
            let z = w0 * p[0][2] + w1 * p[1][2] + w2 * p[2][2];
            let ix = (y * w + x) as usize;
            if z > depth[ix] {
                depth[ix] = z;
                shade[ix] = level;
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A unit cube (12 triangles) as binary STL.
    pub(crate) fn cube_binary() -> Vec<u8> {
        let v = |i: u8| -> V3 {
            [
                f32::from(i & 1),
                f32::from((i >> 1) & 1),
                f32::from((i >> 2) & 1),
            ]
        };
        // Outward-facing quads as corner indices.
        let quads: [[u8; 4]; 6] = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        let mut out = vec![0u8; 80];
        out.extend_from_slice(&12u32.to_le_bytes());
        for q in quads {
            for tri in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
                out.extend_from_slice(&[0; 12]);
                for i in tri {
                    for c in v(i) {
                        out.extend_from_slice(&c.to_le_bytes());
                    }
                }
                out.extend_from_slice(&[0; 2]);
            }
        }
        out
    }

    #[test]
    fn reads_and_draws_a_binary_cube() {
        let info = info(&cube_binary(), 200).unwrap();
        let facts: Vec<_> = info.facts.iter().map(|f| f.value.as_str()).collect();
        assert_eq!(facts, ["STL (binary)", "12", "1 × 1 × 1", "6", "1"]);
        let Some(Picture::Rgba {
            width,
            height,
            rgba,
        }) = info.picture
        else {
            panic!("no picture");
        };
        assert!(width <= 200 && height <= 200);
        let opaque = rgba.chunks_exact(4).filter(|p| p[3] == 255).count();
        // The cube covers a good part of the picture, and not all of it.
        let all = (width * height) as usize;
        assert!(opaque > all / 5 && opaque < all, "{opaque} of {all}");
    }

    #[test]
    fn reads_ascii() {
        let text = "solid t\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 2 0 0\nvertex 0 3 0\nendloop\nendfacet\nendsolid t\n";
        let mesh = parse(text.as_bytes()).unwrap();
        assert!(mesh.is_ascii());
        assert_eq!(mesh.len(), 1);
        let info = info(text.as_bytes(), 64).unwrap();
        assert_eq!(info.facts[2].value, "2 × 3 × 0");
        assert_eq!(info.facts[3].value, "3");
        // Flat: no volume row.
        assert_eq!(info.facts.len(), 4);
    }

    #[test]
    fn binary_that_starts_with_solid() {
        let mut bytes = cube_binary();
        bytes[..5].copy_from_slice(b"solid");
        assert!(!parse(&bytes).unwrap().is_ascii());
    }

    #[test]
    fn junk_is_not_stl() {
        assert!(info(b"hello", 64).is_none());
        assert!(info(&[0; 84], 64).is_none());
    }
}
