//! Building models (`.ifc`): every element's body, put together from the shapes the file
//! describes it by, with its openings cut out and its color.

use std::collections::{HashMap, HashSet};
use std::f64::consts::{PI, TAU};
use std::path::Path;
use std::rc::Rc;

use crate::brep::Shapes;
use crate::geo::{Body, P2, P3, Place, add, pushed, without};
use crate::scene::{Builder, Rgba, dot, unit};
use crate::step::{File, Record, Val};
use crate::{Error, PLAIN, Scene};

/// Openings cut out of one element; more are left closed.
const MOST_OPENINGS: usize = 60;

/// An element: what it is, where, and its shape's record.
struct Element {
    id: u32,
    kind: String,
    place: Option<u32>,
    shape: u32,
}

/// What the whole file says about its elements.
#[derive(Default)]
struct Ties {
    /// The style of a shape
    styles: HashMap<u32, u32>,
    /// The material of an element or its type
    materials: HashMap<u32, u32>,
    /// The type of an element
    types: HashMap<u32, u32>,
    /// A material's own style
    looks: HashMap<u32, Rgba>,
    /// The openings in an element
    openings: HashMap<u32, Vec<u32>>,
    /// Colors of a mesh's faces
    maps: HashMap<u32, u32>,
}

/// Bodies with their own colors, or the element's.
type Parts = Rc<Vec<(Body, Option<Rgba>)>>;

struct Reader<'f> {
    shapes: Shapes<'f>,
    file: &'f File,
    ties: &'f Ties,
    made: HashMap<u32, Parts>,
    places: HashMap<u32, Place>,
}

pub(crate) fn read(path: &Path) -> Result<Scene, Error> {
    let mut bytes = std::fs::read(path)?;
    if bytes.starts_with(b"PK") {
        bytes = unzipped(bytes)?;
    }
    let file = File::open(bytes).ok_or_else(|| Error::Unreadable("not an IFC file".into()))?;
    let mut ties = Ties::default();
    let mut elements = Vec::new();
    let mut angle = 1.;
    let mut metres = 1.;
    let mut counts: HashMap<String, u64> = HashMap::new();
    let mut looks = Vec::new();
    for &id in &file.order {
        let name = file.name(id);
        match name.as_str() {
            "STYLEDITEM" => {
                if let Some(r) = file.get(id)
                    && let Some(item) = r.id(0)
                {
                    ties.styles.insert(item, id);
                }
            }
            "RELASSOCIATESMATERIAL" => {
                if let Some(r) = file.get(id)
                    && let Some(material) = r.id(5)
                {
                    for object in r.arg(4).ids() {
                        ties.materials.insert(object, material);
                    }
                }
            }
            "RELDEFINESBYTYPE" => {
                if let Some(r) = file.get(id)
                    && let Some(kind) = r.id(5)
                {
                    for object in r.arg(4).ids() {
                        ties.types.insert(object, kind);
                    }
                }
            }
            "RELVOIDSELEMENT" => {
                if let Some(r) = file.get(id)
                    && let (Some(host), Some(hole)) = (r.id(4), r.id(5))
                {
                    ties.openings.entry(host).or_default().push(hole);
                }
            }
            "MATERIALDEFINITIONREPRESENTATION" => looks.push(id),
            "INDEXEDCOLOURMAP" => {
                if let Some(to) = file.get(id).and_then(|r| r.id(0)) {
                    ties.maps.insert(to, id);
                }
            }
            "UNITASSIGNMENT" => (metres, angle) = units(&file, id).unwrap_or((metres, angle)),
            _ if shapeless(&name) => {}
            _ => {
                let Some(r) = file.get(id) else { continue };
                let Some(shape) = r.id(6) else { continue };
                if file.name(shape) != "PRODUCTDEFINITIONSHAPE" {
                    continue;
                }
                *counts.entry(name.clone()).or_default() += 1;
                elements.push(Element {
                    id,
                    kind: name,
                    place: r.id(5),
                    shape,
                });
            }
        }
    }
    for id in looks {
        let Some(r) = file.get(id) else { continue };
        let Some(material) = r.id(3) else { continue };
        let color = r.arg(2).ids().into_iter().find_map(|rep| {
            let items = file.get(rep)?.arg(3).ids();
            items.into_iter().find_map(|i| color_in(&file, i, 0))
        });
        if let Some(color) = color {
            ties.looks.insert(material, color);
        }
    }

    // Elements are worked out side by side; what several share is made once in each part.
    let n = std::thread::available_parallelism()
        .map_or(4, usize::from)
        .clamp(1, 12);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut made: Vec<(usize, Vec<(Body, Rgba)>)> = std::thread::scope(|s| {
        let jobs: Vec<_> = (0..n)
            .map(|_| {
                let work = || {
                    let mut reader = Reader {
                        shapes: Shapes { file: &file, angle },
                        file: &file,
                        ties: &ties,
                        made: HashMap::new(),
                        places: HashMap::new(),
                    };
                    let mut out = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(element) = elements.get(i) else {
                            return out;
                        };
                        let parts = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            reader.element(element)
                        }));
                        out.push((i, parts.unwrap_or_default()));
                    }
                };
                std::thread::Builder::new()
                    .stack_size(32 * 1024 * 1024)
                    .spawn_scoped(s, work)
            })
            .collect();
        jobs.into_iter()
            .flatten()
            .filter_map(|j| j.join().ok())
            .flatten()
            .collect()
    });
    made.sort_by_key(|(i, _)| *i);
    let mut out = Builder::default();
    for (body, color) in made.into_iter().flat_map(|(_, parts)| parts) {
        out.mesh(body.points, body.tris, color);
    }
    if out.is_empty() {
        return Err(Error::Nothing);
    }
    let words = |v: Option<Vec<Val>>| -> Vec<String> {
        v.into_iter()
            .flatten()
            .map(|v| match &v {
                Val::List(l) => l.first().map(|t| t.text().to_owned()).unwrap_or_default(),
                v => v.text().to_owned(),
            })
            .collect()
    };
    if let Some(schema) = words(file.header("FILE_SCHEMA")).first() {
        out.fact("schema", schema.as_str());
    }
    if let Some(program) = words(file.header("FILE_NAME")).get(5)
        && !program.is_empty()
    {
        out.fact("application", program.as_str());
    }
    let mut counts: Vec<(String, u64)> = counts.into_iter().collect();
    counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let total: u64 = counts.iter().map(|c| c.1).sum();
    out.fact("elements", crate::grouped(total));
    for (kind, n) in counts.into_iter().take(12) {
        out.fact(&format!("={}", shown(&kind)), crate::grouped(n));
    }
    let mut scene = crate::mesh::finish(out, true)?;
    if let Some(size) = scene.size()
        && let Some(fact) = scene.facts.iter_mut().find(|f| f.0 == "size")
    {
        let [w, d, h] = size.map(|c| crate::number(c * metres));
        fact.1 = format!("{w} × {d} × {h} m");
    }
    Ok(scene)
}

