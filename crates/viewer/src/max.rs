//! 3ds Max scenes (`.max`): the meshes, boxes, balls and the like in them, each where its node
//! puts it, in the plain color of its material. What a plugin makes as the scene is opened (and
//! what modifiers do to an object) is not in the file, so it isn't shown either.
//!
//! The file's layout is not published. What is known of it here comes from `io_scene_max`, the
//! Blender importer by Sebastian Schrand, and from `Importer3D` by Jens M. Plonka it is based on
//! (GPL-2.0-or-later); no code of theirs is copied, but the numbers that name things are theirs.

use std::collections::HashMap;
use std::io::{Cursor, Read as _};
use std::path::Path;

use arke_formats::models::cfb::Cfb;

use crate::geo::{Body, P2, P3, Place, pushed};
use crate::scene::{Builder, Rgba, unit};
use crate::{Error, PLAIN, Scene};

/// The biggest stream read.
const MOST: u64 = 2 << 30;

/// A piece of a stream: what it is, and where its content is.
#[derive(Clone, Copy, Debug)]
struct Chunk {
    kind: u16,
    /// Holds other pieces
    holds: bool,
    from: usize,
    to: usize,
}

/// The pieces in `data` between two places.
fn pieces(data: &[u8], from: usize, to: usize) -> Vec<Chunk> {
    let mut out = Vec::new();
    let mut at = from;
    while at + 6 <= to {
        let kind = u16::from_le_bytes([data[at], data[at + 1]]);
        let size = i32::from_le_bytes([data[at + 2], data[at + 3], data[at + 4], data[at + 5]]);
        let (head, size, holds) = if size == 0 {
            let Some(b) = data.get(at + 6..at + 14) else {
                break;
            };
            let size = i64::from_le_bytes(std::array::from_fn(|i| b[i]));
            (14, (size & i64::MAX) as usize, size < 0)
        } else {
            (6, (size & i32::MAX) as usize, size < 0)
        };
        if size < head || at.saturating_add(size) > to {
            break;
        }
        out.push(Chunk {
            kind,
            holds,
            from: at + head,
            to: at + size,
        });
        at += size;
    }
    out
}

/// A scene read into its objects.
struct Max {
    data: Vec<u8>,
    objects: Vec<Chunk>,
    /// Of each class: its own number and that of the kind of thing it is
    classes: Vec<(u64, u32)>,
}

const POLY: u64 = 0x192F_6098_1BF8_338D;
const POLY_OBJECT: u64 = 0x5D21_369A;
const PLANE: u64 = 0x7756_6F65_081F_1DFC;
const CONE: u64 = 0xA86C_23DD;

pub(crate) fn read(path: &Path) -> Result<Scene, Error> {
    let bytes = std::fs::read(path)?;
    let len = bytes.len() as u64;
    let mut reader = Cursor::new(bytes);
    let bad = |what: &str| Error::Unreadable(format!("not a 3ds Max scene: {what}"));
    let mut cfb = Cfb::open(&mut reader, len).ok_or_else(|| bad("no compound file"))?;
    let mut stream = |name: &str| cfb.stream(name, MOST).map(unpacked);
    let classes = stream("ClassDirectory3")
        .or_else(|| stream("ClassDirectory"))
        .ok_or_else(|| bad("no classes"))?;
    let data = stream("Scene").ok_or_else(|| bad("no scene"))?;
    let root = pieces(&data, 0, data.len())
        .first()
        .copied()
        .ok_or_else(|| bad("an empty scene"))?;
    let classes = pieces(&classes, 0, classes.len())
        .into_iter()
        .map(|c| {
            let about = pieces(&classes, c.from, c.to)
                .into_iter()
                .find(|c| c.kind == 0x2060)
                .and_then(|c| classes.get(c.from..c.from + 16));
            about.map_or((0, 0), |b| {
                (
                    u64::from_le_bytes(std::array::from_fn(|i| b[4 + i])),
                    u32::from_le_bytes(std::array::from_fn(|i| b[12 + i])),
                )
            })
        })
        .collect();
    let max = Max {
        objects: pieces(&data, root.from, root.to),
        data,
        classes,
    };
    let mut out = Builder::default();
    let mut places: HashMap<usize, Place> = HashMap::new();
    let mut unseen = 0_u64;
    for (i, node) in max.objects.iter().enumerate() {
        if max.class(*node) != (1, 1) {
            continue;
        }
        let ties = max.ties(*node);
        let Some(object) = ties.get(&1).copied() else {
            continue;
        };
        let bodies = max.bodies(object, 0);
        if bodies.is_empty() {
            if max
                .objects
                .get(object)
                .is_some_and(|o| max.class(*o).1 == 0x10)
            {
                unseen += 1;
            }
            continue;
        }
        let place = max.offset(*node).within(&max.place(i, &mut places, 0));
        let colors = ties.get(&3).map_or_else(Vec::new, |m| max.colors(*m, 0));
        for (body, ids) in bodies {
            let body = body.placed(&place);
            let base = out.verts.len() as u32;
            out.verts.extend(&body.points);
            for (k, t) in body.tris.iter().enumerate() {
                if out.tris.len() >= crate::scene::MAX_TRIANGLES {
                    out.cut = true;
                    break;
                }
                let id = ids.get(k).copied().unwrap_or(0) as usize;
                let color = if colors.is_empty() {
                    PLAIN
                } else {
                    colors[id % colors.len()].unwrap_or(PLAIN)
                };
                out.tris.push(t.map(|i| i + base));
                out.colors.push(color);
            }
        }
    }
    if unseen > 0 {
        out.fact("unseen_objects", crate::grouped(unseen));
    }
    crate::mesh::finish(out, true)
}

