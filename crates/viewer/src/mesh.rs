//! Files that hold triangles or faces already: FBX and OBJ (read by `ufbx`), glTF and COLLADA
//! (by `acadrust`), and STL, PLY, OFF, 3DS, 3MF and AMF, read here.

use std::collections::HashMap;
use std::io::Read as _;
use std::path::Path;

use quick_xml::events::{BytesStart, Event};

use crate::scene::{Builder, MAX_TRIANGLES, Rgba};
use crate::{Error, PLAIN, Scene};

fn broken(what: &str) -> Error {
    Error::Unreadable(format!("not a whole {what} file"))
}

/// The scene of a mesh file: its facts are its counts and its size.
pub(crate) fn finish(mut out: Builder, edges: bool) -> Result<Scene, Error> {
    if out.is_empty() {
        return Err(Error::Nothing);
    }
    out.edges = edges;
    let triangles = out.tris.len() as u64;
    let mut scene = out.finish();
    if triangles > 0 {
        let mut facts = vec![("triangles".to_owned(), crate::grouped(triangles))];
        if let Some([w, d, h]) = scene.size() {
            let [w, d, h] = [w, d, h].map(crate::number);
            facts.push(("size".to_owned(), format!("{w} × {d} × {h}")));
        }
        facts.append(&mut scene.facts);
        scene.facts = facts;
    }
    Ok(scene)
}

const fn byte(c: f64) -> u8 {
    (c.clamp(0., 1.) * 255. + 0.5) as u8
}

/// A material's color: linear light, as files for games and films keep it, to the screen's.
fn screen(c: [f64; 4]) -> Rgba {
    let curve = |v: f64| byte(v.clamp(0., 1.).powf(1. / 2.2));
    [curve(c[0]), curve(c[1]), curve(c[2]), byte(c[3])]
}

// ───────────────────────── FBX, OBJ ─────────────────────────

pub(crate) fn fbx(path: &Path) -> Result<Scene, Error> {
    let bytes = std::fs::read(path)?;
    let name = path.to_string_lossy();
    let obj = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("obj"));
    let opts = ufbx::LoadOpts {
        target_axes: ufbx::CoordinateAxes::right_handed_z_up(),
        // What such a file leaves open: most programs write them with y up.
        obj_axes: ufbx::CoordinateAxes::right_handed_y_up(),
        filename: ufbx::StringOpt::Ref(&name),
        ignore_animation: false,
        evaluate_skinning: true,
        load_external_files: true,
        ignore_missing_external_files: true,
        generate_missing_normals: true,
        obj_search_mtl_by_filename: true,
        allow_missing_vertex_position: true,
        ..Default::default()
    };
    let scene = ufbx::load_memory(&bytes, opts)
        .map_err(|e| Error::Unreadable(format!("{}", e.description)))?;
    let mut out = Builder::default();
    let mut corners = Vec::new();
    for node in &scene.nodes {
        let Some(mesh) = &node.mesh else { continue };
        if !node.visible {
            continue;
        }
        let place = &node.geometry_to_world;
        let turn = ufbx::matrix_for_normals(place);
        let colors: Vec<Rgba> = mesh
            .materials
            .iter()
            .map(|m| {
                let map = |m: &ufbx::MaterialMap| {
                    (m.has_value || m.texture.is_some()).then_some(m.value_vec4)
                };
                let c = map(&m.pbr.base_color).or_else(|| map(&m.fbx.diffuse_color));
                // A picture colors it, and the pictures aren't read: a light ground then.
                let textured =
                    m.pbr.base_color.texture.is_some() || m.fbx.diffuse_color.texture.is_some();
                let see = if m.pbr.opacity.has_value && m.pbr.opacity.texture.is_none() {
                    m.pbr.opacity.value_vec4.x.clamp(0.15, 1.)
                } else {
                    1.
                };
                match c {
                    Some(c) if !textured || c.x + c.y + c.z > 0.6 => {
                        if obj {
                            [byte(c.x), byte(c.y), byte(c.z), byte(see)]
                        } else {
                            screen([c.x, c.y, c.z, see])
                        }
                    }
                    _ => PLAIN,
                }
            })
            .map(not_black)
            .collect();
        corners.resize(mesh.max_face_triangles * 3, 0);
        let (positions, normals) = if mesh.skinned_is_local {
            (&mesh.skinned_position, &mesh.skinned_normal)
        } else {
            (&mesh.vertex_position, &mesh.vertex_normal)
        };
        let world = !mesh.skinned_is_local && mesh.skinned_position.exists;
        let (positions, normals) = if world {
            (&mesh.skinned_position, &mesh.skinned_normal)
        } else {
            (positions, normals)
        };
        for (i, face) in mesh.faces.iter().enumerate() {
            let count = ufbx::triangulate_face(&mut corners, mesh, *face) as usize;
            let color = mesh
                .face_material
                .get(i)
                .and_then(|m| colors.get(*m as usize))
                .copied()
                .unwrap_or(PLAIN);
            for t in corners[..count * 3].as_chunks::<3>().0 {
                if out.tris.len() >= MAX_TRIANGLES {
                    out.cut = true;
                    break;
                }
                let points = t.map(|k| {
                    let p = positions[k as usize];
                    let p = if world {
                        p
                    } else {
                        ufbx::transform_position(place, p)
                    };
                    [p.x, p.y, p.z]
                });
                for k in t {
                    let n = if normals.exists {
                        normals[*k as usize]
                    } else {
                        ufbx::Vec3 {
                            x: 0.,
                            y: 0.,
                            z: 1.,
                        }
                    };
                    let n = if world {
                        n
                    } else {
                        ufbx::transform_direction(&turn, n)
                    };
                    let length = (n.x * n.x + n.y * n.y + n.z * n.z).sqrt().max(1e-30);
                    out.normals
                        .push([n.x / length, n.y / length, n.z / length].map(|c| c as f32));
                }
                out.tri(points, color);
            }
        }
    }
    let program = scene.metadata.creator.to_string();
    if !program.trim().is_empty() && !obj {
        out.fact("application", program.trim());
    }
    finish(out, false)
}

