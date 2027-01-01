//! DWG and DXF drawings: read by `acadrust`, which also works out blocks, layers, line types,
//! hatches, dimensions and solids. This turns what it makes into a [`Scene`]: lines, flat shapes
//! and triangles, with the letters of TrueType texts as shapes.

use std::collections::HashMap;
use std::path::{Path as FilePath, PathBuf};

use acadrust::entities::EntityType;
use acadrust::render::{self, CompileOptions, DrawPath};
use acadrust::types::Vector3;
use acadrust::{CadDocument, DwgReader, DxfReader};

use crate::scene::{Builder, PathKind, Rgba, dot, normal};
use crate::{Error, Scene};

/// The biggest file another drawing refers to that is read along with it.
const MAX_REFERENCE: u64 = 200 * 1024 * 1024;
/// How many drawings one may show inside it, and how deep they may refer to others.
const MAX_REFERENCES: usize = 64;
const MAX_DEPTH: usize = 4;

const fn point(p: Vector3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

/// Where a drawing another one refers to sits in it: turned and scaled, then moved.
#[derive(Clone, Copy)]
struct Place {
    rows: [[f64; 3]; 3],
    to: [f64; 3],
}

impl Place {
    const HERE: Self = Self {
        rows: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        to: [0.; 3],
    };

    /// The place of `insert`, for a drawing whose own base point is `base`.
    fn of(insert: &acadrust::entities::Insert, base: [f64; 3]) -> Self {
        let (sin, cos) = insert.rotation.sin_cos();
        let (x, y, z) = (insert.x_scale(), insert.y_scale(), insert.z_scale());
        let rows = [[cos * x, -sin * y, 0.], [sin * x, cos * y, 0.], [0., 0., z]];
        let at = point(insert.insert_point);
        let to = std::array::from_fn(|i| at[i] - dot(rows[i], base));
        Self { rows, to }
    }

    fn at(&self, p: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|i| dot(self.rows[i], p) + self.to[i])
    }

    /// This place inside `outer`.
    fn within(&self, outer: &Self) -> Self {
        let rows = std::array::from_fn(|i| {
            std::array::from_fn(|k| (0..3).map(|j| outer.rows[i][j] * self.rows[j][k]).sum())
        });
        Self {
            rows,
            to: outer.at(self.to),
        }
    }
}

/// A drawing worked out for display, and where it goes.
struct Sheet {
    drawn: render::Scene,
    place: Place,
}

/// Reads the drawing at `path`.
pub(crate) fn read(path: &FilePath, dxf: bool) -> Result<Scene, Error> {
    let doc = open(path, dxf)?;
    let mut sheets = Vec::new();
    let mut missing = 0;
    gather(&doc, path, Place::HERE, 0, &mut sheets, &mut missing);

    // A drawing has depth when a fair part of its faces isn't level: a few stray ones in a plan
    // don't make it a model.
    let (mut level, mut raised, mut lines) = (0_usize, 0_usize, 0_usize);
    for sheet in &sheets {
        lines += sheet.drawn.strokes.len();
        for fill in &sheet.drawn.fills {
            for t in fill.triangles.as_chunks::<3>().0 {
                match normal(t.map(|p| point(p).map(|c| c as f32))) {
                    Some(n) if n[2].abs() < 0.999 => raised += 1,
                    _ => level += 1,
                }
            }
        }
    }
    let flat = raised == 0 || (raised < 200 && raised * 20 < level + lines);
    let mut out = Builder {
        flat,
        ..Builder::default()
    };
    let mut letters = Letters::default();
    for sheet in &sheets {
        draw_sheet(sheet, flat, &mut letters, &mut out);
    }
    if out.is_empty() {
        return Err(Error::Nothing);
    }
    out.fact("cad_version", version_name(&format!("{:?}", doc.version)));
    out.fact("entities", crate::grouped(doc.entities().count() as u64));
    out.fact("layers", crate::grouped(doc.layers.len() as u64));
    if missing > 0 {
        out.fact("missing_references", crate::grouped(missing));
    }
    let mut scene = out.finish();
    if let Some([w, h, _]) = scene.size() {
        scene.facts.push((
            "size".to_owned(),
            format!("{} × {}", crate::number(w), crate::number(h)),
        ));
    }
    Ok(scene)
}