/// Streams of newer files are packed.
fn unpacked(data: Vec<u8>) -> Vec<u8> {
    if data.starts_with(&[0x1F, 0x8B]) {
        let mut out = Vec::new();
        let ok = flate2::read::MultiGzDecoder::new(&data[..])
            .take(MOST)
            .read_to_end(&mut out);
        if ok.is_ok() || !out.is_empty() {
            return out;
        }
    }
    data
}

impl Max {
    fn inside(&self, c: Chunk) -> Vec<Chunk> {
        if c.holds {
            pieces(&self.data, c.from, c.to)
        } else {
            Vec::new()
        }
    }

    fn first(&self, c: Chunk, kind: u16) -> Option<Chunk> {
        self.inside(c).into_iter().find(|c| c.kind == kind)
    }

    fn bytes(&self, c: Chunk) -> &[u8] {
        &self.data[c.from..c.to]
    }

    fn words(&self, c: Chunk) -> Vec<u32> {
        words(self.bytes(c))
    }

    fn floats(&self, c: Chunk) -> Vec<f64> {
        self.words(c)
            .into_iter()
            .map(|w| f64::from(f32::from_bits(w)))
            .collect()
    }

    /// An object's class, and the kind of thing that is.
    fn class(&self, c: Chunk) -> (u64, u32) {
        self.classes
            .get(usize::from(c.kind))
            .copied()
            .unwrap_or_default()
    }

    /// The objects one refers to, by the place each has in its list.
    fn ties(&self, c: Chunk) -> HashMap<usize, usize> {
        let mut out = HashMap::new();
        let inside = self.inside(c);
        if let Some(list) = inside.iter().find(|c| c.kind == 0x2034) {
            out.extend(
                self.words(*list)
                    .into_iter()
                    .enumerate()
                    .map(|(i, to)| (i, to as usize)),
            );
        } else if let Some(list) = inside.iter().find(|c| c.kind == 0x2035) {
            let words = self.words(*list);
            for pair in words.get(1..).unwrap_or_default().as_chunks::<2>().0 {
                out.insert(pair[0] as usize, pair[1] as usize);
            }
        }
        out.retain(|_, to| *to < self.objects.len());
        out
    }

    fn tie(&self, c: Chunk, i: usize) -> Option<Chunk> {
        self.objects.get(*self.ties(c).get(&i)?).copied()
    }

    // ───────────────────────── Places ─────────────────────────

    /// Where a node's object sits on the node.
    fn offset(&self, node: Chunk) -> Place {
        let three = |kind: u16| {
            let v = self.floats(self.first(node, kind)?);
            Some([*v.first()?, *v.get(1)?, *v.get(2)?])
        };
        let turn = self.first(node, 0x96B).map(|c| self.floats(c));
        place_of(
            three(0x96A).unwrap_or_default(),
            turn.and_then(|q| quaternion(&q)).unwrap_or(Place::HERE),
            three(0x96C).unwrap_or([1.; 3]),
        )
    }