fn unzipped(bytes: Vec<u8>) -> Result<Vec<u8>, Error> {
    use std::io::Read as _;
    let bad = |e: zip::result::ZipError| Error::Unreadable(e.to_string());
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(bad)?;
    let mut out = Vec::new();
    zip.by_index(0)
        .map_err(bad)?
        .take(4 << 30)
        .read_to_end(&mut out)?;
    Ok(out)
}

/// `IfcWall` for `WALL`.
fn shown(kind: &str) -> String {
    let words = [
        "STANDARD",
        "CASE",
        "ELEMENT",
        "ASSEMBLY",
        "BUILDING",
        "PROXY",
        "WALL",
        "SLAB",
        "BEAM",
        "COLUMN",
        "MEMBER",
        "PLATE",
        "FASTENER",
        "MECHANICAL",
        "REINFORCING",
        "BAR",
        "MESH",
        "FOOTING",
        "STAIR",
        "FLIGHT",
        "RAILING",
        "RAMP",
        "ROOF",
        "COVERING",
        "CURTAIN",
        "DOOR",
        "WINDOW",
        "FURNISHING",
        "FURNITURE",
        "DISTRIBUTION",
        "FLOW",
        "SEGMENT",
        "FITTING",
        "TERMINAL",
        "PILE",
        "SITE",
        "PIPE",
        "DUCT",
        "CABLE",
        "CARRIER",
        "DISCRETE",
        "ACCESSORY",
        "GEOGRAPHIC",
        "CIVIL",
        "TENDON",
        "VALVE",
        "CONTROL",
        "CONTROLLER",
        "PART",
    ];
    let (mut out, mut rest) = ("Ifc".to_owned(), kind);
    while !rest.is_empty() {
        let word = words
            .iter()
            .filter(|w| rest.starts_with(**w))
            .max_by_key(|w| w.len());
        let n = word.map_or(rest.len(), |w| w.len());
        let (word, after) = rest.split_at(n);
        let mut letters = word.chars();
        out.extend(letters.next());
        out.push_str(&letters.as_str().to_ascii_lowercase());
        rest = after;
    }
    out
}

/// Records that are no element anyone sees.
fn shapeless(name: &str) -> bool {
    matches!(
        name,
        "CARTESIANPOINT"
            | "DIRECTION"
            | "POLYLOOP"
            | "FACE"
            | "FACEOUTERBOUND"
            | "FACEBOUND"
            | "PROPERTYSINGLEVALUE"
            | "AXIS2PLACEMENT3D"
            | "LOCALPLACEMENT"
            | "SHAPEREPRESENTATION"
            | "OPENINGELEMENT"
            | "OPENINGSTANDARDCASE"
            | "VOIDINGFEATURE"
            | "SPACE"
            | "SPATIALZONE"
            | "ANNOTATION"
            | "GRID"
            | "VIRTUALELEMENT"
            | "ALIGNMENT"
            | "ALIGNMENTSEGMENT"
            | "REFERENT"
            | "POSITIONINGELEMENT"
            | "STRUCTURALCURVEMEMBER"
            | "STRUCTURALSURFACEMEMBER"
            | "STRUCTURALPOINTCONNECTION"
    ) || name.starts_with("REL")
        || name.starts_with("PROPERTY")
        || name.starts_with("QUANTITY")
}

/// The file's length in metres and its angle in radians.
fn units(file: &File, id: u32) -> Option<(f64, f64)> {
    let (mut metres, mut angle) = (1., 1.);
    for unit in file.get(id)?.arg(0).ids() {
        let Some(r) = file.get(unit) else { continue };
        let prefix = match r.arg(2).text() {
            "MILLI" => 1e-3,
            "CENTI" => 1e-2,
            "DECI" => 0.1,
            "KILO" => 1e3,
            _ => 1.,
        };
        match (r.name.as_str(), r.arg(1).text()) {
            ("SIUNIT", "LENGTHUNIT") => metres = prefix,
            ("CONVERSIONBASEDUNIT", "PLANEANGLEUNIT") => angle = PI / 180.,
            ("CONVERSIONBASEDUNIT", "LENGTHUNIT") => {
                let name = r.arg(2).text().to_ascii_uppercase();
                metres = if name.contains("INCH") {
                    0.0254
                } else if name.contains("FOOT") {
                    0.3048
                } else {
                    1.
                };
            }
            _ => {}
        }
    }
    Some((metres, angle))
}

/// The first color a style leads to, with how clear it is.
pub(crate) fn color_in(file: &File, id: u32, deep: u8) -> Option<Rgba> {
    if deep > 9 {
        return None;
    }
    let r = file.get(id)?;
    if r.name == "COLOURRGB" {
        let c = |i: usize| (r.num(1 + i).unwrap_or(0.5).clamp(0., 1.) * 255.).round() as u8;
        return Some([c(0), c(1), c(2), 255]);
    }
    if r.name == "DRAUGHTINGPREDEFINEDCOLOUR" {
        return Some(match r.arg(0).text() {
            "red" => [200, 40, 40, 255],
            "green" => [40, 160, 60, 255],
            "blue" => [50, 80, 200, 255],
            "yellow" => [220, 200, 40, 255],
            "magenta" => [190, 60, 190, 255],
            "cyan" => [40, 180, 200, 255],
            "black" => [60, 62, 66, 255],
            _ => [230, 230, 230, 255],
        });
    }
    // What a styled item is the style of isn't its style.
    let own = usize::from(r.name == "STYLEDITEM" && file.lead == 0);
    let seen = |v: &Val| -> Vec<u32> { v.id().map_or_else(|| v.ids(), |id| vec![id]) };
    let refs: Vec<u32> = if r.name.ends_with("STYLEDITEM") && file.lead == 1 {
        r.arg(1).ids()
    } else {
        r.args[own.min(r.args.len())..]
            .iter()
            .flat_map(seen)
            .collect()
    };
    let mut color = refs
        .into_iter()
        .filter(|next| {
            !matches!(
                file.name(*next).as_str(),
                "CURVESTYLE" | "FILLAREASTYLEHATCHING"
            )
        })
        .find_map(|next| color_in(file, next, deep + 1))?;
    if matches!(
        r.name.as_str(),
        "SURFACESTYLERENDERING" | "SURFACESTYLESHADING"
    ) && let Some(clear) = r.num(1)
        && clear > 0.02
    {
        color[3] = ((1. - clear).clamp(0.12, 1.) * 255.) as u8;
    }
    Some(color)
}

/// The color of an element whose file gives none, by what it is.
fn usual(kind: &str) -> Rgba {
    match kind {
        k if k.starts_with("WALL") => [214, 207, 194, 255],
        k if k.starts_with("SLAB") => [176, 178, 180, 255],
        k if k.starts_with("ROOF") => [170, 98, 80, 255],
        k if k.starts_with("WINDOW") || k.starts_with("CURTAIN") => [150, 190, 214, 120],
        k if k.starts_with("DOOR") => [160, 122, 84, 255],
        k if k.starts_with("BEAM") || k.starts_with("MEMBER") => [96, 130, 172, 255],
        k if k.starts_with("COLUMN") => [120, 142, 168, 255],
        k if k.starts_with("PLATE") => [140, 156, 176, 255],
        k if k.starts_with("FOOTING") || k.starts_with("PILE") => [150, 148, 142, 255],
        k if k.starts_with("REINFORCING") => [150, 84, 60, 255],
        k if k.starts_with("RAILING") || k.starts_with("MECHANICALFASTENER") => {
            [120, 124, 130, 255]
        }
        k if k.starts_with("FURNI") => [176, 140, 100, 255],
        k if k.starts_with("SITE") || k.starts_with("GEOGRAPHIC") => [132, 154, 110, 255],
        k if k.starts_with("FLOW") || k.starts_with("PIPE") || k.starts_with("DUCT") => {
            [112, 160, 150, 255]
        }
        _ => PLAIN,
    }
}

