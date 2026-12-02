//! 3ds Max and Revit files, both OLE compound files ([`super::cfb`]).
//!
//! - 3ds Max: the thumbnail and the document properties in `\x05SummaryInformation` (an OLE
//!   property set, `[MS-OLEPS]`), and the scene totals 3ds Max lists in
//!   `\x05DocumentSummaryInformation` ("3ds Max Version: 26.00", "Vertices: 1234", ...).
//! - Revit: the PNG in `RevitPreview4.0` and the lines of `BasicFileInfo` (UTF-16 text such as
//!   "Format: 2024", "Worksharing: Not enabled", "Central Model Path: ...").

use std::io::{Read, Seek};

use super::cfb::Cfb;
use super::{Fact, ModelInfo, Picture, dib_to_bmp, find_png, u16_le, u32_le, u64_le};

/// Streams are read up to this much (thumbnails and summaries are far smaller).
const STREAM_MAX: u64 = 16 << 20;

const VT_I2: u32 = 2;
const VT_I4: u32 = 3;
const VT_LPSTR: u32 = 30;
const VT_LPWSTR: u32 = 31;
const VT_FILETIME: u32 = 64;
const VT_CF: u32 = 71;
const VT_VARIANT: u32 = 12;
const VT_VECTOR: u32 = 0x1000;

/// A value in a property set, as far as these files use them.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// A whole number
    Int(i64),
    /// Text
    Text(String),
    /// 100 ns intervals since 1601
    Time(u64),
    /// A clipboard picture: (format tag, format, data)
    Clip(i32, u32, Vec<u8>),
    /// A vector of values
    List(Vec<Self>),
    /// A type these files don't need
    Other,
}

/// The first section of a property set stream: (property id, value) pairs.
pub fn property_set(bytes: &[u8]) -> Vec<(u32, Value)> {
    property_sections(bytes)
        .into_iter()
        .next()
        .unwrap_or_default()
}

/// Every section of a property set stream.
pub fn property_sections(bytes: &[u8]) -> Vec<Vec<(u32, Value)>> {
    let mut out = Vec::new();
    if u16_le(bytes, 0) != Some(0xFFFE) {
        return out;
    }
    let sections = u32_le(bytes, 24).unwrap_or(0).min(4) as usize;
    for i in 0..sections {
        let Some(offset) = u32_le(bytes, 28 + i * 20 + 16) else {
            break;
        };
        let Some(section) = bytes.get(offset as usize..) else {
            break;
        };
        out.push(read_section(section));
    }
    out
}

fn read_section(section: &[u8]) -> Vec<(u32, Value)> {
    let mut props = Vec::new();
    let count = u32_le(section, 4).unwrap_or(0).min(1024) as usize;
    let mut codepage = 1252u16;
    let mut raw = Vec::new();
    for i in 0..count {
        let (Some(id), Some(at)) = (u32_le(section, 8 + i * 8), u32_le(section, 12 + i * 8)) else {
            break;
        };
        raw.push((id, at as usize));
        if id == 1
            && let Some(cp) = u16_le(section, at as usize + 4)
        {
            codepage = cp;
        }
    }
    for (id, at) in raw {
        if id == 0 || id == 1 {
            continue;
        }
        if let Some((value, _)) = read_value(section, at, codepage) {
            props.push((id, value));
        }
    }
    props
}

/// A typed value at `at`, and the offset after it.
fn read_value(b: &[u8], at: usize, codepage: u16) -> Option<(Value, usize)> {
    let vt = u32_le(b, at)?;
    let body = at + 4;
    if vt & VT_VECTOR != 0 {
        let item = vt & !VT_VECTOR;
        let n = u32_le(b, body)?.min(4096) as usize;
        let mut at = body + 4;
        let mut items = Vec::with_capacity(n);
        for _ in 0..n {
            let (value, next) = if item == VT_VARIANT {
                read_value(b, at, codepage)?
            } else {
                read_scalar(b, item, at, codepage)?
            };
            items.push(value);
            at = next;
        }
        return Some((Value::List(items), at));
    }
    read_scalar(b, vt, body, codepage)
}