/// A surface in pure black shows no shape.
const fn not_black(c: Rgba) -> Rgba {
    if c[0] < 28 && c[1] < 28 && c[2] < 28 {
        [58, 61, 66, c[3]]
    } else {
        c
    }
}

// ───────────────────────── glTF, COLLADA ─────────────────────────

pub(crate) fn interchange(path: &Path) -> Result<Scene, Error> {
    use acadrust::io::interchange::{self, ReadOptions, UpAxis};
    let read = interchange::read_file(path, &ReadOptions::default())
        .map_err(|e| Error::Unreadable(e.to_string()))?;
    let units = read.metres_per_unit;
    let read = read.converted(units, UpAxis::Z);
    let mut out = Builder::default();
    for (node, m) in read.instances() {
        let Some(mesh) = read.nodes[node].mesh.and_then(|i| read.meshes.get(i)) else {
            continue;
        };
        // Column by column, as glTF keeps them.
        let at = |p: [f64; 3], w: f64| -> [f64; 3] {
            std::array::from_fn(|i| m[i] * p[0] + m[4 + i] * p[1] + m[8 + i] * p[2] + m[12 + i] * w)
        };
        let base = out.verts.len();
        let smooth = mesh.normals.len() == mesh.positions.len() && out.normals.len() == base;
        if smooth {
            out.normals.extend(mesh.normals.iter().map(|n| {
                let n = at(n.map(f64::from), 0.);
                crate::scene::unit(n)
                    .unwrap_or([0., 0., 1.])
                    .map(|c| c as f32)
            }));
        }
        let mut first = true;
        for group in &mesh.groups {
            let color = group
                .material
                .and_then(|i| read.materials.get(i))
                .map_or(PLAIN, |m| not_black(screen(m.base_color.map(f64::from))));
            if first {
                out.mesh(
                    mesh.positions.iter().map(|p| at(*p, 1.)),
                    group.triangles.iter().copied(),
                    color,
                );
                first = false;
                continue;
            }
            let Ok(base) = u32::try_from(base) else { break };
            for t in &group.triangles {
                if t.iter().all(|i| (*i as usize) < mesh.positions.len())
                    && out.tris.len() < MAX_TRIANGLES
                {
                    out.tris.push(t.map(|i| i + base));
                    out.colors.push(color);
                }
            }
        }
    }
    finish(out, false)
}

// ───────────────────────── STL ─────────────────────────