impl Reader<'_> {
    fn element(&mut self, e: &Element) -> Vec<(Body, Rgba)> {
        let place = e
            .place
            .and_then(|p| self.place(p, 0))
            .unwrap_or(Place::HERE);
        let mut parts: Vec<(Body, Option<Rgba>)> = self
            .shape(e.shape)
            .iter()
            .map(|(body, color)| (body.placed(&place), *color))
            .collect();
        let openings = self.ties.openings.get(&e.id).cloned().unwrap_or_default();
        for hole in openings.into_iter().take(MOST_OPENINGS) {
            let Some(r) = self.file.get(hole) else {
                continue;
            };
            let Some(shape) = r.id(6) else { continue };
            let place = r
                .id(5)
                .and_then(|p| self.place(p, 0))
                .unwrap_or(Place::HERE);
            let holes: Vec<Body> = self
                .shape(shape)
                .iter()
                .map(|(b, _)| b.placed(&place))
                .collect();
            for hole in &holes {
                for (body, _) in &mut parts {
                    *body = without(body, hole, false);
                }
            }
        }
        let color = self.look(e);
        parts
            .into_iter()
            .filter(|(b, _)| !b.tris.is_empty())
            .map(|(b, c)| (b, c.unwrap_or(color)))
            .collect()
    }

    /// The color an element has from its material, or from what it is.
    fn look(&self, e: &Element) -> Rgba {
        let of = |id: &u32| self.ties.materials.get(id);
        let material = of(&e.id).or_else(|| self.ties.types.get(&e.id).and_then(of));
        material
            .and_then(|m| self.material(*m, 0))
            .unwrap_or_else(|| usual(&e.kind))
    }

    fn material(&self, id: u32, deep: u8) -> Option<Rgba> {
        if let Some(color) = self.ties.looks.get(&id) {
            return Some(*color);
        }
        if deep > 5 {
            return None;
        }
        let r = self.file.get(id)?;
        let refs = r
            .args
            .iter()
            .flat_map(|v| v.id().map_or_else(|| v.ids(), |id| vec![id]));
        refs.filter(|id| self.file.name(*id).starts_with("MATERIAL"))
            .find_map(|id| self.material(id, deep + 1))
    }

    fn place(&mut self, id: u32, deep: u16) -> Option<Place> {
        if let Some(place) = self.places.get(&id) {
            return Some(*place);
        }
        let r = self.file.get(id)?;
        if r.name != "LOCALPLACEMENT" || deep > 200 {
            return None;
        }
        let own = r
            .id(1)
            .and_then(|p| self.shapes.place(p))
            .unwrap_or(Place::HERE);
        let place = match r.id(0).and_then(|p| self.place(p, deep + 1)) {
            Some(outer) => own.within(&outer),
            None => own,
        };
        self.places.insert(id, place);
        Some(place)
    }

    /// The bodies of an element's shape, where the element is.
    fn shape(&mut self, id: u32) -> Parts {
        if let Some(parts) = self.made.get(&id) {
            return Rc::clone(parts);
        }
        let mut out = Vec::new();
        if let Some(r) = self.file.get(id) {
            let reps: Vec<Record> = r
                .arg(2)
                .ids()
                .into_iter()
                .filter_map(|id| self.file.get(id))
                .collect();
            let body =
                |r: &Record| matches!(r.arg(1).text(), "Body" | "Facetation" | "Tessellation");
            let other = |r: &Record| {
                !matches!(
                    r.arg(1).text(),
                    "Axis"
                        | "Box"
                        | "FootPrint"
                        | "Annotation"
                        | "Clearance"
                        | "Profile"
                        | "Plan"
                        | "SurveyPoints"
                        | "Lighting"
                        | "CoG"
                        | "Reference"
                )
            };
            let solid = reps.iter().any(body);
            for rep in reps
                .iter()
                .filter(|r| if solid { body(r) } else { other(r) })
            {
                for item in rep.arg(3).ids() {
                    out.extend(self.item(item, 0).iter().cloned());
                }
            }
        }
        let parts = Rc::new(out);
        self.made.insert(id, Rc::clone(&parts));
        parts
    }

    fn item(&mut self, id: u32, deep: u8) -> Parts {
        if let Some(parts) = self.made.get(&id) {
            return Rc::clone(parts);
        }
        if deep > 24 {
            return Parts::default();
        }
        let mut parts = self.make(id, deep).unwrap_or_default();
        let style = self.ties.styles.get(&id).copied();
        if let Some(color) = style.and_then(|s| color_in(self.file, s, 0)) {
            for (_, c) in &mut parts {
                c.get_or_insert(color);
            }
        }
        let parts = Rc::new(parts);
        self.made.insert(id, Rc::clone(&parts));
        parts
    }

    /// One body of all an item's parts.
    fn whole(&mut self, id: u32, deep: u8) -> Body {
        let mut body = Body::default();
        for (part, _) in self.item(id, deep).iter() {
            body.join(part);
        }
        body
    }

    fn make(&mut self, id: u32, deep: u8) -> Option<Vec<(Body, Option<Rgba>)>> {
        let r = self.file.get(id)?;
        let one = |body: Body| Some(vec![(body, None)]);
        let placed = |this: &Self, i: usize, body: &Body| {
            let place = r.id(i).and_then(|p| this.shapes.place(p));
            body.placed(&place.unwrap_or(Place::HERE))
        };
        match r.name.as_str() {
            "EXTRUDEDAREASOLID" | "EXTRUDEDAREASOLIDTAPERED" => {
                let way = unit(self.shapes.point(r.id(2)?)?)?;
                let way = way.map(|c| c * r.num(3).unwrap_or(0.));
                let mut body = Body::default();
                for rings in self.shapes.profiles(r.id(0)?, 0) {
                    body.join(&pushed(&rings, way));
                }
                one(placed(self, 1, &body))
            }
            "REVOLVEDAREASOLID" | "REVOLVEDAREASOLIDTAPERED" => {
                let axis = self.shapes.place(r.id(2)?)?;
                let sweep = r.num(3)? * self.shapes.angle;
                let mut body = Body::default();
                for rings in self.shapes.profiles(r.id(0)?, 0) {
                    body.join(&turned(&rings, &axis, sweep));
                }
                one(placed(self, 1, &body))
            }
            "SWEPTDISKSOLID" | "SWEPTDISKSOLIDPOLYGONAL" => {
                let line = self.shapes.curve(r.id(0)?, 0)?;
                one(tube(&line, r.num(1)?))
            }
            "FIXEDREFERENCESWEPTAREASOLID" | "SURFACECURVESWEPTAREASOLID" => {
                let line = self.shapes.curve(r.id(2)?, 0)?;
                let rings = self.shapes.profiles(r.id(0)?, 0).into_iter().next()?;
                one(placed(self, 1, &led(&rings, &line)))
            }
            "FACETEDBREP"
            | "ADVANCEDBREP"
            | "FACETEDBREPWITHVOIDS"
            | "ADVANCEDBREPWITHVOIDS"
            | "MANIFOLDSOLIDBREP" => one(self.shell(r.id(0)?)),
            "SHELLBASEDSURFACEMODEL" | "FACEBASEDSURFACEMODEL" => {
                let mut body = Body::default();
                for shell in r.arg(0).ids() {
                    body.join(&self.shell(shell));
                }
                one(body)
            }
            "CLOSEDSHELL" | "OPENSHELL" | "CONNECTEDFACESET" => one(self.shell(id)),
            "TRIANGULATEDFACESET" | "TRIANGULATEDIRREGULARNETWORK" => {
                let points = self.list(r.id(0)?)?;
                let pick = r
                    .arg(4)
                    .list()
                    .iter()
                    .map(|v| v.num().unwrap_or(0.) as usize);
                let pick: Vec<usize> = pick.collect();
                let tris: Vec<Option<[u32; 3]>> = r
                    .arg(3)
                    .list()
                    .iter()
                    .map(|t| corners(&t.numbers(), &pick, points.len())?.try_into().ok())
                    .collect();
                Some(self.tinted(
                    id,
                    points,
                    tris.into_iter().map(|t| t.into_iter().collect()),
                ))
            }
            "POLYGONALFACESET" => {
                let points = self.list(r.id(0)?)?;
                let pick = r
                    .arg(3)
                    .list()
                    .iter()
                    .map(|v| v.num().unwrap_or(0.) as usize);
                let pick: Vec<usize> = pick.collect();
                let mut faces = Vec::new();
                for face in r.arg(2).ids() {
                    let face = self.file.get(face)?;
                    let mut rings = vec![face.arg(0).numbers()];
                    if face.name.ends_with("WITHVOIDS") {
                        rings.extend(face.arg(1).list().iter().map(Val::numbers));
                    }
                    let rings: Option<Vec<Vec<P3>>> = rings
                        .iter()
                        .map(|ring| {
                            let ring = corners(ring, &pick, points.len())?;
                            Some(ring.iter().map(|i| points[*i as usize]).collect())
                        })
                        .collect();
                    let mut body = Body::default();
                    if let Some(rings) = rings {
                        body.face(&rings);
                    }
                    faces.push(body);
                }
                Some(self.tinted_bodies(id, faces))
            }
            "MAPPEDITEM" => {
                let map = self.file.get(r.id(0)?)?;
                let from = map.id(0).and_then(|p| self.shapes.place(p));
                let to = self.shapes.operator(r.id(1)?)?;
                let place = from.map_or(to, |from| from.within(&to));
                let rep = self.file.get(map.id(1)?)?;
                let mut out = Vec::new();
                for item in rep.arg(3).ids() {
                    let parts = self.item(item, deep + 1);
                    out.extend(parts.iter().map(|(b, c)| (b.placed(&place), *c)));
                }
                Some(out)
            }
            "BOOLEANRESULT" | "BOOLEANCLIPPINGRESULT" => {
                let parts = self.item(r.id(1)?, deep + 1);
                let second = r.id(2)?;
                let kind = r.arg(0).text();
                if kind == "UNION" {
                    let mut out = parts.to_vec();
                    out.extend(self.item(second, deep + 1).iter().cloned());
                    return Some(out);
                }
                let keep = kind == "INTERSECTION";
                let mut out = Vec::new();
                for (body, color) in parts.iter() {
                    let by = match self.half_space(second, body) {
                        Some(half) => half,
                        None => self.whole(second, deep + 1),
                    };
                    out.push((without(body, &by, keep), *color));
                }
                Some(out)
            }
            "CSGSOLID" => Some(self.item(r.id(0)?, deep + 1).to_vec()),
            "BLOCK" => {
                let (x, y, z) = (r.num(1)?, r.num(2)?, r.num(3)?);
                let ring = vec![[0., 0.], [x, 0.], [x, y], [0., y]];
                one(placed(self, 0, &pushed(&[ring], [0., 0., z])))
            }
            "RIGHTCIRCULARCYLINDER" => {
                let ring = ellipse(r.num(2)?, r.num(2)?);
                one(placed(self, 0, &pushed(&[ring], [0., 0., r.num(1)?])))
            }
            "RIGHTCIRCULARCONE" | "RECTANGULARPYRAMID" => {
                let (ring, tip) = if r.name == "RIGHTCIRCULARCONE" {
                    (ellipse(r.num(2)?, r.num(2)?), [0., 0., r.num(1)?])
                } else {
                    let (x, y) = (r.num(1)?, r.num(2)?);
                    let ring = vec![[0., 0.], [x, 0.], [x, y], [0., y]];
                    (ring, [x / 2., y / 2., r.num(3)?])
                };
                let base: Vec<P3> = ring.iter().map(|p| [p[0], p[1], 0.]).collect();
                let mut body = Body::default();
                for i in 0..base.len() {
                    body.face(&[vec![base[i], base[(i + 1) % base.len()], tip]]);
                }
                body.face(&[base.into_iter().rev().collect()]);
                one(placed(self, 0, &body))
            }
            "SPHERE" => {
                let radius = r.num(1)?;
                let half: Vec<P2> = (0..=14)
                    .map(|i| {
                        let (sin, cos) = (PI * f64::from(i) / 14. - PI / 2.).sin_cos();
                        [radius * cos, radius * sin]
                    })
                    .collect();
                let axis = Place::along([0.; 3], Some([0., 1., 0.]), None);
                one(placed(self, 0, &turned(&[half], &axis, TAU)))
            }
            "FACESURFACE" | "ADVANCEDFACE" | "FACE" => {
                let mut body = Body::default();
                self.shapes.face(id, &mut body)?;
                one(body)
            }
            "CURVEBOUNDEDPLANE" => {
                let plane = self.file.get(r.id(0)?)?;
                let place = self.shapes.place(plane.id(0)?)?;
                let mut body = Body::default();
                body.face(&[self.shapes.curve(r.id(1)?, 0)?]);
                one(body.placed(&place))
            }
            _ => None,
        }
    }

    fn shell(&self, id: u32) -> Body {
        let mut body = Body::default();
        if let Some(r) = self.file.get(id) {
            for face in r.arg(0).ids() {
                let _ = self.shapes.face(face, &mut body);
            }
        }
        body
    }

    /// The corners in a mesh's list.
    fn list(&self, id: u32) -> Option<Vec<P3>> {
        Some(
            self.file
                .get(id)?
                .arg(0)
                .list()
                .iter()
                .map(|p| {
                    let p = p.numbers();
                    std::array::from_fn(|i| p.get(i).copied().unwrap_or(0.))
                })
                .collect(),
        )
    }

    /// A mesh's triangles, by the colors its faces have.
    fn tinted(
        &self,
        id: u32,
        points: Vec<P3>,
        faces: impl Iterator<Item = Vec<[u32; 3]>>,
    ) -> Vec<(Body, Option<Rgba>)> {
        let mut by: Vec<(Option<Rgba>, Vec<[u32; 3]>)> = Vec::new();
        let colors = self.face_colors(id);
        for (i, tris) in faces.enumerate() {
            let color = colors.as_ref().and_then(|c| c.get(i).copied());
            match by.iter_mut().find(|b| b.0 == color) {
                Some((_, list)) => list.extend(tris),
                None => by.push((color, tris)),
            }
        }
        by.into_iter()
            .map(|(color, tris)| {
                let points = points.clone();
                (Body { points, tris }, color)
            })
            .collect()
    }

    fn tinted_bodies(&self, id: u32, faces: Vec<Body>) -> Vec<(Body, Option<Rgba>)> {
        let mut by: Vec<(Body, Option<Rgba>)> = Vec::new();
        let colors = self.face_colors(id);
        for (i, face) in faces.iter().enumerate() {
            let color = colors.as_ref().and_then(|c| c.get(i).copied());
            match by.iter_mut().find(|b| b.1 == color) {
                Some((body, _)) => body.join(face),
                None => by.push((face.clone(), color)),
            }
        }
        by
    }

    fn face_colors(&self, id: u32) -> Option<Vec<Rgba>> {
        let map = self.file.get(*self.ties.maps.get(&id)?)?;
        let see = map.num(1).unwrap_or(1.).clamp(0.12, 1.);
        let list = self.file.get(map.id(2)?)?;
        let colors: Vec<Rgba> = list
            .arg(0)
            .list()
            .iter()
            .map(|c| {
                let c = c.numbers();
                let part = |i: usize| (c.get(i).copied().unwrap_or(0.5) * 255.) as u8;
                [part(0), part(1), part(2), (see * 255.) as u8]
            })
            .collect();
        let index = map.arg(3).numbers();
        index
            .iter()
            .map(|i| colors.get((*i as usize).checked_sub(1)?).copied())
            .collect()
    }

    /// Half of all space, as far as `body` reaches: a box on one side of a plane.
    fn half_space(&self, id: u32, body: &Body) -> Option<Body> {
        let r = self.file.get(id)?;
        if !r.name.ends_with("HALFSPACE")
            && r.name != "HALFSPACESOLID"
            && r.name != "BOXEDHALFSPACE"
        {
            return None;
        }
        let plane = self.shapes.place(self.file.get(r.id(0)?)?.id(0)?)?;
        // Agreeing: what is taken away lies against the plane's direction.
        let down = r.arg(1).yes();
        let (low, high) = body.bounds()?;
        let middle: P3 = std::array::from_fn(|i| f64::midpoint(low[i], high[i]));
        let far = (0..3).map(|i| high[i] - low[i]).fold(0., f64::max) * 4. + 1e-6;
        let n = plane.axis(2);
        let on = add(
            middle,
            n,
            dot([0, 1, 2].map(|i| plane.to[i] - middle[i]), n),
        );
        let base = Place::of([plane.axis(0), plane.axis(1), n], on);
        let ring = vec![[-far, -far], [far, -far], [far, far], [-far, far]];
        let depth = if down { -far * 2. } else { far * 2. };
        let half = pushed(&[ring], [0., 0., depth]).placed(&base);
        if r.name != "POLYGONALBOUNDEDHALFSPACE" {
            return Some(half);
        }
        let place = self.shapes.place(r.id(2)?)?;
        let ring: Vec<P2> = self
            .shapes
            .curve(r.id(3)?, 0)?
            .iter()
            .map(|p| [p[0], p[1]])
            .collect();
        let away = dot([0, 1, 2].map(|i| middle[i] - place.to[i]), place.axis(2)) - far;
        let lift = Place::of(
            [place.axis(0), place.axis(1), place.axis(2)],
            add(place.to, place.axis(2), away),
        );
        let column = pushed(&[ring], [0., 0., far * 2.]).placed(&lift);
        Some(without(&column, &half, true))
    }
}