    fn place(&self, i: usize, known: &mut HashMap<usize, Place>, deep: u16) -> Place {
        if let Some(place) = known.get(&i) {
            return *place;
        }
        let node = self.objects[i];
        let own = self.tie(node, 0).map_or(Place::HERE, |c| self.control(c));
        let above = self
            .first(node, 0x960)
            .and_then(|c| self.words(c).first().copied())
            .map(|p| p as usize)
            .filter(|p| {
                *p != i && deep < 500 && self.objects.get(*p).is_some_and(|c| self.class(*c).0 == 1)
            });
        let place = match above {
            Some(p) => own.within(&self.place(p, known, deep + 1)),
            None => own,
        };
        known.insert(i, place);
        place
    }

    /// What a transform's three controllers say: position, rotation, scale.
    fn control(&self, c: Chunk) -> Place {
        if self.class(c).0 != 0x2005 {
            return Place::HERE;
        }
        let part = |i: usize| self.tie(c, i);
        place_of(
            part(0)
                .and_then(|c| self.position(c, 0))
                .unwrap_or_default(),
            part(1)
                .and_then(|c| self.rotation(c, 0))
                .unwrap_or(Place::HERE),
            part(2).and_then(|c| self.scale(c, 0)).unwrap_or([1.; 3]),
        )
    }

    /// The value of a controller of one number.
    fn value(&self, c: Chunk, deep: u8) -> Option<f64> {
        if let Some(own) = self.first(c, 0x2501) {
            return self.floats(own).first().copied();
        }
        if let Some(key) = self.first(c, 0x7127)
            && let Some(own) = self.first(key, 0x2501)
        {
            return self.floats(own).first().copied();
        }
        (deep < 6).then(|| self.value(self.tie(c, 0)?, deep + 1))?
    }

    fn three_values(&self, c: Chunk, other: f64) -> P3 {
        std::array::from_fn(|i| {
            self.tie(c, i)
                .and_then(|c| self.value(c, 0))
                .unwrap_or(other)
        })
    }

    fn three(&self, c: Chunk, kinds: &[u16]) -> Option<P3> {
        let own = kinds.iter().find_map(|k| self.first(c, *k))?;
        let v = self.floats(own);
        Some([*v.first()?, *v.get(1)?, *v.get(2)?])
    }

    fn position(&self, c: Chunk, deep: u8) -> Option<P3> {
        match self.class(c).0 {
            0xFFEE_238A_118F_7E02 => Some(self.three_values(c, 0.)),
            0x4B4B_1002 if deep < 6 => self.position(self.tie(c, 0)?, deep + 1),
            _ => self.three(c, &[0x2503]),
        }
    }

    fn rotation(&self, c: Chunk, deep: u8) -> Option<Place> {
        match self.class(c).0 {
            0x2012 => {
                let [x, y, z] = self.three_values(c, 0.).map(f64::sin_cos);
                let turn = |rows| Place {
                    rows,
                    ..Place::HERE
                };
                let about_x = turn([[1., 0., 0.], [0., x.1, -x.0], [0., x.0, x.1]]);
                let about_y = turn([[y.1, 0., y.0], [0., 1., 0.], [-y.0, 0., y.1]]);
                let about_z = turn([[z.1, -z.0, 0.], [z.0, z.1, 0.], [0., 0., 1.]]);
                Some(about_x.within(&about_y).within(&about_z))
            }
            0x3A90_4167_3138_1913 | 0x4B4B_1003 if deep < 6 => {
                self.rotation(self.tie(c, 0)?, deep + 1)
            }
            _ => quaternion(&self.floats(self.first(c, 0x2504)?)),
        }
    }

    fn scale(&self, c: Chunk, deep: u8) -> Option<P3> {
        match self.class(c).0 {
            0xFEEE_238B_118F_7C01 => Some(self.three_values(c, 1.)),
            0x4B4B_1002 | 0x4B4B_1004 if deep < 6 => self.scale(self.tie(c, 0)?, deep + 1),
            _ => self.three(c, &[0x2501, 0x2505]),
        }
    }

    // ───────────────────────── Shapes ─────────────────────────

