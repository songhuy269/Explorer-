//! Drawings and 3D models as the preview shows them: read from their files ([`read`]) into a
//! [`Scene`], and drawn from any side and at any size ([`Painter`]). Nothing here knows of windows
//! or of the program that made a file.
//!
//! Reading runs in a process of its own (the app's model host): the files come from many programs,
//! and a broken one may take its reader down.

mod brep;
mod cad;
pub mod docs;
mod draw;
mod geo;
mod ifc;
mod max;
mod mesh;
pub mod pdf;
mod plain;
mod scene;
#[cfg(windows)]
mod skp;
mod step;

use std::path::Path;

pub use draw::{Camera, Frame, Look, Painter};
pub use scene::{BEGINS, Builder, PathKind, Rgba, Scene};

/// Why a file gives no scene.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The file can't be read, or isn't what its name says
    #[error("{0}")]
    Unreadable(String),
    /// A SketchUp file, and no SketchUp on this PC to read it with
    #[error("SketchUp isn't installed")]
    NeedsSketchUp,
    /// It wants a password
    #[error("protected by a password")]
    Protected,
    /// The file was read and holds nothing that can be drawn
    #[error("nothing to draw in it")]
    Nothing,
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Unreadable(e.to_string())
    }
}

/// The color of surfaces whose file gives none.
pub(crate) const PLAIN: Rgba = [186, 192, 200, 255];

/// Whether a file with this extension (lowercase, no dot) can be read.
pub fn reads(ext: &str) -> bool {
    matches!(
        ext,
        "dwg"
            | "dwt"
            | "dws"
            | "dxf"
            | "fbx"
            | "obj"
            | "gltf"
            | "glb"
            | "dae"
            | "stl"
            | "ply"
            | "off"
            | "3ds"
            | "3mf"
            | "amf"
            | "ifc"
            | "ifczip"
            | "stp"
            | "step"
            | "stpz"
            | "max"
            | "skp"
            | "wrl"
            | "vrml"
            | "gcode"
            | "gco"
            | "nc"
            | "ngc"
            | "tap"
            | "cnc"
            | "plt"
            | "hpgl"
            | "hpg"
            | "kml"
            | "kmz"
            | "gpx"
            | "geojson"
            | "shp"
            | "ttf"
            | "otf"
            | "ttc"
            | "woff"
    )
}

/// Reads the file at `path` by its extension.
pub fn read(path: &Path) -> Result<Scene, Error> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "dwg" | "dwt" | "dws" => cad::read(path, false),
        "dxf" => cad::read(path, true),
        "fbx" | "obj" => mesh::fbx(path),
        "gltf" | "glb" | "dae" => mesh::interchange(path),
        "stl" => mesh::stl(path),
        "ply" => mesh::ply(path),
        "off" => mesh::off(path),
        "3ds" => mesh::studio(path),
        "3mf" => mesh::package(path),
        "amf" => mesh::amf(path),
        "ifc" | "ifczip" => ifc::read(path),
        "max" => max::read(path),
        #[cfg(windows)]
        "skp" => skp::read(path),
        #[cfg(not(windows))]
        "skp" => Err(Error::NeedsSketchUp),
        "stp" | "step" | "stpz" => ifc::step(path),
        "wrl" | "vrml" => plain::vrml(path),
        "gcode" | "gco" | "nc" | "ngc" | "tap" | "cnc" => plain::gcode(path),
        "plt" | "hpgl" | "hpg" => plain::plot(path),
        "kml" | "gpx" => plain::earth(path, false),
        "kmz" => plain::earth(path, true),
        "geojson" => plain::geojson(path),
        "shp" => plain::shapes(path),
        "ttf" | "otf" | "ttc" | "woff" => plain::font(path),
        _ => Err(Error::Unreadable("not a model or a drawing".into())),
    }
}

/// `12345` as `12 345`.
pub(crate) fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('\u{202f}');
        }
        out.push(c);
    }
    out
}

/// A length as the details show it: three digits that count, no more.
pub(crate) fn number(v: f64) -> String {
    let places = match v.abs() {
        a if a >= 1000. => 0,
        a if a >= 10. => 1,
        _ => 3,
    };
    let text = format!("{v:.places$}");
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    }
}