/// A face's corners, counted from one in the file, through the list that picks them if there is
/// one.
fn corners(ring: &[f64], pick: &[usize], count: usize) -> Option<Vec<u32>> {
    ring.iter()
        .map(|i| {
            let i = (*i as usize).checked_sub(1)?;
            let i = if pick.is_empty() {
                i
            } else {
                pick.get(i)?.checked_sub(1)?
            };
            (i < count).then_some(i as u32)
        })
        .collect()
}

fn ellipse(a: f64, b: f64) -> Vec<P2> {
    (0..32)
        .map(|i| {
            let (sin, cos) = (TAU * f64::from(i) / 32.).sin_cos();
            [a * cos, b * sin]
        })
        .collect()
}

/// An outline turned around an axis.
fn turned(rings: &[Vec<P2>], axis: &Place, sweep: f64) -> Body {
    let whole = sweep.abs() > TAU - 1e-6;
    let n = ((sweep.abs() / (PI / 14.)).ceil() as usize).clamp(2, 56);
    let at = |p: P2, i: usize| {
        let (sin, cos) = (sweep * i as f64 / n as f64).sin_cos();
        let q = axis.back([p[0], p[1], 0.]);
        axis.at([q[0] * cos - q[1] * sin, q[0] * sin + q[1] * cos, q[2]])
    };
    let mut body = Body::default();
    for ring in rings {
        for k in 0..ring.len() {
            let (p, q) = (ring[k], ring[(k + 1) % ring.len()]);
            for i in 0..n {
                body.face(&[vec![at(p, i), at(q, i), at(q, i + 1)]]);
                body.face(&[vec![at(p, i), at(q, i + 1), at(p, i + 1)]]);
            }
        }
    }
    if !whole {
        for i in [0, n] {
            let rings: Vec<Vec<P3>> = rings
                .iter()
                .map(|r| r.iter().map(|p| at(*p, i)).collect())
                .collect();
            body.face(&rings);
        }
    }
    body
}