/// Works out `doc`, and the drawings it shows inside it, where they can be found.
fn gather(
    doc: &CadDocument,
    path: &FilePath,
    place: Place,
    depth: usize,
    sheets: &mut Vec<Sheet>,
    missing: &mut u64,
) {
    let options = CompileOptions {
        font_dirs: font_dirs(),
        resource_dirs: path
            .parent()
            .map(FilePath::to_path_buf)
            .into_iter()
            .collect(),
        ..CompileOptions::default()
    };
    let drawn = render::compile(doc, &options);
    let inserts: Vec<_> = drawn
        .skipped
        .iter()
        .filter(|s| s.reason == "unresolved xref")
        .filter_map(|s| match doc.get_entity(s.source.handle)? {
            EntityType::Insert(insert) if s.source.insert_path.is_empty() => Some(insert),
            _ => None,
        })
        .collect();
    sheets.push(Sheet { drawn, place });
    for insert in inserts {
        let found = (depth < MAX_DEPTH && sheets.len() < MAX_REFERENCES)
            .then(|| {
                let record = doc.block_records.get(&insert.block_name)?;
                reference(&record.xref_path, path)
            })
            .flatten();
        let dxf = |f: &FilePath| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("dxf"));
        let Some((file, inner)) = found.and_then(|f| Some((f.clone(), open(&f, dxf(&f)).ok()?)))
        else {
            *missing += 1;
            continue;
        };
        let base = point(inner.header.model_space_insertion_base);
        let inside = Place::of(insert, base).within(&place);
        gather(&inner, &file, inside, depth + 1, sheets, missing);
    }
}

fn draw_sheet(sheet: &Sheet, flat: bool, letters: &mut Letters, out: &mut Builder) {
    let at = |p: Vector3| {
        let p = sheet.place.at(point(p));
        [p[0], p[1], if flat { 0. } else { p[2] }]
    };
    for fill in &sheet.drawn.fills {
        // A mask in the ground's color, to keep what is under a text from showing.
        if fill.background && flat {
            continue;
        }
        let color = colored(fill.style.rgb, fill.style.opacity);
        if flat {
            let points = fill.triangles.iter().map(|p| at(*p));
            out.path(PathKind::Fill, color, fill.style.aci7, points);
            continue;
        }
        for (i, t) in fill.triangles.as_chunks::<3>().0.iter().enumerate() {
            let rgb = fill.vertex_rgb.get(i * 3).copied();
            let color = rgb.map_or(color, |c| colored(c, fill.style.opacity));
            out.tri(t.map(at), seen(color));
        }
    }
    let px_per_mm = sheet.drawn.model_lineweight_px_per_mm;
    for stroke in &sheet.drawn.strokes {
        // Lines without an end say nothing about the drawing's size.
        if stroke.path == DrawPath::Infinite {
            continue;
        }
        let style = &stroke.style;
        // At the scale AutoCAD draws widths on screen, but never as a bar over the drawing.
        let width = if style.cosmetic {
            10.
        } else {
            (style.lineweight_mm * px_per_mm * 5.).clamp(10., 50.)
        };
        let mut points: Vec<[f64; 3]> = stroke.points.iter().map(|p| at(*p)).collect();
        if stroke.closed && points.len() > 2 {
            points.push(points[0]);
        }
        let color = colored(style.rgb, style.opacity);
        out.path(PathKind::Line(width as u16), color, style.aci7, points);
    }
    for run in &sheet.drawn.glyphs {
        letters.write(
            &Run {
                text: &run.text,
                font: &run.font_path,
                anchor: point(run.anchor),
                axes: [point(run.axis_x), point(run.axis_y)],
                height: run.height,
                wide: run.width_factor.abs(),
                align: (run.horizontal, run.vertical),
                lean: run.oblique.tan(),
                flip: (run.backward, run.upside_down),
                color: colored(run.rgb, run.opacity),
                contrast: run.aci7,
            },
            &sheet.place,
            flat,
            out,
        );
    }
}

fn open(path: &FilePath, dxf: bool) -> Result<CadDocument, Error> {
    let failed = |e: acadrust::DxfError| Error::Unreadable(e.to_string());
    if dxf {
        DxfReader::from_file(path)
            .map_err(failed)?
            .read()
            .map_err(failed)
    } else {
        DwgReader::from_file(path)
            .map_err(failed)?
            .read()
            .map_err(failed)
    }
}

