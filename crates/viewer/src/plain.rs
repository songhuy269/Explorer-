//! Smaller formats: fonts as a page of their letters, plotter and machine files, maps, and VRML
//! scenes.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::rc::Rc;

use quick_xml::Reader;
use quick_xml::events::Event;

use crate::cad::{glyph_of, letter};
use crate::mesh::finish;
use crate::scene::{Builder, PathKind};
use crate::{Error, PLAIN, Rgba, Scene};

/// Drawn in black or white, whichever shows.
const INK: Rgba = [20, 20, 20, 255];
const SOFT: Rgba = [140, 146, 156, 255];

fn broken(what: &str) -> Error {
    Error::Unreadable(what.to_owned())
}

fn text_of(path: &Path) -> Result<String, Error> {
    Ok(String::from_utf8_lossy(&std::fs::read(path)?).into_owned())
}

// ───────────────────────── Fonts ─────────────────────────

/// What a font is shown with: text, height.
const SAMPLE: &[(&str, f64)] = &[
    ("ABCDEFGHIJKLMNOPQRSTUVWXYZ", 20.),
    ("abcdefghijklmnopqrstuvwxyz", 20.),
    (
        "0123456789 .,:;!? & % @ # $ € ( ) [ ] { } / \\ * + − = < > “ ”",
        20.,
    ),
    ("ĂÂĐÊÔƠƯ ăâđêôơư áàảãạ ắằẳẵặ ấầẩẫậ éèẻẽẹ ếềểễệ", 20.),
    ("íìỉĩị óòỏõọ ốồổỗộ ớờởỡợ úùủũụ ứừửữự ýỳỷỹỵ", 20.),
    ("", 10.),
    ("Bản vẽ kết cấu thép nhà xưởng 1234", 48.),
    ("Bản vẽ kết cấu thép nhà xưởng 1234", 36.),
    ("Bản vẽ kết cấu thép nhà xưởng 1234", 24.),
    ("Bản vẽ kết cấu thép nhà xưởng 1234", 16.),
    ("The quick brown fox jumps over the lazy dog", 36.),
    ("The quick brown fox jumps over the lazy dog", 24.),
    ("The quick brown fox jumps over the lazy dog", 16.),
];

pub(crate) fn font(path: &Path) -> Result<Scene, Error> {
    let mut bytes = std::fs::read(path)?;
    if bytes.starts_with(b"wOFF") {
        bytes = unpacked(&bytes).ok_or_else(|| broken("a broken web font"))?;
    }
    let face = ttf_parser::Face::parse(&bytes, 0).map_err(|e| broken(&e.to_string()))?;
    let named = |id: u16| {
        face.names()
            .into_iter()
            .filter(|n| n.name_id == id && n.is_unicode())
            .find_map(|n| n.to_string())
            .filter(|n| !n.trim().is_empty())
    };
    let mut out = Builder {
        flat: true,
        ..Builder::default()
    };
    let name = named(4).or_else(|| named(1)).unwrap_or_else(|| {
        path.file_stem()
            .map_or_default(|s| s.to_string_lossy().into_owned())
    });
    let mut made = HashMap::new();
    let mut y = 0.;
    let mut line = |out: &mut Builder, text: &str, size: f64, color: Rgba| {
        y -= size * 1.5;
        let mut pen = 0.;
        let mut shape = Vec::new();
        for c in text.chars() {
            let (triangles, advance) = made.entry(c).or_insert_with(|| letter(&face, c));
            shape.extend(
                triangles
                    .iter()
                    .map(|p| [(pen + p[0]) * size, y + p[1] * size, 0.]),
            );
            pen += *advance;
        }
        out.path(PathKind::Fill, color, true, shape);
    };
    let latin = "ABCabc".chars().all(|c| face.glyph_index(c).is_some());
    // Vietnam's old fonts keep their letters under others' codes.
    let old = name.starts_with(".Vn");
    if latin {
        line(&mut out, &name, 44., INK);
        for (text, size) in SAMPLE {
            // Letters the font doesn't have are left out.
            let has: String = text
                .chars()
                .map(|c| {
                    let stored = crate::docs::vietnamese::stored(c);
                    stored.filter(|_| old).unwrap_or(c)
                })
                .filter(|c| *c == ' ' || glyph_of(&face, *c).is_some())
                .collect();
            let most = text.chars().count();
            if has.chars().count() * 3 >= most * 2 || *size == 20. {
                line(&mut out, has.trim(), *size, INK);
            }
        }
    }
    // A font of signs: the signs.
    if !latin || face.number_of_glyphs() < 120 {
        let mut shown = 0_u32;
        for id in 1..face.number_of_glyphs() {
            let triangles = crate::cad::shape_of(&face, ttf_parser::GlyphId(id));
            if triangles.is_empty() {
                continue;
            }
            let (column, row) = (f64::from(shown % 20), f64::from(shown / 20));
            out.path(
                PathKind::Fill,
                INK,
                true,
                triangles.iter().map(|p| {
                    [
                        column * 48. + p[0] * 32.,
                        -700. - row * 48. + p[1] * 32.,
                        0.,
                    ]
                }),
            );
            shown += 1;
            if shown >= 600 {
                break;
            }
        }
    }
    out.fact("font", name);
    if let Some(style) = named(2) {
        out.fact("style", style);
    }
    out.fact("letters", crate::grouped(face.number_of_glyphs().into()));
    if let Some(version) = named(5) {
        out.fact("version", version);
    }
    if let Some(maker) = named(8).or_else(|| named(9)) {
        out.fact("author", maker);
    }
    finish(out, false)
}