/// A round bar along a line.
fn tube(line: &[P3], radius: f64) -> Body {
    let sides = 10;
    let ring: Vec<P2> = (0..sides)
        .map(|i| {
            let (sin, cos) = (TAU * f64::from(i) / f64::from(sides)).sin_cos();
            [radius * cos, radius * sin]
        })
        .collect();
    led(&[ring], line)
}

/// An outline led along a line, staying square to it.
fn led(rings: &[Vec<P2>], line: &[P3]) -> Body {
    let mut line = line.to_vec();
    line.dedup_by(|a, b| a == b);
    let mut body = Body::default();
    if line.len() < 2 {
        return body;
    }
    let way = |a: P3, b: P3| unit(std::array::from_fn(|i| b[i] - a[i])).unwrap_or([0., 0., 1.]);
    let mut side: Option<P3> = None;
    let mut places = Vec::new();
    for i in 0..line.len() {
        let before = (i > 0).then(|| way(line[i - 1], line[i]));
        let after = (i + 1 < line.len()).then(|| way(line[i], line[i + 1]));
        let n = match (before, after) {
            (Some(a), Some(b)) => unit(add(a, b, 1.)).unwrap_or(a),
            (a, b) => a.or(b).unwrap_or([0., 0., 1.]),
        };
        let place = Place::along(line[i], Some(n), side);
        side = Some(place.axis(0));
        places.push(place);
    }
    for ring in rings {
        let n = ring.len() as u32;
        let base = body.points.len() as u32;
        for place in &places {
            body.points
                .extend(ring.iter().map(|p| place.at([p[0], p[1], 0.])));
        }
        for i in 0..places.len() as u32 - 1 {
            for k in 0..n {
                let (a, b) = (base + i * n + k, base + i * n + (k + 1) % n);
                body.tris.extend([[a, b, b + n], [a, b + n, a + n]]);
            }
        }
    }
    for place in [places.first(), places.last()].into_iter().flatten() {
        let rings: Vec<Vec<P3>> = rings
            .iter()
            .map(|r| r.iter().map(|p| place.at([p[0], p[1], 0.])).collect())
            .collect();
        body.face(&rings);
    }
    body
}

