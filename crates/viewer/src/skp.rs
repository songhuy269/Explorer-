//! SketchUp models (`.skp`). Their format is closed, and the one library that reads it is
//! SketchUp's own, so this asks the one in the SketchUp installed on this PC (`SketchUpAPI.dll`,
//! its documented C interface). Without one there is only the picture the file carries.

use std::collections::HashMap;
use std::ffi::{CString, c_char, c_void};
use std::path::{Path, PathBuf};

use crate::geo::Place;
use crate::scene::{Builder, Rgba};
use crate::{Error, PathKind, Scene};

/// SketchUp counts in inches.
const INCH: f64 = 25.4;
/// Groups in groups, at most.
const DEEP: u8 = 60;

type Ref = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Point {
    x: f64,
    y: f64,
    z: f64,
}

/// The library's functions, looked up by name.
struct Api {
    library: isize,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(name: *const u16, file: isize, flags: u32) -> isize;
    fn GetProcAddress(module: isize, name: *const c_char) -> *const c_void;
}

const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 8;

/// A function of the library with the signature its documentation gives.
macro_rules! call {
    ($api:expr, $name:literal, ($($kind:ty),*), $($arg:expr),*) => {{
        let at = $api.find($name)?;
        // SAFETY: the library's documented C signature of this function.
        let f = unsafe {
            std::mem::transmute::<*const c_void, unsafe extern "C" fn($($kind),*) -> i32>(at)
        };
        // SAFETY: the pointers passed are to live values of the kinds it writes.
        let result = unsafe { f($($arg),*) };
        if result == 0 { Ok(()) } else { Err(Error::Unreadable(format!("SketchUp: {} gave {result}", $name))) }
    }};
}

/// The drawing element a thing is: its material, whether it is hidden.
macro_rules! element {
    ($api:expr, $name:literal, $thing:expr) => {{
        let at = $api.find($name)?;
        // SAFETY: takes and gives one reference, as documented.
        let f =
            unsafe { std::mem::transmute::<*const c_void, unsafe extern "C" fn(Ref) -> Ref>(at) };
        // SAFETY: a live reference the library gave.
        unsafe { f($thing) }
    }};
}

impl Api {
    fn open() -> Result<Self, Error> {
        let file = library().ok_or(Error::NeedsSketchUp)?;
        let wide = arke_core::wide::wide(&file);
        // SAFETY: a path ending in nought; what the library needs is looked for beside it.
        let library = unsafe { LoadLibraryExW(wide.as_ptr(), 0, LOAD_WITH_ALTERED_SEARCH_PATH) };
        if library == 0 {
            return Err(Error::Unreadable(format!(
                "{} can't be loaded: {}",
                file.display(),
                std::io::Error::last_os_error()
            )));
        }
        Ok(Self { library })
    }

    fn find(&self, name: &str) -> Result<*const c_void, Error> {
        let missing = || Error::Unreadable(format!("SketchUp's library has no {name}"));
        let text = CString::new(name).map_err(|_| missing())?;
        // SAFETY: a library that stays loaded, and a name ending in nought.
        let at = unsafe { GetProcAddress(self.library, text.as_ptr()) };
        if at.is_null() { Err(missing()) } else { Ok(at) }
    }

    /// A list the library gives in two calls: how many, then which.
    fn list(&self, count: &str, get: &str, of: Ref) -> Result<Vec<Ref>, Error> {
        let n = self.count(count, of)?;
        let mut out = vec![std::ptr::null_mut(); n];
        let mut got = 0_usize;
        if n > 0 {
            let at = self.find(get)?;
            // SAFETY: the documented signature all these lists share.
            let f = unsafe {
                std::mem::transmute::<
                    *const c_void,
                    unsafe extern "C" fn(Ref, usize, *mut Ref, *mut usize) -> i32,
                >(at)
            };
            // SAFETY: room for as many as are asked for.
            let _ = unsafe { f(of, n, out.as_mut_ptr(), &raw mut got) };
        }
        out.truncate(got.min(n));
        Ok(out)
    }