/// A web font (WOFF 1) as the font it was made of.
fn unpacked(b: &[u8]) -> Option<Vec<u8>> {
    let u16_at = |at: usize| Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?));
    let u32_at = |at: usize| Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?));
    let count = u16_at(12)?;
    let mut out = Vec::new();
    out.extend(b.get(4..8)?);
    out.extend(count.to_be_bytes());
    out.extend([0; 6]);
    let mut at = out.len() + usize::from(count) * 16;
    let mut tables = Vec::new();
    for i in 0..usize::from(count) {
        let entry = 44 + i * 20;
        let (from, packed) = (u32_at(entry + 4)? as usize, u32_at(entry + 8)? as usize);
        let full = u32_at(entry + 12)?;
        let data = b.get(from..from.checked_add(packed)?)?;
        let table = if packed < full as usize {
            let mut table = Vec::new();
            flate2::read::ZlibDecoder::new(data)
                .take(full.into())
                .read_to_end(&mut table)
                .ok()?;
            table
        } else {
            data.to_vec()
        };
        out.extend(b.get(entry..entry + 4)?);
        out.extend(b.get(entry + 16..entry + 20)?);
        out.extend(u32::try_from(at).ok()?.to_be_bytes());
        out.extend(u32::try_from(table.len()).ok()?.to_be_bytes());
        at += table.len().next_multiple_of(4);
        tables.push(table);
    }
    for mut table in tables {
        table.resize(table.len().next_multiple_of(4), 0);
        out.extend(table);
    }
    Some(out)
}

// ───────────────────────── Machines and plotters ─────────────────────────

/// Points of an arc around `center` from `from` to `to` (x and y), the height going evenly.
fn arc(from: [f64; 3], to: [f64; 3], center: [f64; 2], clockwise: bool) -> Vec<[f64; 3]> {
    use std::f64::consts::TAU;
    let radius = (from[0] - center[0]).hypot(from[1] - center[1]);
    let angle = |p: [f64; 3]| (p[1] - center[1]).atan2(p[0] - center[0]);
    let start = angle(from);
    let mut sweep = angle(to) - start;
    if clockwise {
        sweep -= TAU * (sweep / TAU).ceil();
        if sweep > -1e-9 {
            sweep = -TAU;
        }
    } else {
        sweep -= TAU * (sweep / TAU).floor();
        if sweep < 1e-9 {
            sweep = TAU;
        }
    }
    let steps = (sweep.abs() / 0.12).ceil().clamp(1., 120.) as u32;
    (1..=steps)
        .map(|i| {
            let t = f64::from(i) / f64::from(steps);
            let a = start + sweep * t;
            [
                center[0] + radius * a.cos(),
                center[1] + radius * a.sin(),
                from[2] + (to[2] - from[2]) * t,
            ]
        })
        .collect()
}

