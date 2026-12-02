//! CAD, BIM and 3D files: what the preview can show without the program that made
//! them. Each reader takes the file's bytes (through `Read + Seek`) and gives back a picture, when
//! the file has one or one can be drawn, and a list of facts for the Info list.
//!
//! - STL: read whole (ASCII or binary) and drawn here with a small software renderer
//!   ([`stl`]); facts are the triangle count, the size of the bounding box, area and volume.
//! - SketchUp (`.skp`): the PNG thumbnail SketchUp stores in the file, and the version that saved
//!   it ([`skp`]).
//! - AutoCAD (`.dwg`, `.dwt`): the preview image in the file's header (BMP or PNG) and the format
//!   version ([`dwg`]). The drawing itself is not read: its format is closed.
//! - AutoCAD DXF (`.dxf`): read whole and drawn here, lines on paper ([`dxf`]).
//! - 3ds Max (`.max`) and Revit (`.rvt`, `.rfa`, `.rte`, `.rft`): both are OLE compound files
//!   ([`cfb`]). 3ds Max keeps a thumbnail and scene totals in its summary streams, Revit a PNG
//!   preview and the version and worksharing state ([`ole`]).
//! - IFC (`.ifc`): the header (schema, application, author) and the number of each kind of
//!   building element, counted in one pass over the file ([`ifc`]). No geometry is drawn.
//! - Tekla Structures (`.db1`): the model folder's name and its drawings ([`tekla`]); the
//!   database itself is closed.
//!
//! Nothing here panics on a broken file: a reader that doesn't find what it expects returns
//! `None`, or fewer facts.

pub mod cfb;
pub mod dwg;
pub mod dxf;
pub mod ifc;
pub mod ole;
pub mod skp;
pub mod stl;
pub mod tekla;

use std::io::{Read, Seek};

/// Which reader a file goes to, by its extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelKind {
    /// STL mesh
    Stl,
    /// SketchUp model
    SketchUp,
    /// AutoCAD drawing
    Dwg,
    /// AutoCAD drawing exchange file
    Dxf,
    /// 3ds Max scene
    Max,
    /// Revit project, family or template
    Revit,
    /// IFC model
    Ifc,
    /// Tekla Structures database
    Tekla,
}

impl ModelKind {
    /// The reader for a lowercase extension without the dot.
    pub fn for_extension(ext: &str) -> Option<Self> {
        Some(match ext {
            "stl" => Self::Stl,
            "skp" | "skb" => Self::SketchUp,
            "dwg" | "dwt" => Self::Dwg,
            "dxf" => Self::Dxf,
            "max" => Self::Max,
            "rvt" | "rfa" | "rte" | "rft" => Self::Revit,
            "ifc" => Self::Ifc,
            "db1" => Self::Tekla,
            _ => return None,
        })
    }

    /// Whether reading needs the whole file in memory (STL is drawn from all its triangles); the
    /// others seek to what they need or stream.
    pub const fn reads_whole(self) -> bool {
        matches!(self, Self::Stl | Self::Dxf)
    }
}

/// A fact's label: a key the app translates (`preview.model.<key>`), or a name shown as it is
/// (IFC entity names like `IfcWall`, which are the same in every language).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Label {
    /// Translated by the app as `preview.model.<key>`
    Key(&'static str),
    /// Shown as it is
    Raw(String),
}

/// One row of the Info list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fact {
    /// What the row is
    pub label: Label,
    /// The row's value, ready to show
    pub value: String,
}

impl Fact {
    /// A row with a translated label.
    pub fn key(key: &'static str, value: impl Into<String>) -> Self {
        Self {
            label: Label::Key(key),
            value: value.into(),
        }
    }

    /// A row with a label shown as it is.
    pub fn raw(label: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            label: Label::Raw(label.into()),
            value: value.into(),
        }
    }
}

/// A picture of the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picture {
    /// An image file's bytes (PNG, JPEG or BMP), decoded by the app like any image
    Encoded(Vec<u8>),
    /// Pixels drawn here: RGBA8, straight alpha, rows top to bottom
    Rgba {
        /// Width in pixels
        width: u32,
        /// Height in pixels
        height: u32,
        /// The pixels
        rgba: Vec<u8>,
    },
}

/// What the preview shows for a file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelInfo {
    /// The file's own picture, or one drawn of it
    pub picture: Option<Picture>,
    /// Rows for the Info list, in order
    pub facts: Vec<Fact>,
}

/// Where a Tekla model's database sits, for [`read`]: the folder's name and the names of the
/// files in its `drawings` folder (the app lists them; this crate doesn't touch the disk).
#[derive(Clone, Debug, Default)]
pub struct Surroundings {
    /// The model folder's name
    pub folder_name: Option<String>,
    /// File names in the model's `drawings` folder
    pub drawings: Vec<String>,
}

/// Read a file of `kind`. `len` is the file's size. `max_side` bounds a drawn picture.
pub fn read<R: Read + Seek>(
    kind: ModelKind,
    reader: &mut R,
    len: u64,
    max_side: u32,
    around: &Surroundings,
) -> Option<ModelInfo> {
    match kind {
        ModelKind::Stl => {
            let mut bytes = Vec::new();
            reader.take(stl::MAX_BYTES).read_to_end(&mut bytes).ok()?;
            stl::info(&bytes, max_side)
        }
        ModelKind::SketchUp => skp::info(reader, len),
        ModelKind::Dwg => dwg::info(reader, len),
        ModelKind::Dxf => {
            let mut bytes = Vec::new();
            reader.take(dxf::MAX_BYTES).read_to_end(&mut bytes).ok()?;
            dxf::info(&bytes, max_side)
        }
        ModelKind::Max => ole::max_info(reader, len),
        ModelKind::Revit => ole::revit_info(reader, len),
        ModelKind::Ifc => ifc::info(reader, len),
        ModelKind::Tekla => Some(tekla::info(len, around)),
    }
}