fn read_scalar(b: &[u8], vt: u32, at: usize, codepage: u16) -> Option<(Value, usize)> {
    let pad4 = |n: usize| n.div_ceil(4) * 4;
    Some(match vt {
        VT_I2 => (Value::Int(i64::from(u16_le(b, at)?.cast_signed())), at + 4),
        VT_I4 => (Value::Int(i64::from(u32_le(b, at)?.cast_signed())), at + 4),
        VT_LPSTR => {
            let len = u32_le(b, at)? as usize;
            let raw = b.get(at + 4..at + 4 + len)?;
            let raw = raw.split(|&c| c == 0).next().unwrap_or_default();
            let text = if codepage == 65001 {
                String::from_utf8_lossy(raw).into_owned()
            } else {
                // Windows-1252 and the like: Latin-1 is right for the ASCII names these files use.
                raw.iter().map(|&c| char::from(c)).collect()
            };
            (Value::Text(text), at + 4 + pad4(len))
        }
        VT_LPWSTR => {
            let chars = u32_le(b, at)? as usize;
            let raw = b.get(at + 4..at + 4 + chars * 2)?;
            (Value::Text(super::utf16_le(raw)), at + 4 + pad4(chars * 2))
        }
        VT_FILETIME => (Value::Time(u64_le(b, at)?), at + 8),
        VT_CF => {
            let size = u32_le(b, at)? as usize;
            let tag = u32_le(b, at + 4)?.cast_signed();
            let (format, data_at) = if tag == -1 || tag == -2 {
                (u32_le(b, at + 8)?, at + 12)
            } else {
                (0, at + 8)
            };
            let end = (at + 4 + size).min(b.len());
            let data = b.get(data_at..end)?.to_vec();
            (Value::Clip(tag, format, data), at + 4 + pad4(size))
        }
        _ => (Value::Other, b.len()),
    })
}

/// A clipboard picture as image bytes the app decodes.
fn clip_picture(tag: i32, format: u32, data: &[u8]) -> Option<Picture> {
    if let Some(png) = find_png(data) {
        return Some(Picture::Encoded(png.to_vec()));
    }
    if data.starts_with(b"\xFF\xD8\xFF") {
        return Some(Picture::Encoded(data.to_vec()));
    }
    // CF_DIB (8) as Windows clipboard formats (-1); 3ds Max writes a DIB.
    if (tag == -1 && format == 8) || u32_le(data, 0) == Some(40) {
        return dib_to_bmp(data).map(Picture::Encoded);
    }
    None
}

/// A FILETIME as "YYYY-MM-DD HH:MM" (UTC).
fn filetime(t: u64) -> Option<String> {
    const EPOCH_DIFF: i64 = 11_644_473_600;
    let secs = i64::try_from(t / 10_000_000).ok()? - EPOCH_DIFF;
    if secs <= 0 {
        return None;
    }
    let ts = jiff::Timestamp::from_second(secs).ok()?;
    Some(ts.strftime("%Y-%m-%d %H:%M UTC").to_string())
}

/// What a 3ds Max file tells.
pub fn max_info<R: Read + Seek>(reader: &mut R, len: u64) -> Option<ModelInfo> {
    let mut cfb = Cfb::open(reader, len)?;
    let mut info = ModelInfo::default();
    if let Some(bytes) = cfb.stream("\u{5}SummaryInformation", STREAM_MAX) {
        for (id, value) in property_set(&bytes) {
            match (id, value) {
                (17, Value::Clip(tag, format, data)) => {
                    info.picture = clip_picture(tag, format, &data);
                }
                (2, Value::Text(t)) if !t.trim().is_empty() => {
                    info.facts.push(Fact::key("title", t.trim()));
                }
                (4, Value::Text(t)) if !t.trim().is_empty() => {
                    info.facts.push(Fact::key("author", t.trim()));
                }
                (8, Value::Text(t)) if !t.trim().is_empty() => {
                    info.facts.push(Fact::key("saved_by", t.trim()));
                }
                (13, Value::Time(t)) => {
                    if let Some(t) = filetime(t) {
                        info.facts.push(Fact::key("saved", t));
                    }
                }
                _ => {}
            }
        }
    }
    if let Some(bytes) = cfb.stream("\u{5}DocumentSummaryInformation", STREAM_MAX) {
        info.facts.extend(max_scene_facts(&bytes));
    }
    // Without the summary streams this may be another program's compound file.
    if info.picture.is_none() && info.facts.is_empty() {
        let is_max = cfb
            .entries()
            .iter()
            .any(|e| e.name == "Scene" || e.name == "Config");
        if !is_max {
            return None;
        }
    }
    Some(info)
}