/// The ways of a machine's tool: what it cuts or prints, and its way there.
pub(crate) fn gcode(path: &Path) -> Result<Scene, Error> {
    let text = text_of(path)?;
    let mut out = Builder::default();
    let mut at = [0.; 3];
    let mut fed = 0.;
    let (mut relative, mut relative_feed, mut inches) = (false, false, false);
    let mut motion = 0;
    let mut run: Vec<[f64; 3]> = vec![at];
    let mut works = false;
    let prints = text.lines().take(20_000).any(|l| {
        l.starts_with("G1") && l.split(';').next().is_some_and(|l| l.contains(['E', 'e']))
    });
    let (mut moves, mut layers) = (0_u64, 0_u64);
    let mut height = f64::NEG_INFINITY;
    let color = |works: bool| {
        if works {
            [58, 134, 214, 255]
        } else {
            [150, 155, 165, 90]
        }
    };
    for line in text.lines() {
        let line = line.split(';').next().unwrap_or_default();
        let mut code = String::with_capacity(line.len());
        let mut note = false;
        for c in line.chars() {
            match c {
                '(' => note = true,
                ')' => note = false,
                c if !note && !c.is_whitespace() => code.push(c.to_ascii_uppercase()),
                _ => {}
            }
        }
        let mut words: Vec<(char, f64)> = Vec::new();
        let mut rest = code.as_str();
        while let Some(letter) = rest.chars().next() {
            rest = &rest[letter.len_utf8()..];
            let end = rest
                .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+')))
                .unwrap_or(rest.len());
            if let Ok(n) = rest[..end].parse() {
                words.push((letter, n));
            }
            rest = &rest[end..];
        }
        let mut go = false;
        let mut home = false;
        for (letter, n) in &words {
            if *letter == 'G' {
                match *n {
                    n if (0. ..4.).contains(&n) => motion = n as u8,
                    20. => inches = true,
                    21. => inches = false,
                    28. => home = true,
                    90. => (relative, relative_feed) = (false, false),
                    91. => (relative, relative_feed) = (true, true),
                    92. => home = true,
                    _ => {}
                }
            } else if *letter == 'M' {
                match *n {
                    82. => relative_feed = false,
                    83. => relative_feed = true,
                    _ => {}
                }
            }
        }
        let scale = if inches { 25.4 } else { 1. };
        let value = |l: char| words.iter().find(|w| w.0 == l).map(|w| w.1 * scale);
        let mut to = at;
        for (i, letter) in ['X', 'Y', 'Z'].into_iter().enumerate() {
            if let Some(v) = value(letter) {
                to[i] = if relative { at[i] + v } else { v };
                go = true;
            }
        }
        let mut feeds = false;
        if let Some(e) = value('E') {
            let now = if relative_feed { fed + e } else { e };
            feeds = now > fed + 1e-9;
            fed = now;
        }
        if home {
            // A new zero, or the way home: nothing is made.
            if run.len() > 1 {
                let run = std::mem::take(&mut run);
                out.path(PathKind::Line(10), color(works), false, run);
            }
            at = to;
            run = vec![at];
            continue;
        }
        if !go {
            continue;
        }
        moves += 1;
        let now = if prints { feeds } else { motion > 0 };
        if now != works || run.len() > 4_000 {
            if run.len() > 1 {
                let run = std::mem::take(&mut run);
                out.path(PathKind::Line(10), color(works), false, run);
            }
            run = vec![at];
            works = now;
        }
        if works && to[2] > height + 1e-6 {
            height = to[2];
            layers += 1;
        }
        match (motion, value('I'), value('J')) {
            (2 | 3, i, j) if i.is_some() || j.is_some() => {
                let center = [at[0] + i.unwrap_or(0.), at[1] + j.unwrap_or(0.)];
                run.extend(arc(at, to, center, motion == 2));
            }
            _ => run.push(to),
        }
        at = to;
        if out.cut {
            break;
        }
    }
    if run.len() > 1 {
        out.path(PathKind::Line(10), color(works), false, run);
    }
    out.fact("moves", crate::grouped(moves));
    if prints {
        out.fact("layers", crate::grouped(layers));
    }
    finish(out, false)
}

/// The pens of a plotter file, in AutoCAD's usual order.
const PENS: [Rgba; 8] = [
    INK,
    [214, 48, 49, 255],
    [46, 160, 67, 255],
    [47, 111, 214, 255],
    [204, 150, 20, 255],
    [160, 70, 190, 255],
    [20, 160, 170, 255],
    [140, 100, 60, 255],
];