impl Shapes<'_> {
    /// A mapped shape's place: turned, moved, and scaled.
    pub(crate) fn operator(&self, id: u32) -> Option<Place> {
        let r = self.file.get(id)?;
        let flat = r.name.contains("2D");
        let way = |i: usize| r.id(i).and_then(|id| self.point(id));
        let to = self.point(r.id(2)?)?;
        let scale = r.num(3).unwrap_or(1.);
        let (x, y, z) = (way(0), way(1), if flat { None } else { way(4) });
        let base = Place::along(to, z, x);
        // The second axis may turn the other way: a mirror.
        let side = y.map_or(1., |y| if dot(base.axis(1), y) < 0. { -1. } else { 1. });
        let (sy, sz) = if r.name.contains("NONUNIFORM") {
            if flat {
                (r.num(4).unwrap_or(scale), scale)
            } else {
                (r.num(5).unwrap_or(scale), r.num(6).unwrap_or(scale))
            }
        } else {
            (scale, scale)
        };
        Some(Place::of(
            [
                base.axis(0).map(|c| c * scale),
                base.axis(1).map(|c| c * sy * side),
                base.axis(2).map(|c| c * sz),
            ],
            to,
        ))
    }

    pub(crate) fn profile(&self, id: u32) -> Option<Vec<Vec<P2>>> {
        self.profiles(id, 0).into_iter().next()
    }

    /// The outlines of a profile, each with the holes in it.
    pub(crate) fn profiles(&self, id: u32, deep: u8) -> Vec<Vec<Vec<P2>>> {
        self.outlines(id, deep).unwrap_or_default()
    }

    fn outlines(&self, id: u32, deep: u8) -> Option<Vec<Vec<Vec<P2>>>> {
        let r = self.file.get(id)?;
        let flat = |line: Vec<P3>| -> Vec<P2> { line.iter().map(|p| [p[0], p[1]]).collect() };
        let num = |i: usize| r.num(i);
        let mut rings: Vec<Vec<P2>> = match r.name.as_str() {
            "ARBITRARYCLOSEDPROFILEDEF" | "ARBITRARYOPENPROFILEDEF" => {
                return Some(vec![vec![flat(self.curve(r.id(2)?, 0)?)]]);
            }
            "ARBITRARYPROFILEDEFWITHVOIDS" => {
                let mut rings = vec![flat(self.curve(r.id(2)?, 0)?)];
                let inner = r.arg(3).ids();
                rings.extend(inner.iter().filter_map(|c| self.curve(*c, 0)).map(flat));
                return Some(vec![rings]);
            }
            "COMPOSITEPROFILEDEF" if deep < 8 => {
                let parts = r.arg(2).ids();
                return Some(
                    parts
                        .iter()
                        .flat_map(|p| self.profiles(*p, deep + 1))
                        .collect(),
                );
            }
            "DERIVEDPROFILEDEF" | "MIRROREDPROFILEDEF" if deep < 8 => {
                let mut parts = self.profiles(r.id(2)?, deep + 1);
                let place = if r.name.starts_with('M') {
                    Place {
                        rows: [[-1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
                        ..Place::HERE
                    }
                } else {
                    self.operator(r.id(3)?)?
                };
                for p in parts.iter_mut().flatten().flatten() {
                    let q = place.at([p[0], p[1], 0.]);
                    *p = [q[0], q[1]];
                }
                return Some(parts);
            }
            "RECTANGLEPROFILEDEF" => vec![corner_rounded(num(3)?, num(4)?, 0.)],
            "ROUNDEDRECTANGLEPROFILEDEF" => vec![corner_rounded(num(3)?, num(4)?, num(5)?)],
            "RECTANGLEHOLLOWPROFILEDEF" => {
                let (x, y, t) = (num(3)?, num(4)?, num(5)?);
                vec![
                    corner_rounded(x, y, num(7).unwrap_or(0.)),
                    corner_rounded(x - t * 2., y - t * 2., num(6).unwrap_or(0.)),
                ]
            }
            "CIRCLEPROFILEDEF" => vec![ellipse(num(3)?, num(3)?)],
            "CIRCLEHOLLOWPROFILEDEF" => {
                let (r, t) = (num(3)?, num(4)?);
                vec![ellipse(r, r), ellipse(r - t, r - t)]
            }
            "ELLIPSEPROFILEDEF" => vec![ellipse(num(3)?, num(4)?)],
            "ISHAPEPROFILEDEF" => {
                let (w, h, web, f) = (num(3)?, num(4)?, num(5)?, num(6)?);
                vec![i_shape(w, f, w, f, h, web, num(7).unwrap_or(0.))]
            }
            "ASYMMETRICISHAPEPROFILEDEF" => {
                let (w, h, web, f) = (num(3)?, num(4)?, num(5)?, num(6)?);
                let (top, tf) = (num(8).unwrap_or(w), num(9).unwrap_or(f));
                vec![i_shape(w, f, top, tf, h, web, num(7).unwrap_or(0.))]
            }
            "LSHAPEPROFILEDEF" => {
                let h = num(3)?;
                let (w, t) = (num(4).unwrap_or(h), num(5)?);
                let (x, y) = (w / 2., h / 2.);
                let mut ring = vec![[-x, -y], [x, -y], [x, -y + t]];
                hollow(&mut ring, [-x + t, -y + t], num(6).unwrap_or(0.), [1., 1.]);
                ring.extend([[-x + t, y], [-x, y]]);
                vec![ring]
            }
            "USHAPEPROFILEDEF" => {
                let (h, w, web, f) = (num(3)?, num(4)?, num(5)?, num(6)?);
                let (x, y) = (w / 2., h / 2.);
                let radius = num(7).unwrap_or(0.);
                let mut ring = vec![[-x, -y], [x, -y], [x, -y + f]];
                hollow(&mut ring, [-x + web, -y + f], radius, [1., 1.]);
                hollow(&mut ring, [-x + web, y - f], radius, [1., -1.]);
                ring.extend([[x, y - f], [x, y], [-x, y]]);
                vec![ring]
            }
            "CSHAPEPROFILEDEF" => {
                let (h, w, t, lip) = (num(3)?, num(4)?, num(5)?, num(6)?);
                let (x, y) = (w / 2., h / 2.);
                vec![vec![
                    [-x, -y],
                    [x, -y],
                    [x, -y + lip],
                    [x - t, -y + lip],
                    [x - t, -y + t],
                    [-x + t, -y + t],
                    [-x + t, y - t],
                    [x - t, y - t],
                    [x - t, y - lip],
                    [x, y - lip],
                    [x, y],
                    [-x, y],
                ]]
            }
            "ZSHAPEPROFILEDEF" => {
                let (h, w, web, f) = (num(3)?, num(4)?, num(5)?, num(6)?);
                let (y, t) = (h / 2., web / 2.);
                vec![vec![
                    [-t, -y],
                    [w - t, -y],
                    [w - t, -y + f],
                    [t, -y + f],
                    [t, y],
                    [-w + t, y],
                    [-w + t, y - f],
                    [-t, y - f],
                ]]
            }
            "TSHAPEPROFILEDEF" => {
                let (h, w, web, f) = (num(3)?, num(4)?, num(5)?, num(6)?);
                let (x, y, t) = (w / 2., h / 2., web / 2.);
                vec![vec![
                    [-t, -y],
                    [t, -y],
                    [t, y - f],
                    [x, y - f],
                    [x, y],
                    [-x, y],
                    [-x, y - f],
                    [-t, y - f],
                ]]
            }
            "TRAPEZIUMPROFILEDEF" => {
                let (low, top, h, off) = (num(3)?, num(4)?, num(5)?, num(6)?);
                let (x, y) = (low / 2., h / 2.);
                vec![vec![[-x, -y], [x, -y], [-x + off + top, y], [-x + off, y]]]
            }
            _ => return None,
        };
        if let Some(place) = r.id(2).and_then(|p| self.place(p)) {
            for p in rings.iter_mut().flatten() {
                let q = place.at([p[0], p[1], 0.]);
                *p = [q[0], q[1]];
            }
        }
        Some(vec![rings])
    }
}

fn corner_rounded(w: f64, h: f64, radius: f64) -> Vec<P2> {
    let (x, y) = (w / 2., h / 2.);
    let r = radius.clamp(0., x.min(y));
    if r <= 0. {
        return vec![[-x, -y], [x, -y], [x, y], [-x, y]];
    }
    let mut ring = Vec::new();
    for (cx, cy, from) in [
        (x - r, -y + r, -PI / 2.),
        (x - r, y - r, 0.),
        (-x + r, y - r, PI / 2.),
        (-x + r, -y + r, PI),
    ] {
        for i in 0..=4 {
            let (sin, cos) = (from + PI / 8. * f64::from(i)).sin_cos();
            ring.push([cx + r * cos, cy + r * sin]);
        }
    }
    ring
}

/// The rounding in an inner corner at `at`, where the free side is toward `to`. From the side
/// along x to the side along y when `to` points up, and back when it points down.
fn hollow(ring: &mut Vec<P2>, at: P2, radius: f64, to: P2) {
    if radius <= 0. {
        ring.push(at);
        return;
    }
    let middle = [at[0] + radius * to[0], at[1] + radius * to[1]];
    for i in 0..=4 {
        let t = PI / 8. * f64::from(if to[1] > 0. { i } else { 4 - i });
        let (sin, cos) = t.sin_cos();
        ring.push([
            middle[0] - radius * to[0] * sin,
            middle[1] - radius * to[1] * cos,
        ]);
    }
}

fn i_shape(w: f64, f: f64, top: f64, tf: f64, h: f64, web: f64, radius: f64) -> Vec<P2> {
    let (x, u, y, t) = (w / 2., top / 2., h / 2., web / 2.);
    let mut ring = vec![[-x, -y], [x, -y], [x, -y + f]];
    hollow(&mut ring, [t, -y + f], radius, [1., 1.]);
    hollow(&mut ring, [t, y - tf], radius, [1., -1.]);
    ring.extend([[u, y - tf], [u, y], [-u, y], [-u, y - tf]]);
    let mut left = Vec::new();
    hollow(&mut left, [-t, -y + f], radius, [-1., 1.]);
    hollow(&mut left, [-t, y - tf], radius, [-1., -1.]);
    left.reverse();
    ring.extend(left);
    ring.push([-x, -y + f]);
    ring
}

// ───────────────────────── STEP ─────────────────────────

/// Engineering models (`.stp`, `.step`): parts, and the assemblies that place them.
pub(crate) fn step(path: &Path) -> Result<Scene, Error> {
    let mut bytes = std::fs::read(path)?;
    if bytes.starts_with(b"PK") {
        bytes = unzipped(bytes)?;
    }
    let mut file = File::open(bytes).ok_or_else(|| Error::Unreadable("not a STEP file".into()))?;
    file.lead = 1;
    let file = file;
    let mut angle = 1.;
    let mut styles: HashMap<u32, u32> = HashMap::new();
    let mut reps: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut same: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut children: HashMap<u32, Vec<(u32, Place)>> = HashMap::new();
    let mut inner: HashSet<u32> = HashSet::new();
    let mut joined = Vec::new();
    for &id in &file.order {
        let name = file.name(id);
        match name.as_str() {
            "STYLEDITEM" | "OVERRIDINGSTYLEDITEM" => {
                if let Some(item) = file.get(id).and_then(|r| r.id(2)) {
                    styles.insert(item, id);
                }
            }
            "SHAPEREPRESENTATIONRELATIONSHIP" => {
                if let Some(r) = file.get(id)
                    && let (Some(a), Some(b)) = (r.id(2), r.id(3))
                {
                    same.entry(a).or_default().push(b);
                    same.entry(b).or_default().push(a);
                }
            }
            n if n.ends_with("REPRESENTATION") && n.contains("SHAPE") => {
                if let Some(r) = file.get(id) {
                    reps.insert(id, r.arg(1).ids());
                }
            }
            // A record of several types.
            "" => {
                let Some(r) = file.get(id) else { continue };
                if r.part("PLANEANGLEUNIT").is_some() && r.part("CONVERSIONBASEDUNIT").is_some() {
                    angle = PI / 180.;
                }
                if let (Some(rel), Some(how)) = (
                    r.part("REPRESENTATIONRELATIONSHIP"),
                    r.part("REPRESENTATIONRELATIONSHIPWITHTRANSFORMATION"),
                ) && let (Some(a), Some(b), Some(t)) = (
                    rel.get(2).and_then(Val::id),
                    rel.get(3).and_then(Val::id),
                    how.first().and_then(Val::id),
                ) {
                    joined.push((a, b, t));
                }
            }
            _ => {}
        }
    }
    let shapes = Shapes { file: &file, angle };
    for (part, whole, how) in joined {
        let Some(t) = file.get(how) else { continue };
        let (Some(a), Some(b)) = (t.id(2), t.id(3)) else {
            continue;
        };
        // Some programs write the two the other way round: the place tells whose it is.
        let (part, whole) = if reps.get(&whole).is_some_and(|i| i.contains(&a))
            && reps.get(&part).is_some_and(|i| i.contains(&b))
        {
            (whole, part)
        } else {
            (part, whole)
        };
        if let (Some(from), Some(to)) = (shapes.place(a), shapes.place(b)) {
            let back = Place {
                rows: [from.axis(0), from.axis(1), from.axis(2)],
                to: [0, 1, 2].map(|k| -dot(from.axis(k), from.to)),
            };
            children
                .entry(whole)
                .or_default()
                .push((part, back.within(&to)));
            inner.insert(part);
        }
    }
    let mut maker = Parts3 {
        shapes,
        styles,
        reps,
        same,
        children,
        made: HashMap::new(),
        out: Builder::default(),
        solids: 0,
    };
    let mut roots: Vec<u32> = maker
        .reps
        .keys()
        .filter(|id| !inner.contains(id))
        .copied()
        .collect();
    roots.sort_unstable();
    // Representations tied as the same thing are drawn once, and not at all when the thing is a
    // part of an assembly.
    let mut done = HashSet::new();
    for root in roots {
        let group = maker.group(root);
        if group.iter().any(|r| inner.contains(r)) || !done.insert(group[0]) {
            continue;
        }
        maker.draw(root, &Place::HERE, 0);
    }
    if maker.out.is_empty() {
        return Err(Error::Nothing);
    }
    let mut out = maker.out;
    if let Some(program) = file.header("FILE_NAME").and_then(|v| v.get(5).cloned())
        && !program.text().trim().is_empty()
    {
        out.fact("application", program.text().trim());
    }
    out.fact("solids", crate::grouped(maker.solids));
    crate::mesh::finish(out, true)
}

struct Parts3<'f> {
    shapes: Shapes<'f>,
    styles: HashMap<u32, u32>,
    reps: HashMap<u32, Vec<u32>>,
    same: HashMap<u32, Vec<u32>>,
    children: HashMap<u32, Vec<(u32, Place)>>,
    made: HashMap<u32, Rc<Vec<(Body, Rgba)>>>,
    out: Builder,
    solids: u64,
}