/// The scene totals 3ds Max writes into the document parts ("Vertices: 1234", ...), the lines
/// worth showing, as they are.
fn max_scene_facts(bytes: &[u8]) -> Vec<Fact> {
    const WANTED: &[&str] = &[
        "3ds Max Version",
        "3ds max Version",
        "Saved As Version",
        "Build",
        "Objects",
        "Vertices",
        "Faces",
        "Renderer Name",
        "Render Width",
        "Render Height",
        "Animation Start",
        "Animation End",
    ];
    let mut lines = Vec::new();
    for section in property_sections(bytes) {
        for (_, value) in section {
            collect_text(&value, &mut lines);
        }
    }
    let mut facts = Vec::new();
    for line in lines {
        let Some((key, value)) = line.split_once([':', '=']) else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if value.is_empty() || !WANTED.iter().any(|w| w.eq_ignore_ascii_case(key)) {
            continue;
        }
        if facts
            .iter()
            .any(|f: &Fact| f.label == super::Label::Raw(key.into()))
        {
            continue;
        }
        facts.push(Fact::raw(key, value));
    }
    facts
}

fn collect_text(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Text(t) => out.push(t.clone()),
        Value::List(items) => items.iter().for_each(|v| collect_text(v, out)),
        _ => {}
    }
}

/// What a Revit file (project, family, template) tells.
pub fn revit_info<R: Read + Seek>(reader: &mut R, len: u64) -> Option<ModelInfo> {
    let mut cfb = Cfb::open(reader, len)?;
    let mut info = ModelInfo::default();
    if let Some(bytes) = cfb.stream("RevitPreview4.0", STREAM_MAX)
        && let Some(png) = find_png(&bytes)
    {
        info.picture = Some(Picture::Encoded(png.to_vec()));
    }
    if let Some(bytes) = cfb.stream("BasicFileInfo", STREAM_MAX) {
        info.facts = revit_facts(&bytes);
    }
    if info.picture.is_none() && info.facts.is_empty() {
        let is_revit = cfb
            .entries()
            .iter()
            .any(|e| e.name.starts_with("Revit") || e.name == "Formats" || e.name == "Global");
        if !is_revit {
            return None;
        }
    }
    Some(info)
}

/// The lines of `BasicFileInfo` worth showing. The stream is binary with UTF-16 text in it;
/// older versions write a little differently, so the version also comes from "Autodesk Revit
/// 20xx" when there is no "Format:" line.
pub fn revit_facts(bytes: &[u8]) -> Vec<Fact> {
    let text = best_utf16(bytes);
    let mut facts = Vec::new();
    let mut version = None;
    let mut build = None;
    let mut worksharing = None;
    let mut central = None;
    let mut saved_path = None;
    let mut locale = None;
    for line in text.split(['\r', '\n', '\0']) {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key
            .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != ' ')
            .trim();
        let value = value.trim().trim_matches(char::is_control).to_string();
        if value.is_empty() {
            continue;
        }
        match key {
            "Format" => version = version.or(Some(value)),
            "Build" | "Revit Build" => build = build.or(Some(value)),
            "Worksharing" => worksharing = worksharing.or(Some(value)),
            "Central Model Path" => central = central.or(Some(value)),
            "Last Save Path" => saved_path = saved_path.or(Some(value)),
            "Locale when saved" => locale = locale.or(Some(value)),
            _ => {}
        }
    }
    if version.is_none()
        && let Some(at) = text.find("Autodesk Revit ")
    {
        let year: String = text[at + 15..]
            .chars()
            .skip_while(|c| !c.is_ascii_digit())
            .take(4)
            .collect();
        if year.len() == 4 {
            version = Some(year);
        }
    }
    if let Some(v) = version {
        facts.push(Fact::key("revit_version", format!("Revit {v}")));
    }
    if let Some(b) = build {
        facts.push(Fact::key("build", b));
    }
    if let Some(w) = worksharing {
        facts.push(Fact::key("worksharing", w));
    }
    if let Some(c) = central {
        facts.push(Fact::key("central_model", c));
    }
    if let Some(p) = saved_path {
        facts.push(Fact::key("saved_path", p));
    }
    if let Some(l) = locale {
        facts.push(Fact::key("locale", l));
    }
    facts
}