/// A plotter's file (HP-GL).
pub(crate) fn plot(path: &Path) -> Result<Scene, Error> {
    let bytes = std::fs::read(path)?;
    // What a printer's language puts before it is passed over.
    let start = bytes
        .windows(2)
        .position(|w| matches!(w, b"IN" | b"SP" | b"PU" | b"PA"))
        .ok_or_else(|| broken("no plotter commands"))?;
    let b = &bytes[start..];
    let mut out = Builder {
        flat: true,
        ..Builder::default()
    };
    let (mut at, mut down, mut relative, mut pen) = ([0., 0.], false, false, 1_usize);
    let mut run: Vec<[f64; 3]> = Vec::new();
    let mut i = 0;
    let end = |run: &mut Vec<[f64; 3]>, out: &mut Builder, pen: usize| {
        if run.len() > 1 {
            let color = PENS[(pen.max(1) - 1) % PENS.len()];
            out.path(PathKind::Line(10), color, color == INK, std::mem::take(run));
        }
        run.clear();
    };
    while i + 1 < b.len() && !out.cut {
        let name = [b[i].to_ascii_uppercase(), b[i + 1].to_ascii_uppercase()];
        if !name.iter().all(u8::is_ascii_alphabetic) {
            i += 1;
            continue;
        }
        i += 2;
        if matches!(&name, b"LB" | b"CO") {
            let close = if &name == b"CO" { b';' } else { 3 };
            while i < b.len() && b[i] != close {
                i += 1;
            }
            continue;
        }
        let from = i;
        while i < b.len() && !b[i].is_ascii_alphabetic() && b[i] != b';' && b[i] != 27 {
            i += 1;
        }
        let numbers: Vec<f64> = std::str::from_utf8(&b[from..i])
            .unwrap_or_default()
            .split([',', ' ', '\r', '\n'])
            .filter_map(|n| n.trim().parse().ok())
            .collect();
        let here = |at: [f64; 2]| [at[0] / 40., at[1] / 40., 0.];
        match &name {
            b"SP" => {
                end(&mut run, &mut out, pen);
                pen = numbers.first().map_or(1, |n| n.max(1.) as usize);
            }
            b"PA" | b"PR" | b"PU" | b"PD" => {
                match name[1] {
                    b'A' => relative = false,
                    b'R' => relative = true,
                    b'U' => {
                        end(&mut run, &mut out, pen);
                        down = false;
                    }
                    _ => down = true,
                }
                for p in numbers.chunks_exact(2) {
                    let to = if relative {
                        [at[0] + p[0], at[1] + p[1]]
                    } else {
                        [p[0], p[1]]
                    };
                    if down {
                        if run.is_empty() {
                            run.push(here(at));
                        }
                        run.push(here(to));
                    }
                    at = to;
                }
            }
            b"CI" => {
                if let Some(r) = numbers.first() {
                    let from = [(at[0] + r) / 40., at[1] / 40., 0.];
                    let center = [at[0] / 40., at[1] / 40.];
                    let mut ring = vec![from];
                    ring.extend(arc(from, from, center, false));
                    out.path(
                        PathKind::Line(10),
                        PENS[(pen.max(1) - 1) % 8],
                        pen == 1,
                        ring,
                    );
                }
            }
            b"AA" | b"AR" => {
                if let [x, y, sweep, ..] = numbers[..] {
                    let center = if name[1] == b'R' {
                        [at[0] + x, at[1] + y]
                    } else {
                        [x, y]
                    };
                    let radius = (at[0] - center[0]).hypot(at[1] - center[1]);
                    let start = (at[1] - center[1]).atan2(at[0] - center[0]);
                    let steps = (sweep.abs() / 6.).ceil().clamp(1., 120.) as u32;
                    for k in 0..=steps {
                        let a = start + sweep.to_radians() * f64::from(k) / f64::from(steps);
                        let p = [center[0] + radius * a.cos(), center[1] + radius * a.sin()];
                        if down {
                            run.push(here(p));
                        }
                        at = p;
                    }
                }
            }
            _ => {}
        }
    }
    end(&mut run, &mut out, pen);
    finish(out, false)
}

// ───────────────────────── Maps ─────────────────────────

/// Places on the earth drawn in meters around the first of them.
#[derive(Default)]
struct Map {
    origin: Option<[f64; 2]>,
    /// The coordinates are meters already
    flat: bool,
    lines: Vec<Vec<[f64; 3]>>,
    points: Vec<[f64; 3]>,
}

impl Map {
    fn place(&mut self, x: f64, y: f64) -> [f64; 3] {
        if self.flat {
            return [x, y, 0.];
        }
        let origin = *self.origin.get_or_insert([x, y]);
        let meters = 111_320.;
        [
            (x - origin[0]) * meters * origin[1].to_radians().cos().max(0.01),
            (y - origin[1]) * meters,
            0.,
        ]
    }

    fn draw(self) -> Result<Scene, Error> {
        let mut out = Builder {
            flat: true,
            ..Builder::default()
        };
        let all = self.lines.iter().flatten().chain(&self.points).copied();
        let size = crate::scene::bounds_of(all)
            .map_or(0., |(a, b)| (b[0] - a[0]).max(b[1] - a[1]))
            .max(1.);
        out.fact("lines", crate::grouped(self.lines.len() as u64));
        out.fact("points", crate::grouped(self.points.len() as u64));
        for line in self.lines {
            out.path(PathKind::Line(14), [47, 111, 214, 255], false, line);
        }
        let r = size / 250.;
        for p in self.points.into_iter().take(200_000) {
            let corner = |x: f64, y: f64| [p[0] + x * r, p[1] + y * r, 0.];
            let (a, b, c, d) = (
                corner(-1., 0.),
                corner(0., 1.),
                corner(1., 0.),
                corner(0., -1.),
            );
            out.path(
                PathKind::Fill,
                [224, 82, 52, 255],
                false,
                [a, b, c, a, c, d],
            );
        }
        finish(out, false)
    }
}