pub(crate) fn stl(path: &Path) -> Result<Scene, Error> {
    let bytes = std::fs::read(path)?;
    let mut out = Builder::default();
    let count = bytes
        .get(80..84)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    // A text file also starts with "solid", and so do some binary ones: the size tells.
    let binary = count.is_some_and(|n| 84 + n * 50 <= bytes.len() && n > 0)
        && !(bytes.starts_with(b"solid") && has(&bytes[..bytes.len().min(2000)], b"facet"));
    if binary {
        for t in bytes[84..].chunks_exact(50).take(count.unwrap_or(0)) {
            let number =
                |at: usize| f64::from(f32::from_le_bytes([t[at], t[at + 1], t[at + 2], t[at + 3]]));
            let corner = |i: usize| std::array::from_fn(|k| number(12 + i * 12 + k * 4));
            out.tri([corner(0), corner(1), corner(2)], PLAIN);
        }
    } else {
        let text = String::from_utf8_lossy(&bytes);
        let mut corners = Vec::with_capacity(3);
        for line in text.lines() {
            let mut words = line.split_ascii_whitespace();
            if words
                .next()
                .is_some_and(|w| w.eq_ignore_ascii_case("vertex"))
            {
                corners.push(three(&mut words).ok_or_else(|| broken("STL"))?);
                if let [a, b, c] = corners[..] {
                    out.tri([a, b, c], PLAIN);
                    corners.clear();
                }
            }
        }
    }
    finish(out, true)
}

fn has(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn three<'a>(words: &mut impl Iterator<Item = &'a str>) -> Option<[f64; 3]> {
    let mut next = || words.next()?.parse::<f64>().ok();
    Some([next()?, next()?, next()?])
}

// ───────────────────────── PLY ─────────────────────────

#[derive(Clone, Copy, PartialEq)]
enum Coding {
    Text,
    Little,
    Big,
}

/// The size and kind of a PLY number.
fn ply_type(name: &str) -> Option<(usize, char)> {
    Some(match name {
        "char" | "int8" => (1, 'i'),
        "uchar" | "uint8" => (1, 'u'),
        "short" | "int16" => (2, 'i'),
        "ushort" | "uint16" => (2, 'u'),
        "int" | "int32" => (4, 'i'),
        "uint" | "uint32" => (4, 'u'),
        "float" | "float32" => (4, 'f'),
        "double" | "float64" => (8, 'f'),
        _ => return None,
    })
}

struct Property {
    name: String,
    kind: (usize, char),
    /// The type of a list's length
    list: Option<(usize, char)>,
}

/// Numbers out of a PLY file's body, in its own coding.
struct Numbers<'a> {
    bytes: &'a [u8],
    at: usize,
    coding: Coding,
}

impl Numbers<'_> {
    fn next(&mut self, (size, kind): (usize, char)) -> Option<f64> {
        if self.coding == Coding::Text {
            while self.bytes.get(self.at)?.is_ascii_whitespace() {
                self.at += 1;
            }
            let from = self.at;
            while self
                .bytes
                .get(self.at)
                .is_some_and(|b| !b.is_ascii_whitespace())
            {
                self.at += 1;
            }
            return std::str::from_utf8(&self.bytes[from..self.at])
                .ok()?
                .parse()
                .ok();
        }
        let raw = self.bytes.get(self.at..self.at + size)?;
        self.at += size;
        let mut b = [0_u8; 8];
        for (i, v) in raw.iter().enumerate() {
            b[if self.coding == Coding::Big {
                size - 1 - i
            } else {
                i
            }] = *v;
        }
        let whole = u64::from_le_bytes(b);
        Some(match (size, kind) {
            (4, 'f') => f64::from(f32::from_bits(whole as u32)),
            (8, 'f') => f64::from_bits(whole),
            (1, 'i') => f64::from(whole as u8 as i8),
            (2, 'i') => f64::from(whole as u16 as i16),
            (4, 'i') => f64::from(whole as u32 as i32),
            _ => whole as f64,
        })
    }
}