    /// The bodies of an object, with the number of the material each triangle has.
    fn bodies(&self, i: usize, deep: u8) -> Vec<(Body, Vec<u16>)> {
        let Some(c) = self.objects.get(i).copied().filter(|_| deep < 12) else {
            return Vec::new();
        };
        let class = self.class(c).0;
        // An object with modifiers: the object under them.
        if matches!(class, 0x2032 | 0x2033) {
            let ties = self.ties(c);
            let last = ties.keys().max().and_then(|k| ties.get(k)).copied();
            return last.map_or_else(Vec::new, |i| self.bodies(i, deep + 1));
        }
        if let Some(mesh) = self.first(c, 0x08FE) {
            let made = if matches!(class, POLY | POLY_OBJECT) {
                self.poly(mesh)
            } else {
                self.mesh(mesh).or_else(|| self.poly(mesh))
            };
            if let Some(made) = made {
                return vec![made];
            }
        }
        self.solid(c, class)
            .map_or_else(Vec::new, |b| vec![(b, Vec::new())])
    }

    fn mesh(&self, c: Chunk) -> Option<(Body, Vec<u16>)> {
        let inside = self.inside(c);
        let get = |kind: u16| inside.iter().find(|c| c.kind == kind).copied();
        let points = self.floats(get(0x0914)?);
        let points: Vec<P3> = points.get(1..)?.as_chunks::<3>().0.to_vec();
        let faces = self.bytes(get(0x0912)?).get(4..)?;
        let mut body = Body::default();
        let mut ids = Vec::new();
        for face in faces.as_chunks::<20>().0 {
            let w = words(&face[..12]);
            if w.iter().all(|i| (*i as usize) < points.len()) {
                body.tris.push([w[0], w[1], w[2]]);
                ids.push(u16::from_le_bytes([face[18], face[19]]));
            }
        }
        body.points = points;
        (!body.tris.is_empty()).then_some((body, ids))
    }

    fn poly(&self, c: Chunk) -> Option<(Body, Vec<u16>)> {
        let mut points: Vec<P3> = Vec::new();
        let mut faces: Vec<(Vec<u32>, u16)> = Vec::new();
        let mut plain: Vec<(Vec<u32>, u16)> = Vec::new();
        for part in self.inside(c) {
            match part.kind {
                0x0100 if !part.holds => {
                    let data = self.floats(part);
                    points = data
                        .get(1..)?
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|p| [p[1], p[2], p[3]])
                        .collect();
                }
                0x011A => faces = marked_faces(self.bytes(part)),
                0x0118 => {
                    if let Some(list) = self.first(part, 0x0110) {
                        let list = self.words(list);
                        let n = *list.first()? as usize;
                        let id = self.first(part, 0x0130).map_or(0, |c| {
                            let b = self.bytes(c);
                            b.get(..2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
                        });
                        plain.push((list.get(1..=n)?.to_vec(), id));
                    }
                }
                0x0310 if faces.is_empty() => {
                    let words = self.words(part);
                    let mut at = 0;
                    while let Some(n) = words.get(at) {
                        let n = *n as usize;
                        let Some(ring) = words.get(at + 1..at + 1 + n) else {
                            break;
                        };
                        plain.push((ring.to_vec(), 0));
                        at += 1 + n;
                    }
                }
                _ => {}
            }
        }
        if faces.is_empty() {
            faces = plain;
        }
        let mut body = Body {
            points: points.clone(),
            tris: Vec::new(),
        };
        let mut ids = Vec::new();
        for (ring, id) in faces {
            if ring.len() < 3 || ring.iter().any(|i| *i as usize >= points.len()) {
                continue;
            }
            if ring.len() == 3 {
                body.tris.push([ring[0], ring[1], ring[2]]);
                ids.push(id);
                continue;
            }
            let mut face = Body::default();
            face.face(&[ring.iter().map(|i| points[*i as usize]).collect()]);
            for t in face.tris {
                body.tris.push(t.map(|i| ring[i as usize]));
                ids.push(id);
            }
        }
        (!body.tris.is_empty()).then_some((body, ids))
    }

    /// The sizes of a plain body, in the order its panel has them.
    fn sizes(&self, c: Chunk) -> Option<Vec<f64>> {
        let block = self.tie(c, 0)?;
        let parts = self.inside(block);
        let float = |b: &[u8]| {
            let n = b.len().checked_sub(4)?;
            Some(f64::from(f32::from_le_bytes(std::array::from_fn(|i| {
                b[n + i]
            }))))
        };
        let mut out = Vec::new();
        for part in parts.iter().skip(1) {
            // Older files hold each number in a piece of its own.
            let v = if part.holds {
                self.first(*part, 0x100).and_then(|c| float(self.bytes(c)))
            } else if part.to - part.from > 11 {
                float(self.bytes(*part))
            } else {
                None
            };
            if let Some(v) = v.filter(|v| v.is_finite()) {
                out.push(v);
            }
        }
        Some(out)
    }