    fn count(&self, name: &str, of: Ref) -> Result<usize, Error> {
        let at = self.find(name)?;
        let mut n = 0_usize;
        // SAFETY: the documented signature of the counting functions.
        let f = unsafe {
            std::mem::transmute::<*const c_void, unsafe extern "C" fn(Ref, *mut usize) -> i32>(at)
        };
        // SAFETY: a live reference, and a number to write to.
        let result = unsafe { f(of, &raw mut n) };
        Ok(if result == 0 { n } else { 0 })
    }

    fn child(&self, name: &str, of: Ref) -> Option<Ref> {
        let at = self.find(name).ok()?;
        let mut out: Ref = std::ptr::null_mut();
        // SAFETY: the documented signature of the functions that give one thing of another.
        let f = unsafe {
            std::mem::transmute::<*const c_void, unsafe extern "C" fn(Ref, *mut Ref) -> i32>(at)
        };
        // SAFETY: a live reference, and room for one.
        let result = unsafe { f(of, &raw mut out) };
        (result == 0 && !out.is_null()).then_some(out)
    }

    fn flag(&self, name: &str, of: Ref) -> Option<bool> {
        let at = self.find(name).ok()?;
        let mut out = 0_u8;
        // SAFETY: the documented signature of the functions that give a yes or no.
        let f = unsafe {
            std::mem::transmute::<*const c_void, unsafe extern "C" fn(Ref, *mut u8) -> i32>(at)
        };
        // SAFETY: a live reference, and a byte to write to.
        let result = unsafe { f(of, &raw mut out) };
        (result == 0).then_some(out != 0)
    }
}

/// SketchUp's library: of the newest SketchUp installed here.
fn library() -> Option<PathBuf> {
    let mut found = Vec::new();
    for programs in ["ProgramFiles", "ProgramW6432"] {
        if let Some(dir) = std::env::var_os(programs) {
            look(&PathBuf::from(dir).join("SketchUp"), 4, &mut found);
        }
    }
    // `SketchUp 2024` after `SketchUp 2021`.
    found.sort();
    found.pop()
}

fn look(dir: &Path, deep: u8, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("SketchUpAPI.dll"))
        {
            out.push(path);
        } else if deep > 0 && path.is_dir() {
            look(&path, deep - 1, out);
        }
    }
}

struct Reader {
    api: Api,
    out: Builder,
    colors: HashMap<usize, Rgba>,
    /// A face's corners and triangles, by its reference: a component is read once
    parts: u64,
}

/// A face with no material of its own takes what it is in has, and that what it is in.
const PAINT: Rgba = [232, 232, 226, 255];

pub(crate) fn read(path: &Path) -> Result<Scene, Error> {
    let api = Api::open()?;
    let start = api.find("SUInitialize")?;
    // SAFETY: takes and gives nothing, and is called once, first.
    unsafe {
        std::mem::transmute::<*const c_void, unsafe extern "C" fn()>(start)();
    }
    let name = CString::new(path.to_string_lossy().as_bytes())
        .map_err(|_| Error::Unreadable("a path with a nought in it".into()))?;
    let mut model: Ref = std::ptr::null_mut();
    call!(
        api,
        "SUModelCreateFromFile",
        (*mut Ref, *const c_char),
        &raw mut model,
        name.as_ptr()
    )?;
    let mut all: Ref = std::ptr::null_mut();
    call!(
        api,
        "SUModelGetEntities",
        (Ref, *mut Ref),
        model,
        &raw mut all
    )?;
    let mut reader = Reader {
        api,
        out: Builder::default(),
        colors: HashMap::new(),
        parts: 0,
    };
    let inch = Place {
        rows: [[INCH, 0., 0.], [0., INCH, 0.], [0., 0., INCH]],
        to: [0.; 3],
    };
    reader.entities(all, &inch, None, 0)?;
    if reader.parts > 0 {
        let parts = crate::grouped(reader.parts);
        reader.out.fact("components", parts);
    }
    // The model and the library go with the process, which ends after this.
    crate::mesh::finish(reader.out, true)
}