pub(crate) fn ply(path: &Path) -> Result<Scene, Error> {
    let bytes = std::fs::read(path)?;
    let bad = || broken("PLY");
    let end = bytes
        .windows(10)
        .take(100_000)
        .position(|w| w == b"end_header")
        .ok_or_else(bad)?;
    let body = end
        + 10
        + bytes[end + 10..]
            .iter()
            .position(|b| *b == b'\n')
            .ok_or_else(bad)?
        + 1;
    let header = String::from_utf8_lossy(&bytes[..end]);
    let mut coding = Coding::Text;
    let mut elements: Vec<(String, usize, Vec<Property>)> = Vec::new();
    for line in header.lines() {
        let words: Vec<&str> = line.split_ascii_whitespace().collect();
        match words[..] {
            ["format", kind, ..] => {
                coding = match kind {
                    "binary_little_endian" => Coding::Little,
                    "binary_big_endian" => Coding::Big,
                    _ => Coding::Text,
                };
            }
            ["element", name, n] => {
                elements.push((name.to_owned(), n.parse().map_err(|_| bad())?, Vec::new()));
            }
            ["property", "list", length, kind, name] => {
                let property = Property {
                    name: name.to_owned(),
                    kind: ply_type(kind).ok_or_else(bad)?,
                    list: Some(ply_type(length).ok_or_else(bad)?),
                };
                elements.last_mut().ok_or_else(bad)?.2.push(property);
            }
            ["property", kind, name] => {
                let property = Property {
                    name: name.to_owned(),
                    kind: ply_type(kind).ok_or_else(bad)?,
                    list: None,
                };
                elements.last_mut().ok_or_else(bad)?.2.push(property);
            }
            _ => {}
        }
    }
    let mut from = Numbers {
        bytes: &bytes,
        at: body,
        coding,
    };
    let mut out = Builder::default();
    let mut tints: Vec<Rgba> = Vec::new();
    let mut ring = Vec::new();
    for (name, count, properties) in &elements {
        for _ in 0..*count {
            let mut point = [0.; 3];
            let mut tint = None::<Rgba>;
            for p in properties {
                if let Some(length) = p.list {
                    let n = from.next(length).ok_or_else(bad)? as usize;
                    ring.clear();
                    for _ in 0..n {
                        ring.push(from.next(p.kind).ok_or_else(bad)? as u32);
                    }
                    if name == "face"
                        && matches!(p.name.as_str(), "vertex_indices" | "vertex_index")
                    {
                        fan(&mut out, &ring, &tints);
                    }
                    continue;
                }
                let v = from.next(p.kind).ok_or_else(bad)?;
                let channel = if p.kind.1 == 'f' { byte(v) } else { v as u8 };
                match p.name.as_str() {
                    "x" => point[0] = v,
                    "y" => point[1] = v,
                    "z" => point[2] = v,
                    "red" | "diffuse_red" => tint.get_or_insert([0, 0, 0, 255])[0] = channel,
                    "green" | "diffuse_green" => tint.get_or_insert([0, 0, 0, 255])[1] = channel,
                    "blue" | "diffuse_blue" => tint.get_or_insert([0, 0, 0, 255])[2] = channel,
                    _ => {}
                }
            }
            if name == "vertex" {
                out.verts.push(point);
                if let Some(tint) = tint {
                    tints.push(tint);
                }
            }
        }
    }
    if out.tris.is_empty() {
        // Points only, as a scanner leaves them.
        let points = std::mem::take(&mut out.verts);
        out.fact("points", crate::grouped(points.len() as u64));
        for (i, p) in points.into_iter().enumerate() {
            let color = tints.get(i).copied().unwrap_or([60, 90, 130, 255]);
            out.path(crate::PathKind::Line(10), color, false, [p]);
        }
    }
    finish(out, false)
}

/// A face of any number of corners as triangles around its first one.
fn fan(out: &mut Builder, ring: &[u32], tints: &[Rgba]) {
    let count = out.verts.len() as u32;
    if ring.len() < 3 || ring.iter().any(|i| *i >= count) {
        return;
    }
    let color = tints.get(ring[0] as usize).copied().unwrap_or(PLAIN);
    for pair in ring[1..].windows(2) {
        if out.tris.len() >= MAX_TRIANGLES {
            out.cut = true;
            return;
        }
        out.tris.push([ring[0], pair[0], pair[1]]);
        out.colors.push(color);
    }
}

// ───────────────────────── OFF ─────────────────────────