    fn solid(&self, c: Chunk, class: u64) -> Option<Body> {
        if !matches!(class, 0x10 | 0x11 | 0x12 | 0x20 | CONE | PLANE) {
            return None;
        }
        let v = self.sizes(c)?;
        let get = |i: usize| v.get(i).copied().filter(|v| v.abs() < 1e9);
        let round = |r: f64| -> Vec<P2> {
            (0..32)
                .map(|i| {
                    let (sin, cos) = (f64::from(i) * std::f64::consts::PI / 16.).sin_cos();
                    [r * cos, r * sin]
                })
                .collect()
        };
        let square = |l: f64, w: f64| {
            let (x, y) = (w / 2., l / 2.);
            vec![[-x, -y], [x, -y], [x, y], [-x, y]]
        };
        Some(match class {
            0x10 => pushed(&[square(get(0)?, get(1)?)], [0., 0., get(2)?]),
            0x12 => pushed(&[round(get(0)?.abs())], [0., 0., get(1)?]),
            PLANE => {
                let mut body = Body::default();
                body.face(&[square(get(0)?, get(1)?)
                    .iter()
                    .map(|p| [p[0], p[1], 0.])
                    .collect()]);
                body
            }
            CONE => {
                let rings = [(get(0)?, 0.), (get(1)?, get(2)?)];
                lathe(&[(0., 0.), rings[0], rings[1], (0., get(2)?)])
            }
            0x11 => {
                let r = get(0)?;
                let line: Vec<(f64, f64)> = (0..=16)
                    .map(|i| {
                        let (sin, cos) = (f64::from(i - 8) * std::f64::consts::PI / 16.).sin_cos();
                        (r * cos, r * sin)
                    })
                    .collect();
                lathe(&line)
            }
            _ => {
                let (big, small) = (get(0)?, get(1)?);
                let line: Vec<(f64, f64)> = (0..=16)
                    .map(|i| {
                        let (sin, cos) = (f64::from(i) * std::f64::consts::PI / 8.).sin_cos();
                        (big + small * cos, small * sin)
                    })
                    .collect();
                lathe(&line)
            }
        })
    }

    // ───────────────────────── Colors ─────────────────────────

    /// A material's color, or those of the materials it is made of.
    fn colors(&self, i: usize, deep: u8) -> Vec<Option<Rgba>> {
        let Some(c) = self.objects.get(i).copied().filter(|_| deep < 5) else {
            return Vec::new();
        };
        let class = self.class(c).0;
        if class == 0x0200 {
            let ties = self.ties(c);
            let mut keys: Vec<usize> = ties.keys().copied().collect();
            keys.sort_unstable();
            return keys
                .into_iter()
                .filter(|k| self.class(self.objects[ties[k]]).1 == 0xC00)
                .map(|k| self.colors(ties[&k], deep + 1).into_iter().flatten().next())
                .collect();
        }
        vec![self.color(c, class)]
    }

    fn color(&self, c: Chunk, class: u64) -> Option<Rgba> {
        let tie = |i: usize| self.tie(c, i);
        match class {
            0x0002 => self.property(self.tie(tie(2)?, 0)?, 1, 12),
            0x0006 => {
                let parts = self.inside(tie(0)?);
                self.rgb(&self.floats(self.first(*parts.get(3)?, 0x102)?))
            }
            // V-Ray, and the renderers' own physical ones.
            0x7034_695C_37BF_3F2F => self.property(tie(1)?, 1, 12),
            0xDEAD_C001_3D6B_1CEC => self.property(tie(0)?, 2, 16),
            0x4A16_3654_70B0_5735 => self.property(tie(0)?, 0x1A, 16),
            0x4489_31DD_70BE_6506 => {
                let parts = self.inside(tie(0)?);
                let data = self.bytes(*parts.get(3)?);
                self.rgb(&floats(data.get(data.len().checked_sub(12)?..)?))
            }
            0x8717_5172_0691_2AB8 => {
                let parts = self.inside(tie(0)?);
                let data = self.bytes(*parts.get(0x52)?);
                self.rgb(&floats(data.get(data.len().checked_sub(12)?..)?))
            }
            _ => None,
        }
    }