impl Reader {
    fn material(&mut self, material: Option<Ref>) -> Option<Rgba> {
        let material = material?;
        if let Some(color) = self.colors.get(&(material as usize)) {
            return Some(*color);
        }
        let mut color = [0_u8; 4];
        let get = || -> Result<(), Error> {
            call!(
                self.api,
                "SUMaterialGetColor",
                (Ref, *mut [u8; 4]),
                material,
                &raw mut color
            )
        };
        let mut get = get;
        // A material of a picture alone has no color; it gets a wood-like one.
        let mut color = if get().is_ok() {
            [color[0], color[1], color[2], 255]
        } else {
            [196, 178, 150, 255]
        };
        if self.api.flag("SUMaterialGetUseOpacity", material) == Some(true) {
            let mut opacity = 1_f64;
            let got = (|| -> Result<(), Error> {
                call!(
                    self.api,
                    "SUMaterialGetOpacity",
                    (Ref, *mut f64),
                    material,
                    &raw mut opacity
                )
            })();
            if got.is_ok() {
                color[3] = (opacity.clamp(0.1, 1.) * 255.) as u8;
            }
        }
        self.colors.insert(material as usize, color);
        Some(color)
    }

    /// Whether a thing is drawn, and the material it has itself.
    fn element(&mut self, element: Ref) -> (bool, Option<Rgba>) {
        let hidden = self.api.flag("SUDrawingElementGetHidden", element) == Some(true);
        let layer = self.api.child("SUDrawingElementGetLayer", element);
        let off = layer.is_some_and(|l| self.api.flag("SULayerGetVisibility", l) == Some(false));
        let material = self.api.child("SUDrawingElementGetMaterial", element);
        (!hidden && !off, self.material(material))
    }

    fn entities(
        &mut self,
        all: Ref,
        place: &Place,
        paint: Option<Rgba>,
        deep: u8,
    ) -> Result<(), Error> {
        if deep > DEEP || self.out.cut {
            return Ok(());
        }
        for face in self
            .api
            .list("SUEntitiesGetNumFaces", "SUEntitiesGetFaces", all)?
        {
            let element = element!(self.api, "SUFaceToDrawingElement", face);
            let (seen, _) = self.element(element);
            if !seen {
                continue;
            }
            let front = self.api.child("SUFaceGetFrontMaterial", face);
            let back = self.api.child("SUFaceGetBackMaterial", face);
            let color = self
                .material(front)
                .or(paint)
                .or_else(|| self.material(back))
                .unwrap_or(PAINT);
            self.face(face, place, color)?;
        }
        self.edges(all, place);
        for group in self
            .api
            .list("SUEntitiesGetNumGroups", "SUEntitiesGetGroups", all)?
        {
            let element = element!(self.api, "SUGroupToDrawingElement", group);
            let (seen, own) = self.element(element);
            if let Some(inner) = self.api.child("SUGroupGetEntities", group).filter(|_| seen) {
                let at = self.place("SUGroupGetTransform", group)?.within(place);
                self.parts += 1;
                self.entities(inner, &at, own.or(paint), deep + 1)?;
            }
        }
        for part in self
            .api
            .list("SUEntitiesGetNumInstances", "SUEntitiesGetInstances", all)?
        {
            let element = element!(self.api, "SUComponentInstanceToDrawingElement", part);
            let (seen, own) = self.element(element);
            let inner = self
                .api
                .child("SUComponentInstanceGetDefinition", part)
                .and_then(|d| self.api.child("SUComponentDefinitionGetEntities", d));
            if let Some(inner) = inner.filter(|_| seen) {
                let at = self
                    .place("SUComponentInstanceGetTransform", part)?
                    .within(place);
                self.parts += 1;
                self.entities(inner, &at, own.or(paint), deep + 1)?;
            }
        }
        Ok(())
    }