pub(crate) fn off(path: &Path) -> Result<Scene, Error> {
    let text = String::from_utf8_lossy(&std::fs::read(path)?).into_owned();
    let bad = || broken("OFF");
    let mut lines = text
        .lines()
        .map(|l| l.split('#').next().unwrap_or_default().trim())
        .filter(|l| !l.is_empty());
    let first = lines.next().ok_or_else(bad)?;
    let rest = first
        .trim_start_matches(|c: char| c.is_ascii_alphabetic())
        .trim();
    if rest.len() == first.len() {
        return Err(bad());
    }
    let counts = if rest.is_empty() {
        lines.next().ok_or_else(bad)?
    } else {
        rest
    };
    let counts = three(&mut counts.split_ascii_whitespace()).ok_or_else(bad)?;
    let mut out = Builder::default();
    for line in lines.by_ref().take(counts[0] as usize) {
        out.verts
            .push(three(&mut line.split_ascii_whitespace()).ok_or_else(bad)?);
    }
    for line in lines.take(counts[1] as usize) {
        let mut numbers = line
            .split_ascii_whitespace()
            .filter_map(|w| w.parse::<f64>().ok());
        let n = numbers.next().ok_or_else(bad)? as usize;
        let ring: Vec<u32> = numbers.by_ref().take(n).map(|v| v as u32).collect();
        let tint: Vec<f64> = numbers.collect();
        let from = out.tris.len();
        fan(&mut out, &ring, &[]);
        if let [r, g, b, ..] = tint[..] {
            let whole = r > 1. || g > 1. || b > 1.;
            let c = [r, g, b].map(|c| if whole { c as u8 } else { byte(c) });
            out.colors[from..].fill([c[0], c[1], c[2], 255]);
        }
    }
    finish(out, true)
}

// ───────────────────────── 3DS ─────────────────────────

/// Calls `each` for every chunk in `data`: its kind and what it holds.
fn chunks<'a>(data: &'a [u8], mut each: impl FnMut(u16, &'a [u8])) {
    let mut at = 0;
    while let Some(head) = data.get(at..at + 6) {
        let size = u32::from_le_bytes([head[2], head[3], head[4], head[5]]) as usize;
        if size < 6 {
            return;
        }
        let end = at.saturating_add(size).min(data.len());
        each(u16::from_le_bytes([head[0], head[1]]), &data[at + 6..end]);
        at = end;
    }
}

fn name_of(data: &[u8]) -> (String, &[u8]) {
    let end = data.iter().position(|b| *b == 0).unwrap_or(data.len());
    (
        String::from_utf8_lossy(&data[..end]).into_owned(),
        data.get(end + 1..).unwrap_or_default(),
    )
}

pub(crate) fn studio(path: &Path) -> Result<Scene, Error> {
    let bytes = std::fs::read(path)?;
    if !bytes.starts_with(&[0x4D, 0x4D]) {
        return Err(broken("3DS"));
    }
    let short = |b: &[u8], i: usize| {
        b.get(i * 2..i * 2 + 2)
            .map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
    };
    let float = |b: &[u8], i: usize| {
        b.get(i * 4..i * 4 + 4).map_or(0., |b| {
            f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        })
    };
    let mut out = Builder::default();
    let mut materials: HashMap<String, Rgba> = HashMap::new();
    let mut objects = Vec::new();
    chunks(&bytes, |kind, main| {
        if kind != 0x4D4D {
            return;
        }
        chunks(main, |kind, editor| {
            if kind != 0x3D3D {
                return;
            }
            chunks(editor, |kind, item| match kind {
                0xAFFF => {
                    let (mut name, mut color, mut clear) = (String::new(), PLAIN, 0);
                    chunks(item, |kind, data| match kind {
                        0xA000 => name = name_of(data).0,
                        0xA020 => chunks(data, |kind, c| match kind {
                            0x0011 | 0x0012 if c.len() >= 3 => color = [c[0], c[1], c[2], 255],
                            0x0010 | 0x0013 => {
                                color =
                                    [byte(float(c, 0)), byte(float(c, 1)), byte(float(c, 2)), 255];
                            }
                            _ => {}
                        }),
                        0xA050 => chunks(data, |kind, c| {
                            if kind == 0x0030 {
                                clear = short(c, 0).min(85);
                            }
                        }),
                        _ => {}
                    });
                    color[3] = byte(1. - f64::from(clear) / 100.);
                    materials.insert(name, not_black(color));
                }
                0x4000 => objects.push(name_of(item).1),
                _ => {}
            });
        });
    });
    for object in objects {
        chunks(object, |kind, mesh| {
            if kind != 0x4100 {
                return;
            }
            let mut points = Vec::new();
            let mut faces: &[u8] = &[];
            chunks(mesh, |kind, data| match kind {
                0x4110 => {
                    let n = usize::from(short(data, 0));
                    let data = data.get(2..).unwrap_or_default();
                    points = (0..n)
                        .map(|i| std::array::from_fn(|k| float(data, i * 3 + k)))
                        .collect();
                }
                0x4120 => faces = data,
                _ => {}
            });
            let n = usize::from(short(faces, 0));
            let (list, rest) = faces
                .get(2..)
                .unwrap_or_default()
                .split_at_checked(n * 8)
                .unwrap_or_default();
            let from = out.tris.len();
            let count = points.len() as u32;
            out.mesh(
                points,
                (0..list.len() / 8).map(|i| {
                    let t: [u32; 3] = std::array::from_fn(|k| u32::from(short(list, i * 4 + k)));
                    // Kept, if broken, so the numbers of the materials' faces stay right.
                    if t.iter().all(|c| *c < count) {
                        t
                    } else {
                        [0; 3]
                    }
                }),
                PLAIN,
            );
            chunks(rest, |kind, data| {
                if kind != 0x4130 {
                    return;
                }
                let (name, list) = name_of(data);
                let Some(color) = materials.get(&name) else {
                    return;
                };
                for i in 1..=usize::from(short(list, 0)) {
                    let at = from + usize::from(short(list, i));
                    if let Some(c) = out.colors.get_mut(at) {
                        *c = *color;
                    }
                }
            });
        });
    }
    finish(out, true)
}