/// A BMP file around a device-independent bitmap (a `BITMAPINFOHEADER` and its pixels, as
/// clipboards and DWG previews store them), so an image decoder takes it.
pub(crate) fn dib_to_bmp(dib: &[u8]) -> Option<Vec<u8>> {
    let header_size = u32_le(dib, 0)?;
    if !(12..=124).contains(&header_size) || dib.len() < header_size as usize {
        return None;
    }
    let (bits, colors_used) = if header_size == 12 {
        (u32::from(u16_le(dib, 10)?), 0)
    } else {
        (u32::from(u16_le(dib, 14)?), u32_le(dib, 32)?)
    };
    let compression = if header_size >= 20 {
        u32_le(dib, 16)?
    } else {
        0
    };
    let palette_entry = if header_size == 12 { 3 } else { 4 };
    let palette = if colors_used > 0 {
        colors_used.min(256)
    } else if bits <= 8 {
        1 << bits
    } else {
        0
    };
    // BI_BITFIELDS with a 40-byte header keeps three masks after it.
    let masks = if header_size == 40 && compression == 3 {
        12
    } else {
        0
    };
    let offset = 14 + header_size + palette * palette_entry + masks;
    let total = u32::try_from(dib.len()).ok()?.checked_add(14)?;
    let mut out = Vec::with_capacity(dib.len() + 14);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&total.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&offset.to_le_bytes());
    out.extend_from_slice(dib);
    Some(out)
}

/// The PNG starting at `start` in `bytes`, through its `IEND` chunk.
pub(crate) fn png_at(bytes: &[u8], start: usize) -> Option<&[u8]> {
    const SIG: &[u8] = b"\x89PNG\r\n\x1a\n";
    let rest = bytes.get(start..)?;
    if !rest.starts_with(SIG) {
        return None;
    }
    let mut at = SIG.len();
    loop {
        let len = usize::try_from(u32_be(rest, at)?).ok()?;
        let kind = rest.get(at + 4..at + 8)?;
        let end = at.checked_add(12)?.checked_add(len)?;
        if end > rest.len() {
            return None;
        }
        at = end;
        if kind == b"IEND" {
            return rest.get(..at);
        }
    }
}

/// The first whole PNG in `bytes`.
pub(crate) fn find_png(bytes: &[u8]) -> Option<&[u8]> {
    let mut from = 0;
    while let Some(ix) = find(&bytes[from..], b"\x89PNG\r\n\x1a\n") {
        let at = from + ix;
        if let Some(png) = png_at(bytes, at) {
            return Some(png);
        }
        from = at + 1;
    }
    None
}

pub(crate) fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

pub(crate) fn u16_le(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

pub(crate) fn u32_le(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

pub(crate) fn u64_le(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

pub(crate) fn u32_be(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// UTF-16LE text up to the first NUL.
pub(crate) fn utf16_le(b: &[u8]) -> String {
    let units: Vec<u16> = b
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

/// A number with thin grouping (`12 345`), as counts are shown in the Info list.
pub(crate) fn group(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('\u{202f}');
        }
        out.push(c);
    }
    out
}

/// Read `len` bytes at `offset`.
pub(crate) fn read_at<R: Read + Seek>(r: &mut R, offset: u64, len: usize) -> Option<Vec<u8>> {
    r.seek(std::io::SeekFrom::Start(offset)).ok()?;
    let mut buf = vec![0; len];
    r.read_exact(&mut buf).ok()?;
    Some(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_by_extension() {
        assert_eq!(ModelKind::for_extension("rvt"), Some(ModelKind::Revit));
        assert_eq!(ModelKind::for_extension("rfa"), Some(ModelKind::Revit));
        assert_eq!(ModelKind::for_extension("ifc"), Some(ModelKind::Ifc));
        assert_eq!(ModelKind::for_extension("txt"), None);
    }

    #[test]
    fn groups_digits() {
        assert_eq!(group(5), "5");
        assert_eq!(group(1234), "1\u{202f}234");
        assert_eq!(group(1_234_567), "1\u{202f}234\u{202f}567");
    }

    #[test]
    fn wraps_a_dib() {
        // 1×1, 24-bit
        let mut dib = Vec::new();
        dib.extend_from_slice(&40u32.to_le_bytes());
        dib.extend_from_slice(&1i32.to_le_bytes());
        dib.extend_from_slice(&1i32.to_le_bytes());
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&24u16.to_le_bytes());
        dib.extend_from_slice(&[0; 24]);
        dib.extend_from_slice(&[0, 0, 255, 0]);
        let bmp = dib_to_bmp(&dib).unwrap();
        assert_eq!(&bmp[..2], b"BM");
        assert_eq!(u32_le(&bmp, 10), Some(54));
    }

    #[test]
    fn finds_a_png() {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend_from_slice(&0u32.to_be_bytes());
        png.extend_from_slice(b"IEND");
        png.extend_from_slice(&[1, 2, 3, 4]);
        let mut file = b"junk\x89PNG broken".to_vec();
        file.extend_from_slice(&png);
        file.extend_from_slice(b"tail");
        assert_eq!(find_png(&file), Some(&png[..]));
    }
}