/// The file a drawing refers to as `saved`: there, or beside the drawing.
fn reference(saved: &str, from: &FilePath) -> Option<PathBuf> {
    let folder = from.parent()?;
    let saved = saved.replace('\\', "/");
    let name = saved.rsplit('/').next().filter(|n| !n.is_empty())?;
    // A path to a server that is not there would hold the preview up for long.
    let whole = (!saved.starts_with("//")).then(|| folder.join(saved.trim_start_matches("./")));
    [Some(folder.join(name)), whole]
        .into_iter()
        .flatten()
        .find(|p| {
            p != from && std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() <= MAX_REFERENCE)
        })
}

/// Where fonts are: the system's, the user's, and those of a CAD program.
fn font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let env = |name: &str| std::env::var_os(name).map(PathBuf::from);
    if let Some(windows) = env("SystemRoot") {
        dirs.push(windows.join("Fonts"));
    }
    if let Some(local) = env("LOCALAPPDATA") {
        dirs.push(local.join(r"Microsoft\Windows\Fonts"));
    }
    for programs in ["ProgramFiles", "ProgramFiles(x86)"] {
        let Some(autodesk) = env(programs).map(|p| p.join("Autodesk")) else {
            continue;
        };
        let Ok(entries) = std::fs::read_dir(autodesk) else {
            continue;
        };
        dirs.extend(
            entries
                .flatten()
                .map(|e| e.path().join("Fonts"))
                .filter(|p| p.is_dir()),
        );
    }
    if cfg!(not(windows)) {
        collect_dirs(FilePath::new("/usr/share/fonts"), 4, &mut dirs);
    }
    dirs
}

fn collect_dirs(dir: &FilePath, deep: u8, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    out.push(dir.to_path_buf());
    if deep > 0 {
        for entry in entries.flatten().filter(|e| e.path().is_dir()) {
            collect_dirs(&entry.path(), deep - 1, out);
        }
    }
}

fn colored(rgb: [u8; 3], opacity: f32) -> Rgba {
    let a = (opacity.clamp(0., 1.) * 255.).round() as u8;
    [rgb[0], rgb[1], rgb[2], a]
}

/// Surfaces in the drawing's pure white or black would show no shape.
fn seen(c: Rgba) -> Rgba {
    let (low, high) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    if low > 235 {
        [214, 216, 220, c[3]]
    } else if high < 30 {
        [88, 92, 98, c[3]]
    } else {
        c
    }
}

/// AutoCAD's name for a file version (`AC1032`).
fn version_name(code: &str) -> String {
    let year = match code {
        "AC1009" => "R12",
        "AC1012" => "R13",
        "AC1014" => "R14",
        "AC1015" => "2000",
        "AC1018" => "2004",
        "AC1021" => "2007",
        "AC1024" => "2010",
        "AC1027" => "2013",
        "AC1032" => "2018",
        _ => return code.to_owned(),
    };
    format!("AutoCAD {year} ({code})")
}

/// The shape of a letter: triangles in parts of the font's em, and how far the next one is.
pub(crate) type Letter = (Vec<[f64; 2]>, f64);

/// A line of text set in a TrueType font.
struct Run<'a> {
    text: &'a str,
    font: &'a FilePath,
    anchor: [f64; 3],
    /// Along the line, and up from it
    axes: [[f64; 3]; 2],
    /// Of a capital
    height: f64,
    wide: f64,
    align: (u8, u8),
    lean: f64,
    flip: (bool, bool),
    color: Rgba,
    contrast: bool,
}

/// A font read, and the letters of it worked out so far.
struct Font {
    bytes: Vec<u8>,
    made: HashMap<char, Letter>,
    /// The height of a capital in parts of the em
    capital: f64,
}

/// Letters of TrueType fonts as triangles, each worked out once.
#[derive(Default)]
struct Letters {
    fonts: HashMap<PathBuf, Option<Font>>,
}