/// KML (and KMZ, the same zipped) and GPX.
pub(crate) fn earth(path: &Path, zipped: bool) -> Result<Scene, Error> {
    let xml = if zipped {
        let mut zip = zip::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(path)?))
            .map_err(|e| broken(&e.to_string()))?;
        let name = zip
            .file_names()
            .filter_map(|n| n.ok().map(std::borrow::Cow::into_owned))
            .find(|n| n.to_ascii_lowercase().ends_with(".kml"))
            .ok_or_else(|| broken("no map in it"))?;
        let part = zip.by_name(&name).map_err(|e| broken(&e.to_string()))?;
        let mut xml = Vec::new();
        part.take(500 << 20).read_to_end(&mut xml)?;
        String::from_utf8_lossy(&xml).into_owned()
    } else {
        text_of(path)?
    };
    let mut reader = Reader::from_str(&xml);
    reader.config_mut().check_end_names = false;
    let mut map = Map::default();
    let mut reading = false;
    let mut way: Vec<[f64; 3]> = Vec::new();
    while let Ok(event) = reader.read_event() {
        match event {
            Event::Start(e) | Event::Empty(e) => match e.local_name().as_ref() {
                "coordinates" => reading = true,
                name @ ("trkpt" | "rtept" | "wpt") => {
                    let of = |name: &str| {
                        e.attributes()
                            .flatten()
                            .find(|a| a.key.local_name().as_ref() == name)
                            .and_then(|a| a.value.trim().parse::<f64>().ok())
                    };
                    if let (Some(lat), Some(lon)) = (of("lat"), of("lon")) {
                        let p = map.place(lon, lat);
                        if name == "wpt" {
                            map.points.push(p);
                        } else {
                            way.push(p);
                        }
                    }
                }
                _ => {}
            },
            Event::Text(t) if reading => {
                let text = t.xml_content(quick_xml::XmlVersion::Implicit1_0);
                let line: Vec<[f64; 3]> = text
                    .split_whitespace()
                    .filter_map(|p| {
                        let mut n = p.split(',');
                        let (x, y) = (n.next()?.parse().ok()?, n.next()?.parse().ok()?);
                        Some(map.place(x, y))
                    })
                    .collect();
                match line.len() {
                    0 => {}
                    1 => map.points.extend(line),
                    _ => map.lines.push(line),
                }
            }
            Event::End(e) => match e.local_name().as_ref() {
                "coordinates" => reading = false,
                "trkseg" | "rte" => map.lines.push(std::mem::take(&mut way)),
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    map.draw()
}

/// GeoJSON.
pub(crate) fn geojson(path: &Path) -> Result<Scene, Error> {
    use serde_json::Value;
    fn walk(v: &Value, map: &mut Map, depth: u8) {
        match v {
            Value::Object(fields) => {
                for (key, value) in fields {
                    if key == "coordinates" {
                        put(value, map);
                    } else if depth < 30 && key != "properties" {
                        walk(value, map, depth + 1);
                    }
                }
            }
            Value::Array(items) => items.iter().for_each(|i| walk(i, map, depth + 1)),
            _ => {}
        }
    }
    fn point(v: &Value, map: &mut Map) -> Option<[f64; 3]> {
        let (x, y) = (v.get(0)?.as_f64()?, v.get(1)?.as_f64()?);
        Some(map.place(x, y))
    }
    fn put(v: &Value, map: &mut Map) {
        if let Some(p) = point(v, map) {
            map.points.push(p);
        } else if let Value::Array(items) = v {
            let line: Vec<_> = items.iter().filter_map(|p| point(p, map)).collect();
            if line.len() > 1 {
                map.lines.push(line);
            } else {
                items.iter().for_each(|i| put(i, map));
            }
        }
    }
    let root: Value =
        serde_json::from_slice(&std::fs::read(path)?).map_err(|e| broken(&e.to_string()))?;
    let mut map = Map::default();
    walk(&root, &mut map, 0);
    map.draw()
}

/// An ESRI shape file.
pub(crate) fn shapes(path: &Path) -> Result<Scene, Error> {
    let b = std::fs::read(path)?;
    let int = |at: usize| {
        Some(i32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
            .and_then(|n| usize::try_from(n).ok())
    };
    let real = |at: usize| Some(f64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?));
    if b.get(..4) != Some(&[0, 0, 0x27, 0x0A]) {
        return Err(broken("not a shape file"));
    }
    let degrees = (0..4).all(|i| real(36 + i * 8).is_some_and(|v| v.abs() <= 360.));
    let mut map = Map {
        flat: !degrees,
        ..Map::default()
    };
    let mut at = 100;
    while let (Some(len), Some(kind)) = (
        b.get(at + 4..at + 8)
            .map(|l| u32::from_be_bytes([l[0], l[1], l[2], l[3]]) as usize * 2),
        int(at + 8),
    ) {
        let from = at + 8;
        let pair = |p: usize| Some((real(p)?, real(p + 8)?));
        match kind {
            1 | 11 | 21 => {
                if let Some((x, y)) = pair(from + 4) {
                    let p = map.place(x, y);
                    map.points.push(p);
                }
            }
            8 | 18 | 28 => {
                for i in 0..int(from + 36).unwrap_or(0).min(1_000_000) {
                    let Some((x, y)) = pair(from + 40 + i * 16) else {
                        break;
                    };
                    let p = map.place(x, y);
                    map.points.push(p);
                }
            }
            3 | 5 | 13 | 15 | 23 | 25 => {
                let parts = int(from + 36).unwrap_or(0).min(1_000_000);
                let points = int(from + 40).unwrap_or(0).min(20_000_000);
                let first = from + 44 + parts * 4;
                for i in 0..parts {
                    let start = int(from + 44 + i * 4).unwrap_or(points);
                    let end = if i + 1 < parts {
                        int(from + 48 + i * 4).unwrap_or(points)
                    } else {
                        points
                    };
                    let mut line = Vec::new();
                    for k in start..end.min(points) {
                        let Some((x, y)) = pair(first + k * 16) else {
                            break;
                        };
                        line.push(map.place(x, y));
                    }
                    map.lines.push(line);
                }
            }
            _ => {}
        }
        at = from + len;
        if len == 0 {
            break;
        }
    }
    map.draw()
}

// ───────────────────────── VRML ─────────────────────────

enum Value {
    Numbers(Vec<f64>),
    Nodes(Vec<Rc<Node>>),
    Word(String),
}

struct Node {
    kind: String,
    fields: Vec<(String, Value)>,
}

impl Node {
    fn numbers(&self, name: &str) -> &[f64] {
        match self.fields.iter().find(|f| f.0 == name) {
            Some((_, Value::Numbers(n))) => n,
            _ => &[],
        }
    }

    fn nodes(&self, name: &str) -> &[Rc<Self>] {
        match self.fields.iter().find(|f| f.0 == name) {
            Some((_, Value::Nodes(n))) => n,
            _ => &[],
        }
    }

    fn off(&self, name: &str) -> bool {
        matches!(self.fields.iter().find(|f| f.0 == name), Some((_, Value::Word(w))) if w == "FALSE")
    }
}

struct Vrml<'t> {
    words: std::iter::Peekable<Box<dyn Iterator<Item = &'t str> + 't>>,
    named: HashMap<&'t str, Rc<Node>>,
}

impl<'t> Vrml<'t> {
    fn node(&mut self, depth: u8) -> Option<Rc<Node>> {
        let mut kind = self.words.next()?;
        let mut name = None;
        if kind == "USE" {
            let name = self.words.next()?;
            return self.named.get(name).cloned();
        }
        if kind == "DEF" {
            name = self.words.next();
            kind = self.words.next()?;
        }
        if self.words.next()? != "{" || depth > 60 {
            return None;
        }
        let mut fields = Vec::new();
        loop {
            let field = self.words.next()?;
            if field == "}" {
                break;
            }
            if field == "ROUTE" {
                for _ in 0..3 {
                    self.words.next();
                }
                continue;
            }
            fields.push((field.to_owned(), self.value(depth)?));
        }
        let node = Rc::new(Node {
            kind: kind.to_owned(),
            fields,
        });
        if let Some(name) = name {
            self.named.insert(name, Rc::clone(&node));
        }
        Some(node)
    }

    fn value(&mut self, depth: u8) -> Option<Value> {
        let first = *self.words.peek()?;
        let list = first == "[";
        if list {
            self.words.next();
        }
        let mut numbers = Vec::new();
        let mut nodes = Vec::new();
        loop {
            let word = *self.words.peek()?;
            if word == "]" {
                self.words.next();
                break;
            }
            if let Ok(n) = word.parse::<f64>() {
                numbers.push(n);
                self.words.next();
            } else if !list && !numbers.is_empty() {
                break;
            } else if word.starts_with('"') || matches!(word, "TRUE" | "FALSE" | "NULL") {
                self.words.next();
                if !list {
                    return Some(Value::Word(word.to_owned()));
                }
            } else if word == "}" || word == "{" {
                // Not as it should be.
                return (!list).then(|| Value::Word(String::new()));
            } else if word.starts_with(char::is_uppercase) || word.starts_with("DEF") {
                if let Some(node) = self.node(depth + 1) {
                    nodes.push(node);
                }
                if !list {
                    break;
                }
            } else {
                self.words.next();
                if !list {
                    return Some(Value::Word(word.to_owned()));
                }
            }
        }
        Some(if nodes.is_empty() {
            Value::Numbers(numbers)
        } else {
            Value::Nodes(nodes)
        })
    }
}

/// A turn, stretch and move: three rows of four.
type Turn = [[f64; 4]; 3];

fn moved(m: &Turn, p: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| m[i][0] * p[0] + m[i][1] * p[1] + m[i][2] * p[2] + m[i][3])
}