// ───────────────────────── 3MF, AMF ─────────────────────────

fn attribute(e: &BytesStart<'_>, name: &str) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|a| a.key.local_name().as_ref() == name)
        .map(|a| a.value.into_owned())
}

fn hex_color(text: &str) -> Option<Rgba> {
    let digits = text.trim().strip_prefix('#')?;
    let part = |i: usize| u8::from_str_radix(digits.get(i * 2..i * 2 + 2)?, 16).ok();
    Some([part(0)?, part(1)?, part(2)?, part(3).unwrap_or(255)])
}

type Turn = [f64; 12];
const STILL: Turn = [1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0.];

fn turned(m: &Turn, p: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| p[0] * m[i] + p[1] * m[3 + i] + p[2] * m[6 + i] + m[9 + i])
}

fn turn_of(e: &BytesStart<'_>) -> Turn {
    let numbers: Vec<f64> = attribute(e, "transform")
        .unwrap_or_default()
        .split_ascii_whitespace()
        .filter_map(|w| w.parse().ok())
        .collect();
    numbers.try_into().unwrap_or(STILL)
}

/// An object of a 3MF file: a mesh of its own, or others put together.
#[derive(Default)]
struct Part {
    points: Vec<[f64; 3]>,
    tris: Vec<[u32; 3]>,
    colors: Vec<Option<Rgba>>,
    parts: Vec<(String, Turn)>,
    color: Option<Rgba>,
}