impl Letters {
    fn write(&mut self, run: &Run<'_>, place: &Place, flat: bool, out: &mut Builder) {
        let font = self
            .fonts
            .entry(run.font.to_path_buf())
            .or_insert_with(|| Font::open(run.font));
        let Some(font) = font else { return };
        let Ok(face) = ttf_parser::Face::parse(&font.bytes, 0) else {
            return;
        };
        let size = run.height / font.capital;
        let wide = size * run.wide.max(1e-6);
        let mut pen = 0.;
        let mut shape: Vec<[f64; 2]> = Vec::new();
        for c in run.text.chars() {
            let (triangles, advance) = font.made.entry(c).or_insert_with(|| letter(&face, c));
            shape.extend(triangles.iter().map(|p| [(pen + p[0]) * wide, p[1] * size]));
            pen += *advance;
        }
        let width = pen * wide;
        let left = match run.align.0 {
            1 | 4 => -width / 2.,
            2 => -width,
            _ => 0.,
        };
        let below = match run.align.1 {
            2 | 4 => -run.height / 2.,
            3 => -run.height,
            _ => 0.,
        };
        let placed = shape.into_iter().map(|[x, y]| {
            let (mut x, mut y) = (x + left, y + below);
            if run.flip.0 {
                x = -x;
            }
            if run.flip.1 {
                y = -y;
            }
            let along = x + y * run.lean;
            let p = place.at(std::array::from_fn(|i| {
                run.anchor[i] + run.axes[0][i] * along + run.axes[1][i] * y
            }));
            [p[0], p[1], if flat { 0. } else { p[2] }]
        });
        out.path(PathKind::Fill, run.color, run.contrast, placed);
    }
}

impl Font {
    fn open(path: &FilePath) -> Option<Self> {
        let bytes = std::fs::read(path).ok()?;
        let face = ttf_parser::Face::parse(&bytes, 0).ok()?;
        let em = f64::from(face.units_per_em()).max(1.);
        let capital = glyph_of(&face, 'H')
            .and_then(|id| face.glyph_bounding_box(id))
            .map(|b| f64::from(b.y_max) / em)
            .or_else(|| face.capital_height().map(|h| f64::from(h) / em))
            .filter(|h| (0.3..1.2).contains(h))
            .unwrap_or(0.716);
        Some(Self {
            bytes,
            made: HashMap::new(),
            capital,
        })
    }
}

/// The glyph of `c`. Symbol fonts (and the old Vietnamese ones) keep their letters 0xF000 up.
pub(crate) fn glyph_of(face: &ttf_parser::Face<'_>, c: char) -> Option<ttf_parser::GlyphId> {
    face.glyph_index(c).or_else(|| {
        let code = u32::from(c);
        let tables = face.tables().cmap?.subtables;
        tables.into_iter().find_map(|t| {
            (code < 0x100)
                .then(|| t.glyph_index(0xF000 + code).or_else(|| t.glyph_index(code)))
                .flatten()
        })
    })
}

/// A letter as triangles, and how far the next one stands, in parts of the em.
pub(crate) fn letter(face: &ttf_parser::Face<'_>, c: char) -> Letter {
    let em = f64::from(face.units_per_em()).max(1.);
    let Some(id) = glyph_of(face, c) else {
        return (Vec::new(), 0.5);
    };
    let advance = f64::from(face.glyph_hor_advance(id).unwrap_or(0)) / em;
    (shape_of(face, id), advance)
}

/// A glyph as triangles, in parts of the em.
pub(crate) fn shape_of(face: &ttf_parser::Face<'_>, id: ttf_parser::GlyphId) -> Vec<[f64; 2]> {
    let em = f64::from(face.units_per_em()).max(1.);
    let mut outline = Outline::default();
    face.outline_glyph(id, &mut outline);
    let mut rings = outline.rings;
    rings.retain(|r| r.len() >= 3);
    // A letter may be put together of parts that lie over one another; which way round a ring
    // goes tells a part from a hole. Each hole is cut from the smallest part around it.
    let turn = |r: &[[f64; 2]]| {
        (0..r.len())
            .map(|i| {
                let (a, b) = (r[i], r[(i + 1) % r.len()]);
                a[0] * b[1] - b[0] * a[1]
            })
            .sum::<f64>()
    };
    let Some(way) = rings
        .iter()
        .map(|r| turn(r))
        .max_by(|a, b| a.abs().total_cmp(&b.abs()))
    else {
        return Vec::new();
    };
    let (mut parts, holes): (Vec<_>, Vec<_>) = rings.into_iter().partition(|r| turn(r) * way >= 0.);
    parts.sort_by(|a, b| turn(a).abs().total_cmp(&turn(b).abs()));
    let mut groups: Vec<Vec<Vec<[f64; 2]>>> = parts.into_iter().map(|p| vec![p]).collect();
    for hole in holes {
        if let Some(group) = groups.iter_mut().find(|g| inside(hole[0], &g[0])) {
            group.push(hole);
        }
    }
    groups
        .iter()
        .flat_map(|g| filled(g))
        .map(|p| [p[0] / em, p[1] / em])
        .collect()
}