/// Text from bytes holding UTF-16LE at an unknown alignment: both alignments decoded, the one
/// with more ASCII letters kept.
fn best_utf16(bytes: &[u8]) -> String {
    let decode = |b: &[u8]| -> String {
        let units: Vec<u16> = b
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    };
    let even = decode(bytes);
    let odd = decode(bytes.get(1..).unwrap_or_default());
    let letters = |s: &str| s.chars().filter(char::is_ascii_alphabetic).count();
    if letters(&odd) > letters(&even) {
        odd
    } else {
        even
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::cfb::tests::build;
    use std::io::Cursor;

    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    fn tiny_png() -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend_from_slice(&0u32.to_be_bytes());
        png.extend_from_slice(b"IEND");
        png.extend_from_slice(&[0xAE, 0x42, 0x60, 0x82]);
        png
    }

    /// A property set stream with one section of `props`.
    fn props(list: &[(u32, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&0xFFFEu16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&[0; 16]);
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&[0x11; 16]);
        out.extend_from_slice(&48u32.to_le_bytes());
        let table = 8 + list.len() * 8;
        let mut body = Vec::new();
        let mut index = Vec::new();
        for (id, value) in list {
            index.extend_from_slice(&id.to_le_bytes());
            index.extend_from_slice(&((table + body.len()) as u32).to_le_bytes());
            body.extend_from_slice(value);
            body.resize(body.len().div_ceil(4) * 4, 0);
        }
        let size = (table + body.len()) as u32;
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(list.len() as u32).to_le_bytes());
        out.extend(index);
        out.extend(body);
        out
    }

    fn lpstr(s: &str) -> Vec<u8> {
        let mut v = VT_LPSTR.to_le_bytes().to_vec();
        v.extend_from_slice(&((s.len() + 1) as u32).to_le_bytes());
        v.extend_from_slice(s.as_bytes());
        v.push(0);
        v
    }

    #[test]
    fn max_thumbnail_and_scene() {
        let mut clip = VT_CF.to_le_bytes().to_vec();
        let png = tiny_png();
        clip.extend_from_slice(&((png.len() + 8) as u32).to_le_bytes());
        clip.extend_from_slice(&(-1i32).to_le_bytes());
        clip.extend_from_slice(&8u32.to_le_bytes());
        clip.extend_from_slice(&png);
        let summary = props(&[(4, lpstr("Lan")), (17, clip)]);
        // Document parts: a vector of strings.
        let mut parts = (VT_VECTOR | VT_LPSTR).to_le_bytes().to_vec();
        let lines = ["3ds Max Version: 26.00", "Vertices: 1234", "Unrelated: x"];
        parts.extend_from_slice(&(lines.len() as u32).to_le_bytes());
        for l in lines {
            parts.extend_from_slice(&((l.len() + 1) as u32).to_le_bytes());
            parts.extend_from_slice(l.as_bytes());
            parts.push(0);
            parts.resize(parts.len().div_ceil(4) * 4, 0);
        }
        let doc = props(&[(13, parts)]);
        let file = build(&[
            ("\u{5}SummaryInformation", &summary),
            ("\u{5}DocumentSummaryInformation", &doc),
            ("Scene", b"x"),
        ]);
        let len = file.len() as u64;
        let info = max_info(&mut Cursor::new(file), len).unwrap();
        assert_eq!(info.picture, Some(Picture::Encoded(png)));
        assert_eq!(
            info.facts,
            [
                Fact::key("author", "Lan"),
                Fact::raw("3ds Max Version", "26.00"),
                Fact::raw("Vertices", "1234"),
            ]
        );
    }

    #[test]
    fn revit_preview_and_version() {
        let mut preview = vec![7u8; 300];
        preview.extend(tiny_png());
        let mut basic = vec![4, 0, 0, 0, 1];
        basic.extend(utf16(
            "Worksharing: Not enabled\r\nUsername: \r\nCentral Model Path: \r\nFormat: 2024\r\nBuild: 20230308_1635(x64)\r\nLast Save Path: C:\\Du an\\Nha A.rvt\r\nLocale when saved: ENU\r\n",
        ));
        let file = build(&[("RevitPreview4.0", &preview), ("BasicFileInfo", &basic)]);
        let len = file.len() as u64;
        let info = revit_info(&mut Cursor::new(file), len).unwrap();
        assert_eq!(info.picture, Some(Picture::Encoded(tiny_png())));
        assert_eq!(
            info.facts,
            [
                Fact::key("revit_version", "Revit 2024"),
                Fact::key("build", "20230308_1635(x64)"),
                Fact::key("worksharing", "Not enabled"),
                Fact::key("saved_path", "C:\\Du an\\Nha A.rvt"),
                Fact::key("locale", "ENU"),
            ]
        );
    }

    #[test]
    fn old_revit_version_from_build_text() {
        let facts = revit_facts(&utf16("Autodesk Revit 2016 (Build: 20150220_1215(x64))"));
        assert_eq!(facts[0], Fact::key("revit_version", "Revit 2016"));
    }

    #[test]
    fn filetimes() {
        // 2024-01-02 03:04 UTC
        let secs: u64 = 1_704_164_640 + 11_644_473_600;
        assert_eq!(filetime(secs * 10_000_000).unwrap(), "2024-01-02 03:04 UTC");
    }
}