impl Parts3<'_> {
    /// The representations said to be the same as `id`, and itself, lowest first.
    fn group(&self, id: u32) -> Vec<u32> {
        let mut all = vec![id];
        let mut at = 0;
        while let Some(id) = all.get(at) {
            for next in self.same.get(id).into_iter().flatten() {
                if !all.contains(next) {
                    all.push(*next);
                }
            }
            at += 1;
        }
        all.sort_unstable();
        all
    }

    fn draw(&mut self, rep: u32, place: &Place, deep: u8) {
        if deep > 30 {
            return;
        }
        for rep in self.group(rep) {
            for item in self.reps.get(&rep).cloned().unwrap_or_default() {
                self.item(item, place, deep);
            }
            for (child, at) in self.children.get(&rep).cloned().unwrap_or_default() {
                self.draw(child, &at.within(place), deep + 1);
            }
        }
    }

    fn color(&self, id: u32) -> Option<Rgba> {
        let style = self.styles.get(&id)?;
        color_in(self.shapes.file, *style, 0)
    }

    fn item(&mut self, id: u32, place: &Place, deep: u8) {
        let Some(r) = self.shapes.file.get(id) else {
            return;
        };
        if r.name == "MAPPEDITEM" {
            let Some(map) = r.id(1).and_then(|m| self.shapes.file.get(m)) else {
                return;
            };
            let places = (
                map.id(0).and_then(|p| self.shapes.place(p)),
                r.id(2).and_then(|p| self.shapes.place(p)),
            );
            if let ((Some(from), Some(to)), Some(rep)) = (places, map.id(1)) {
                let back = Place {
                    rows: [from.axis(0), from.axis(1), from.axis(2)],
                    to: [0, 1, 2].map(|k| -dot(from.axis(k), from.to)),
                };
                self.draw(rep, &back.within(&to).within(place), deep + 1);
            }
            return;
        }
        let parts = if let Some(parts) = self.made.get(&id) {
            Rc::clone(parts)
        } else {
            let parts = Rc::new(self.make(&r, id));
            self.made.insert(id, Rc::clone(&parts));
            parts
        };
        if parts.is_empty() {
            return;
        }
        self.solids += 1;
        for (body, color) in parts.iter() {
            let points = body.points.iter().map(|p| place.at(*p));
            self.out.mesh(points, body.tris.iter().copied(), *color);
        }
    }

    fn make(&self, r: &Record, id: u32) -> Vec<(Body, Rgba)> {
        let shells = match r.name.as_str() {
            "MANIFOLDSOLIDBREP" | "FACETEDBREP" | "BREPWITHVOIDS" => {
                let mut shells: Vec<u32> = r.id(1).into_iter().collect();
                shells.extend(r.arg(2).ids());
                shells
            }
            "SHELLBASEDSURFACEMODEL" => r.arg(1).ids(),
            _ => return Vec::new(),
        };
        let solid = self.color(id);
        let mut faces: Vec<(u32, Option<Rgba>)> = Vec::new();
        for shell in shells {
            let Some(mut r) = self.shapes.file.get(shell) else {
                continue;
            };
            if r.name.starts_with("ORIENTED") {
                let Some(inner) = r.id(2).and_then(|s| self.shapes.file.get(s)) else {
                    continue;
                };
                r = inner;
            }
            let color = self.color(shell).or(solid);
            faces.extend(r.arg(1).ids().into_iter().map(|f| (f, color)));
        }
        // Faces are worked out side by side.
        let n = std::thread::available_parallelism()
            .map_or(4, usize::from)
            .clamp(1, 12);
        let part = faces.len().div_ceil(n).max(64);
        let (shapes, styles) = (&self.shapes, &self.styles);
        let face_color = |id: &u32| color_in(shapes.file, *styles.get(id)?, 0);
        let made: Vec<(Body, Rgba)> = std::thread::scope(|s| {
            let jobs: Vec<_> = faces
                .chunks(part)
                .map(|faces| {
                    s.spawn(move || {
                        let mut by: Vec<(Body, Rgba)> = Vec::new();
                        for (face, color) in faces {
                            let color = face_color(face).or(*color).unwrap_or(PLAIN);
                            let i = by.iter().position(|b| b.1 == color).unwrap_or_else(|| {
                                by.push((Body::default(), color));
                                by.len() - 1
                            });
                            let body = &mut by[i].0;
                            let made =
                                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                    let mut one = Body::default();
                                    shapes.face(*face, &mut one).map(|()| one)
                                }));
                            if let Ok(Some(one)) = made {
                                body.join(&one);
                            }
                        }
                        by
                    })
                })
                .collect();
            jobs.into_iter()
                .filter_map(|j| j.join().ok())
                .flatten()
                .collect()
        });
        made.into_iter()
            .filter(|(b, _)| !b.tris.is_empty())
            .collect()
    }
}