fn inside(p: [f64; 2], ring: &[[f64; 2]]) -> bool {
    let mut within = false;
    let mut last = ring[ring.len() - 1];
    for &next in ring {
        if (next[1] > p[1]) != (last[1] > p[1])
            && p[0] < (last[0] - next[0]) * (p[1] - next[1]) / (last[1] - next[1]) + next[0]
        {
            within = !within;
        }
        last = next;
    }
    within
}

/// Triangles covering closed rings: a ring inside another one is a hole in it, and a ring inside
/// that hole is filled again.
pub(crate) fn filled(rings: &[Vec<[f64; 2]>]) -> Vec<[f64; 2]> {
    // How many rings each is in, and the smallest of them.
    let area = |r: &[[f64; 2]]| {
        let mut sum = 0.;
        let mut last = r[r.len() - 1];
        for &p in r {
            sum += last[0] * p[1] - p[0] * last[1];
            last = p;
        }
        (sum / 2.).abs()
    };
    let areas: Vec<f64> = rings.iter().map(|r| area(r)).collect();
    let around: Vec<Vec<usize>> = (0..rings.len())
        .map(|i| {
            (0..rings.len())
                .filter(|&k| k != i && areas[k] > areas[i] && inside(rings[i][0], &rings[k]))
                .collect()
        })
        .collect();
    let mut out = Vec::new();
    for (i, ring) in rings.iter().enumerate() {
        if around[i].len() % 2 == 1 {
            continue;
        }
        let mut flat: Vec<[f64; 2]> = ring.clone();
        let mut holes = Vec::new();
        for (k, hole) in rings.iter().enumerate() {
            let owner = around[k]
                .iter()
                .copied()
                .min_by(|a, b| areas[*a].total_cmp(&areas[*b]));
            if around[k].len() == around[i].len() + 1 && owner == Some(i) {
                holes.push(u32::try_from(flat.len()).unwrap_or(u32::MAX));
                flat.extend(hole);
            }
        }
        let mut corners: Vec<u32> = Vec::new();
        earcut::Earcut::new().earcut(flat.iter().copied(), &holes, &mut corners);
        out.extend(corners.into_iter().map(|v| flat[v as usize]));
    }
    out
}

/// A letter's outline as straight steps.
#[derive(Default)]
struct Outline {
    rings: Vec<Vec<[f64; 2]>>,
}

impl Outline {
    fn last(&self) -> [f64; 2] {
        self.rings
            .last()
            .and_then(|r| r.last())
            .copied()
            .unwrap_or_default()
    }

    fn to(&mut self, p: [f64; 2]) {
        if let Some(ring) = self.rings.last_mut()
            && ring.last() != Some(&p)
        {
            ring.push(p);
        }
    }
}

impl ttf_parser::OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.rings.push(vec![[f64::from(x), f64::from(y)]]);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.to([f64::from(x), f64::from(y)]);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let a = self.last();
        let (b, c) = ([x1, y1].map(f64::from), [x, y].map(f64::from));
        for step in 1..=5 {
            let t = f64::from(step) / 5.;
            let s = 1. - t;
            self.to(std::array::from_fn(|i| {
                a[i] * s * s + 2. * b[i] * s * t + c[i] * t * t
            }));
        }
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let a = self.last();
        let [b, c, d] = [[x1, y1], [x2, y2], [x, y]].map(|p| p.map(f64::from));
        for step in 1..=6 {
            let t = f64::from(step) / 6.;
            let s = 1. - t;
            self.to(std::array::from_fn(|i| {
                a[i] * s * s * s + 3. * b[i] * s * s * t + 3. * c[i] * s * t * t + d[i] * t * t * t
            }));
        }
    }

    fn close(&mut self) {
        // Said again at its start, a point would leave a side with no length.
        if let Some(ring) = self.rings.last_mut()
            && ring.len() > 1
            && ring.first() == ring.last()
        {
            ring.pop();
        }
    }
}