    fn place(&self, name: &str, of: Ref) -> Result<Place, Error> {
        let at = self.api.find(name)?;
        let mut m = [0_f64; 16];
        // SAFETY: the documented signature of the functions that give a transformation.
        let f = unsafe {
            std::mem::transmute::<*const c_void, unsafe extern "C" fn(Ref, *mut [f64; 16]) -> i32>(
                at,
            )
        };
        // SAFETY: a live reference, and room for sixteen numbers.
        let result = unsafe { f(of, &raw mut m) };
        if result != 0 {
            return Ok(Place::HERE);
        }
        // Column by column; the last number scales all of it.
        let whole = if m[15].abs() > 1e-12 { m[15] } else { 1. };
        Ok(Place {
            rows: std::array::from_fn(|i| std::array::from_fn(|k| m[k * 4 + i] / whole)),
            to: std::array::from_fn(|i| m[12 + i] / whole),
        })
    }

    fn face(&mut self, face: Ref, place: &Place, color: Rgba) -> Result<(), Error> {
        let api = &self.api;
        let mut mesh: Ref = std::ptr::null_mut();
        call!(
            api,
            "SUMeshHelperCreate",
            (*mut Ref, Ref),
            &raw mut mesh,
            face
        )?;
        let (points, corners) = (
            api.count("SUMeshHelperGetNumVertices", mesh)?,
            api.count("SUMeshHelperGetNumTriangles", mesh)? * 3,
        );
        let mut list = vec![Point::default(); points];
        let mut index = vec![0_usize; corners];
        let (mut got_points, mut got_corners) = (0_usize, 0_usize);
        if points > 0 && corners > 0 {
            let _ = call!(
                api,
                "SUMeshHelperGetVertices",
                (Ref, usize, *mut Point, *mut usize),
                mesh,
                points,
                list.as_mut_ptr(),
                &raw mut got_points
            );
            let _ = call!(
                api,
                "SUMeshHelperGetVertexIndices",
                (Ref, usize, *mut usize, *mut usize),
                mesh,
                corners,
                index.as_mut_ptr(),
                &raw mut got_corners
            );
        }
        let _ = call!(api, "SUMeshHelperRelease", (*mut Ref), &raw mut mesh);
        list.truncate(got_points);
        index.truncate(got_corners);
        let tris: Vec<[u32; 3]> = index
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| t.map(|i| u32::try_from(i).unwrap_or(u32::MAX)))
            .collect();
        self.out
            .mesh(list.iter().map(|p| place.at([p.x, p.y, p.z])), tris, color);
        Ok(())
    }

    /// Lines that bound no face.
    fn edges(&mut self, all: Ref, place: &Place) {
        let get = || -> Result<Vec<Ref>, Error> {
            let api = &self.api;
            let mut n = 0_usize;
            call!(
                api,
                "SUEntitiesGetNumEdges",
                (Ref, bool, *mut usize),
                all,
                true,
                &raw mut n
            )?;
            let mut list = vec![std::ptr::null_mut(); n];
            let mut got = 0_usize;
            if n > 0 {
                call!(
                    api,
                    "SUEntitiesGetEdges",
                    (Ref, bool, usize, *mut Ref, *mut usize),
                    all,
                    true,
                    n,
                    list.as_mut_ptr(),
                    &raw mut got
                )?;
            }
            list.truncate(got);
            Ok(list)
        };
        for edge in get().unwrap_or_default() {
            let end = |name: &str| {
                let vertex = self.api.child(name, edge)?;
                let mut p = Point::default();
                let got = (|| -> Result<(), Error> {
                    call!(
                        self.api,
                        "SUVertexGetPosition",
                        (Ref, *mut Point),
                        vertex,
                        &raw mut p
                    )
                })();
                got.ok().map(|()| place.at([p.x, p.y, p.z]))
            };
            if let (Some(a), Some(b)) = (end("SUEdgeGetStartVertex"), end("SUEdgeGetEndVertex")) {
                self.out
                    .path(PathKind::Line(10), [40, 42, 48, 255], false, [a, b]);
            }
        }
    }
}