fn after(m: &Turn, n: &Turn) -> Turn {
    std::array::from_fn(|r| {
        std::array::from_fn(|c| {
            (0..3).map(|k| m[r][k] * n[k][c]).sum::<f64>() + if c == 3 { m[r][3] } else { 0. }
        })
    })
}

fn turn(node: &Node) -> Turn {
    let three = |name: &str, or: f64| -> [f64; 3] {
        let n = node.numbers(name);
        std::array::from_fn(|i| n.get(i).copied().unwrap_or(or))
    };
    let (t, s, c) = (
        three("translation", 0.),
        three("scale", 1.),
        three("center", 0.),
    );
    let r = match *node.numbers("rotation") {
        [x, y, z, a] => {
            let l = (x * x + y * y + z * z).sqrt().max(1e-12);
            let (x, y, z) = (x / l, y / l, z / l);
            let (sin, cos) = a.sin_cos();
            let k = 1. - cos;
            [
                [cos + x * x * k, x * y * k - z * sin, x * z * k + y * sin],
                [y * x * k + z * sin, cos + y * y * k, y * z * k - x * sin],
                [z * x * k - y * sin, z * y * k + x * sin, cos + z * z * k],
            ]
        }
        _ => [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
    };
    std::array::from_fn(|i| {
        let row: [f64; 3] = std::array::from_fn(|k| r[i][k] * s[k]);
        let back: f64 = (0..3).map(|k| row[k] * c[k]).sum();
        [row[0], row[1], row[2], t[i] + c[i] - back]
    })
}

pub(crate) fn vrml(path: &Path) -> Result<Scene, Error> {
    let mut bytes = std::fs::read(path)?;
    if bytes.starts_with(&[0x1F, 0x8B]) {
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(&bytes[..])
            .take(1 << 30)
            .read_to_end(&mut out)?;
        bytes = out;
    }
    let text = String::from_utf8_lossy(&bytes);
    if !text.starts_with("#VRML V2") {
        return Err(broken("not VRML 97"));
    }
    // Words, brackets on their own; `#` begins a note.
    let words = text.lines().flat_map(|line| {
        let line = line.split('#').next().unwrap_or_default();
        line.split([' ', '\t', ',', '\r']).flat_map(|w| {
            let mut rest = w;
            std::iter::from_fn(move || {
                let end = rest.find(['[', ']', '{', '}'])?;
                let cut = if end == 0 { 1 } else { end };
                let (word, more) = rest.split_at(cut);
                rest = more;
                Some(word)
            })
            .collect::<Vec<_>>()
            .into_iter()
            .chain(
                w.rfind(['[', ']', '{', '}'])
                    .map_or(Some(w), |i| Some(&w[i + 1..])),
            )
            .filter(|w| !w.is_empty())
        })
    });
    let words: Box<dyn Iterator<Item = &str>> = Box::new(words);
    let mut vrml = Vrml {
        words: words.peekable(),
        named: HashMap::new(),
    };
    let mut out = Builder::default();
    let up: Turn = [[1., 0., 0., 0.], [0., 0., -1., 0.], [0., 1., 0., 0.]];
    while vrml.words.peek().is_some() {
        if let Some(node) = vrml.node(0) {
            put(&node, &up, &mut out, 0);
        }
    }
    finish(out, true)
}

fn put(node: &Node, at: &Turn, out: &mut Builder, depth: u8) {
    if depth > 60 {
        return;
    }
    match node.kind.as_str() {
        "Shape" => {
            let material = node
                .nodes("appearance")
                .first()
                .and_then(|a| a.nodes("material").first());
            let color = material
                .and_then(|m| match *m.numbers("diffuseColor") {
                    [r, g, b] => {
                        let clear = m.numbers("transparency").first().copied().unwrap_or(0.);
                        Some([r, g, b, 1. - clear].map(|c| (c.clamp(0., 1.) * 255.) as u8))
                    }
                    _ => None,
                })
                .unwrap_or(PLAIN);
            for geometry in node.nodes("geometry") {
                shape(geometry, at, color, out);
            }
        }
        kind => {
            let here = if kind == "Transform" {
                after(at, &turn(node))
            } else {
                *at
            };
            // Of the ways to show a thing from near to far, the nearest.
            let most = if kind == "LOD" { 1 } else { usize::MAX };
            for child in ["children", "level", "choice"]
                .into_iter()
                .flat_map(|f| node.nodes(f))
                .take(most)
            {
                put(child, &here, out, depth + 1);
            }
        }
    }
}

fn shape(node: &Node, at: &Turn, color: Rgba, out: &mut Builder) {
    let points: Vec<[f64; 3]> = node
        .nodes("coord")
        .first()
        .map(|c| {
            c.numbers("point")
                .chunks_exact(3)
                .map(|p| moved(at, [p[0], p[1], p[2]]))
                .collect()
        })
        .unwrap_or_default();
    let index = node.numbers("coordIndex");
    match node.kind.as_str() {
        "IndexedFaceSet" => {
            let tints: Vec<Rgba> = node
                .nodes("color")
                .first()
                .map(|c| {
                    c.numbers("color")
                        .chunks_exact(3)
                        .map(|c| [c[0], c[1], c[2], 1.].map(|v| (v.clamp(0., 1.) * 255.) as u8))
                        .collect()
                })
                .unwrap_or_default();
            let by_face = node.off("colorPerVertex");
            for (face, ring) in index.split(|i| *i < 0.).enumerate() {
                let ring: Vec<usize> = ring.iter().map(|i| *i as usize).collect();
                let tint = if by_face {
                    face
                } else {
                    ring.first().copied().unwrap_or(0)
                };
                let color = tints.get(tint).copied().unwrap_or(color);
                for k in 1..ring.len().saturating_sub(1) {
                    if let (Some(a), Some(b), Some(c)) = (
                        points.get(ring[0]),
                        points.get(ring[k]),
                        points.get(ring[k + 1]),
                    ) {
                        out.tri([*a, *b, *c], color);
                    }
                }
            }
        }
        "IndexedLineSet" => {
            for line in index.split(|i| *i < 0.) {
                let line = line.iter().filter_map(|i| points.get(*i as usize).copied());
                out.path(PathKind::Line(10), SOFT, false, line);
            }
        }
        "Box" => {
            let n = node.numbers("size");
            let half: [f64; 3] = std::array::from_fn(|i| n.get(i).copied().unwrap_or(2.) / 2.);
            let corner = |i: usize| {
                let side =
                    |bit: usize, k: usize| if i >> bit & 1 == 1 { half[k] } else { -half[k] };
                moved(at, [side(0, 0), side(1, 1), side(2, 2)])
            };
            for [a, b, c, d] in [
                [0, 2, 3, 1],
                [4, 5, 7, 6],
                [0, 1, 5, 4],
                [2, 6, 7, 3],
                [0, 4, 6, 2],
                [1, 3, 7, 5],
            ] {
                out.tri([corner(a), corner(b), corner(c)], color);
                out.tri([corner(a), corner(c), corner(d)], color);
            }
        }
        "Cylinder" | "Cone" | "Sphere" => round(node, at, color, out),
        _ => {}
    }
}

/// A cylinder, cone or sphere around the vertical axis.
fn round(node: &Node, at: &Turn, color: Rgba, out: &mut Builder) {
    use std::f64::consts::{PI, TAU};
    let of = |name: &str, or: f64| node.numbers(name).first().copied().unwrap_or(or);
    let half = of("height", 2.) / 2.;
    // The outline: distance from the axis, height.
    let side: Vec<(f64, f64)> = match node.kind.as_str() {
        "Cylinder" => {
            let r = of("radius", 1.);
            vec![(0., -half), (r, -half), (r, half), (0., half)]
        }
        "Cone" => vec![(0., -half), (of("bottomRadius", 1.), -half), (0., half)],
        _ => {
            let r = of("radius", 1.);
            (0..=12)
                .map(|i| {
                    let a = PI * f64::from(i) / 12.;
                    (r * a.sin(), -r * a.cos())
                })
                .collect()
        }
    };
    let steps = 32;
    let spot = |(r, y): (f64, f64), i: u32| {
        let a = TAU * f64::from(i) / f64::from(steps);
        moved(at, [r * a.sin(), y, r * a.cos()])
    };
    for pair in side.windows(2) {
        for i in 0..steps {
            let (a, b) = (spot(pair[0], i), spot(pair[0], i + 1));
            let (c, d) = (spot(pair[1], i + 1), spot(pair[1], i));
            if pair[0].0 > 0. {
                out.tri([a, b, c], color);
            }
            if pair[1].0 > 0. {
                out.tri([a, c, d], color);
            }
        }
    }
}