    /// A color among an object's numbered values, `back` bytes from its end.
    fn property(&self, c: Chunk, number: u16, back: usize) -> Option<Rgba> {
        let part = self.inside(c).into_iter().find(|p| {
            let b = self.bytes(*p);
            !p.holds && b.len() > 5 && u16::from_le_bytes([b[0], b[1]]) == number
        })?;
        let data = self.bytes(part);
        self.rgb(&floats(data.get(data.len().checked_sub(back)?..)?))
    }

    #[expect(clippy::unused_self, reason = "reads as the others do")]
    fn rgb(&self, c: &[f64]) -> Option<Rgba> {
        let c: [f64; 3] = c.get(..3)?.try_into().ok()?;
        if !c.iter().all(|v| (-0.01..=1.01).contains(v)) {
            return None;
        }
        let c = c.map(|v| (v.clamp(0., 1.).powf(1. / 2.2) * 255.) as u8);
        // Black, as where a picture gives the color: a surface that can be seen instead.
        Some(if c.iter().all(|v| *v < 30) {
            PLAIN
        } else {
            [c[0], c[1], c[2], 255]
        })
    }
}

fn words(data: &[u8]) -> Vec<u32> {
    data.as_chunks::<4>()
        .0
        .iter()
        .map(|b| u32::from_le_bytes(*b))
        .collect()
}

fn floats(data: &[u8]) -> Vec<f64> {
    words(data)
        .into_iter()
        .map(|w| f64::from(f32::from_bits(w)))
        .collect()
}

/// Faces of any number of corners, each with marks that say what else follows it.
fn marked_faces(data: &[u8]) -> Vec<(Vec<u32>, u16)> {
    let mut out = Vec::new();
    let mut at = 4;
    let word = |at: usize| {
        data.get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let short = |at: usize| {
        data.get(at..at + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
    };
    while let Some(n) = word(at) {
        let n = n as usize;
        at += 4;
        let Some(list) = data.get(at..at.saturating_add(n.saturating_mul(4))) else {
            break;
        };
        let ring = words(list);
        at += n * 4;
        let Some(marks) = short(at) else { break };
        at += 2;
        let mut id = 0;
        if marks & 0x01 != 0 {
            at += 4;
        }
        if marks & 0x08 != 0 {
            id = short(at).unwrap_or(0);
            at += 2;
        }
        if marks & 0x10 != 0 {
            at += 4;
        }
        if marks & 0x20 != 0 {
            at += n.saturating_sub(3) * 8;
        }
        out.push((ring, id));
    }
    out
}

/// Turned by a quaternion. 3ds Max turns the other way round than the formula does.
fn quaternion(q: &[f64]) -> Option<Place> {
    let [x, y, z, w]: [f64; 4] = q.get(..4)?.try_into().ok()?;
    let length = (x * x + y * y + z * z + w * w).sqrt();
    if length < 1e-9 || !length.is_finite() {
        return None;
    }
    let [x, y, z, w] = [-x, -y, -z, w].map(|c| c / length);
    Some(Place {
        rows: [
            [
                1. - 2. * (y * y + z * z),
                2. * (x * y - z * w),
                2. * (x * z + y * w),
            ],
            [
                2. * (x * y + z * w),
                1. - 2. * (x * x + z * z),
                2. * (y * z - x * w),
            ],
            [
                2. * (x * z - y * w),
                2. * (y * z + x * w),
                1. - 2. * (x * x + y * y),
            ],
        ],
        to: [0.; 3],
    })
}

fn place_of(to: P3, turn: Place, scale: P3) -> Place {
    let axis = |k: usize| turn.axis(k).map(|c| c * scale[k]);
    Place::of([axis(0), axis(1), axis(2)], to)
}

/// A line of (distance from the axis, height) turned around the upright axis.
fn lathe(line: &[(f64, f64)]) -> Body {
    let n = 32_u32;
    let mut body = Body::default();
    for (r, z) in line {
        for i in 0..n {
            let (sin, cos) = (f64::from(i) * std::f64::consts::TAU / f64::from(n)).sin_cos();
            body.points.push([r * cos, r * sin, *z]);
        }
    }
    for k in 0..line.len() as u32 - 1 {
        for i in 0..n {
            let (a, b) = (k * n + i, k * n + (i + 1) % n);
            for t in [[a, b, b + n], [a, b + n, a + n]] {
                let p = t.map(|i| body.points[i as usize]);
                let side = |i: usize| std::array::from_fn(|k| p[i][k] - p[0][k]);
                if unit(crate::scene::cross(side(1), side(2))).is_some() {
                    body.tris.push(t);
                }
            }
        }
    }
    body
}