pub(crate) fn package(path: &Path) -> Result<Scene, Error> {
    let bad = |e: &dyn std::fmt::Display| Error::Unreadable(e.to_string());
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path)?).map_err(|e| bad(&e))?;
    let names: Vec<String> = zip
        .file_names()
        .flatten()
        .filter(|n| n.to_ascii_lowercase().ends_with(".model"))
        .map(std::borrow::Cow::into_owned)
        .collect();
    let mut parts: HashMap<String, Part> = HashMap::new();
    let mut build: Vec<(String, Turn)> = Vec::new();
    for name in &names {
        let mut text = Vec::new();
        zip.by_name(name)
            .map_err(|e| bad(&e))?
            .take(1 << 30)
            .read_to_end(&mut text)?;
        // Objects are numbered file by file.
        let here = name.trim_start_matches('/').to_ascii_lowercase();
        let key = |file: Option<String>, id: &str| {
            let file = file.map_or_else(
                || here.clone(),
                |f| f.trim_start_matches('/').to_ascii_lowercase(),
            );
            format!("{file}#{id}")
        };
        let mut reader = quick_xml::Reader::from_reader(&text[..]);
        let mut colors: HashMap<String, Vec<Rgba>> = HashMap::new();
        let mut group = String::new();
        let (mut id, mut part) = (String::new(), Part::default());
        loop {
            match reader.read_event().map_err(|e| bad(&e))? {
                Event::Start(e) | Event::Empty(e) => {
                    let get = |name: &str| attribute(&e, name);
                    let number = |name: &str| -> f64 {
                        get(name).and_then(|v| v.trim().parse().ok()).unwrap_or(0.)
                    };
                    let color_of = |group: Option<&str>, index: Option<String>| {
                        let index: usize = index?.parse().ok()?;
                        colors.get(group?)?.get(index).copied()
                    };
                    match e.local_name().as_ref() {
                        "basematerials" | "colorgroup" => group = get("id").unwrap_or_default(),
                        "base" | "color" => {
                            let c = get("displaycolor").or_else(|| get("color"));
                            let c = c.and_then(|c| hex_color(&c)).unwrap_or(PLAIN);
                            colors.entry(group.clone()).or_default().push(c);
                        }
                        "object" => {
                            part = Part::default();
                            id = key(None, &get("id").unwrap_or_default());
                            group = get("pid").unwrap_or_default();
                            part.color = color_of(Some(&group), get("pindex"));
                        }
                        "vertex" => part.points.push(["x", "y", "z"].map(number)),
                        "triangle" => {
                            part.tris.push(["v1", "v2", "v3"].map(|n| number(n) as u32));
                            let pid = get("pid");
                            part.colors
                                .push(color_of(pid.as_deref().or(Some(&group)), get("p1")));
                        }
                        "component" => {
                            let of = key(get("path"), &get("objectid").unwrap_or_default());
                            part.parts.push((of, turn_of(&e)));
                        }
                        "item" => {
                            let of = key(get("path"), &get("objectid").unwrap_or_default());
                            build.push((of, turn_of(&e)));
                        }
                        _ => {}
                    }
                }
                Event::End(e) if e.local_name().as_ref() == "object" => {
                    parts.insert(std::mem::take(&mut id), std::mem::take(&mut part));
                }
                Event::Eof => break,
                _ => {}
            }
        }
    }
    if build.is_empty() {
        build.extend(parts.keys().map(|k| (k.clone(), STILL)));
    }
    let mut out = Builder::default();
    for (id, turn) in build {
        put_part(&parts, &id, &[turn], None, &mut out);
    }
    finish(out, true)
}

fn put_part(
    parts: &HashMap<String, Part>,
    id: &str,
    turns: &[Turn],
    color: Option<Rgba>,
    out: &mut Builder,
) {
    let Some(part) = parts.get(id).filter(|_| turns.len() < 12) else {
        return;
    };
    let color = part.color.or(color);
    let place = |p: [f64; 3]| turns.iter().rev().fold(p, |p, m| turned(m, p));
    let from = out.tris.len();
    let whole = part
        .tris
        .iter()
        .all(|t| t.iter().all(|i| (*i as usize) < part.points.len()));
    out.mesh(
        part.points.iter().map(|p| place(*p)),
        part.tris.iter().copied(),
        color.unwrap_or(PLAIN),
    );
    if whole {
        for (c, own) in out.colors[from..].iter_mut().zip(&part.colors) {
            *c = own.unwrap_or(*c);
        }
    }
    for (id, turn) in &part.parts {
        let mut turns = turns.to_vec();
        turns.push(*turn);
        put_part(parts, id, &turns, color, out);
    }
}

pub(crate) fn amf(path: &Path) -> Result<Scene, Error> {
    let bad = |e: &dyn std::fmt::Display| Error::Unreadable(e.to_string());
    let mut text = std::fs::read(path)?;
    if text.starts_with(b"PK") {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(text)).map_err(|e| bad(&e))?;
        text = Vec::new();
        zip.by_index(0)
            .map_err(|e| bad(&e))?
            .take(1 << 30)
            .read_to_end(&mut text)?;
    }
    let mut reader = quick_xml::Reader::from_reader(&text[..]);
    let mut out = Builder::default();
    let mut base = 0;
    let (mut point, mut tri, mut value) = ([0.; 3], [0_u32; 3], 0.);
    loop {
        match reader.read_event().map_err(|e| bad(&e))? {
            Event::Start(e) if e.local_name().as_ref() == "object" => base = out.verts.len() as u32,
            Event::Text(t) => {
                value = t.trim().parse().ok().unwrap_or(value);
            }
            Event::End(e) => match e.local_name().as_ref() {
                "x" => point[0] = value,
                "y" => point[1] = value,
                "z" => point[2] = value,
                "vertex" => out.verts.push(point),
                "v1" => tri[0] = value as u32,
                "v2" => tri[1] = value as u32,
                "v3" => tri[2] = value as u32,
                "triangle" => fan(&mut out, &tri.map(|i| i.saturating_add(base)), &[]),
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    finish(out, true)
}
