//! IFC models (STEP physical files, ISO 10303-21): the header and a count of the building
//! elements, in one streaming pass (records end with `;`). Strings are decoded from STEP's
//! escapes (`\X2\...\X0\` for Unicode, so Vietnamese or Chinese names show right).
//!
//! No geometry is read: drawing IFC needs a full geometry kernel.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};

use super::{Fact, ModelInfo, group};

/// Files are counted up to this much; past it the counts say they are partial.
const SCAN_MAX: u64 = 1 << 30;
/// The longest type name looked at (IFC's own are at most 50 letters).
const NAME_MAX: usize = 64;
/// Only this much of a record is kept (point lists can be huge; the start is what's read).
const RECORD_MAX: usize = 1 << 20;

/// Element types counted, in the order they are listed, with the types folded into them.
const COUNTED: &[(&str, &[&str])] = &[
    ("IfcBuildingStorey", &["IFCBUILDINGSTOREY"]),
    ("IfcSpace", &["IFCSPACE"]),
    (
        "IfcWall",
        &["IFCWALL", "IFCWALLSTANDARDCASE", "IFCWALLELEMENTEDCASE"],
    ),
    (
        "IfcSlab",
        &["IFCSLAB", "IFCSLABSTANDARDCASE", "IFCSLABELEMENTEDCASE"],
    ),
    ("IfcColumn", &["IFCCOLUMN", "IFCCOLUMNSTANDARDCASE"]),
    ("IfcBeam", &["IFCBEAM", "IFCBEAMSTANDARDCASE"]),
    ("IfcMember", &["IFCMEMBER", "IFCMEMBERSTANDARDCASE"]),
    ("IfcPlate", &["IFCPLATE", "IFCPLATESTANDARDCASE"]),
    ("IfcFooting", &["IFCFOOTING"]),
    ("IfcPile", &["IFCPILE"]),
    ("IfcRoof", &["IFCROOF"]),
    ("IfcStair", &["IFCSTAIR", "IFCSTAIRFLIGHT"]),
    ("IfcRamp", &["IFCRAMP", "IFCRAMPFLIGHT"]),
    ("IfcRailing", &["IFCRAILING"]),
    ("IfcDoor", &["IFCDOOR", "IFCDOORSTANDARDCASE"]),
    ("IfcWindow", &["IFCWINDOW", "IFCWINDOWSTANDARDCASE"]),
    ("IfcCovering", &["IFCCOVERING"]),
    ("IfcCurtainWall", &["IFCCURTAINWALL"]),
    ("IfcReinforcingBar", &["IFCREINFORCINGBAR"]),
    ("IfcReinforcingMesh", &["IFCREINFORCINGMESH"]),
    (
        "IfcMechanicalFastener",
        &["IFCMECHANICALFASTENER", "IFCFASTENER"],
    ),
    ("IfcDiscreteAccessory", &["IFCDISCRETEACCESSORY"]),
    ("IfcPipeSegment", &["IFCPIPESEGMENT", "IFCFLOWSEGMENT"]),
    ("IfcDuctSegment", &["IFCDUCTSEGMENT"]),
    ("IfcCableCarrierSegment", &["IFCCABLECARRIERSEGMENT"]),
    (
        "IfcFlowTerminal",
        &[
            "IFCFLOWTERMINAL",
            "IFCSANITARYTERMINAL",
            "IFCAIRTERMINAL",
            "IFCLIGHTFIXTURE",
        ],
    ),
    (
        "IfcFurnishingElement",
        &["IFCFURNISHINGELEMENT", "IFCFURNITURE"],
    ),
    ("IfcBuildingElementProxy", &["IFCBUILDINGELEMENTPROXY"]),
];

/// Decode a STEP string's body (between the quotes).
pub fn decode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let b = raw.as_bytes();
    let mut i = 0;
    let hex = |s: &[u8]| {
        std::str::from_utf8(s)
            .ok()
            .and_then(|s| u32::from_str_radix(s, 16).ok())
    };
    while i < b.len() {
        if b[i] == b'\'' && b.get(i + 1) == Some(&b'\'') {
            out.push('\'');
            i += 2;
        } else if b[i..].starts_with(b"\\X2\\") {
            // UTF-16 code units, 4 hex digits each, up to \X0\.
            let mut j = i + 4;
            let mut units = Vec::new();
            while j + 4 <= b.len() && !b[j..].starts_with(b"\\X0\\") {
                match hex(&b[j..j + 4]).and_then(|u| u16::try_from(u).ok()) {
                    Some(u) => units.push(u),
                    None => break,
                }
                j += 4;
            }
            out.push_str(&String::from_utf16_lossy(&units));
            i = if b[j..].starts_with(b"\\X0\\") {
                j + 4
            } else {
                j
            };
        } else if b[i..].starts_with(b"\\X4\\") {
            let mut j = i + 4;
            while j + 8 <= b.len() && !b[j..].starts_with(b"\\X0\\") {
                if let Some(c) = hex(&b[j..j + 8]).and_then(char::from_u32) {
                    out.push(c);
                }
                j += 8;
            }
            i = if b[j..].starts_with(b"\\X0\\") {
                j + 4
            } else {
                j
            };
        } else if b[i..].starts_with(b"\\X\\") && i + 5 <= b.len() {
            if let Some(c) = hex(&b[i + 3..i + 5]).and_then(char::from_u32) {
                out.push(c);
            }
            i += 5;
        } else if b[i..].starts_with(b"\\S\\") && i + 3 < b.len() {
            out.push(char::from(b[i + 3].wrapping_add(128)));
            i += 4;
        } else if b[i..].starts_with(b"\\P") && b.get(i + 3) == Some(&b'\\') {
            // Code page switch: ignored.
            i += 4;
        } else if b[i..].starts_with(b"\\\\") {
            out.push('\\');
            i += 2;
        } else {
            // Copy one UTF-8 character (IFC4 files sometimes hold raw UTF-8).
            let len = utf8_len(b[i]);
            out.push_str(&String::from_utf8_lossy(&b[i..(i + len).min(b.len())]));
            i += len;
        }
    }
    out
}

const fn utf8_len(first: u8) -> usize {
    match first {
        0xF0.. => 4,
        0xE0.. => 3,
        0xC0.. => 2,
        _ => 1,
    }
}

/// The top-level arguments of `NAME(a, 'b', (c, d), ...)`: strings decoded, lists kept as
/// their text.
fn args(record: &str) -> Vec<Arg> {
    let Some(open) = record.find('(') else {
        return Vec::new();
    };
    let body = &record[open + 1..];
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    let mut in_str = false;
    let bytes = body.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if in_str {
            if c == b'\'' {
                if bytes.get(i + 1) == Some(&b'\'') {
                    i += 1;
                } else {
                    in_str = false;
                }
            }
        } else {
            match c {
                b'\'' => in_str = true,
                b'(' => depth += 1,
                b')' if depth == 0 => {
                    out.push(Arg::of(&body[start..i]));
                    return out;
                }
                b')' => depth -= 1,
                b',' if depth == 0 => {
                    out.push(Arg::of(&body[start..i]));
                    start = i + 1;
                }
                _ => {}
            }
        }
        i += 1;
    }
    out
}

#[derive(Debug, PartialEq)]
enum Arg {
    Str(String),
    List(Vec<String>),
    Other,
}

impl Arg {
    fn of(raw: &str) -> Self {
        let raw = raw.trim();
        if raw.len() >= 2 && raw.starts_with('\'') && raw.ends_with('\'') {
            Self::Str(decode(&raw[1..raw.len() - 1]))
        } else if raw.starts_with('(') {
            Self::List(
                args(raw)
                    .into_iter()
                    .filter_map(|a| match a {
                        Self::Str(s) if !s.is_empty() => Some(s),
                        _ => None,
                    })
                    .collect(),
            )
        } else {
            Self::Other
        }
    }

    fn text(&self) -> Option<String> {
        match self {
            Self::Str(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
            Self::List(items) if !items.is_empty() => Some(items.join(", ")),
            _ => None,
        }
    }
}

/// The header and element counts of an IFC file; `None` if it isn't a STEP file.
#[expect(
    clippy::too_many_lines,
    reason = "one pass over the records, with the header and the counts side by side"
)]
pub fn info<R: Read + Seek>(reader: &mut R, len: u64) -> Option<ModelInfo> {
    reader.seek(SeekFrom::Start(0)).ok()?;
    let mut input = BufReader::with_capacity(1 << 16, reader.take(SCAN_MAX));
    let mut record = Vec::with_capacity(4096);
    let mut header: Vec<Fact> = Vec::new();
    let (mut schema, mut project, mut site, mut building) = (None, None, None, None);
    let mut counts: HashMap<&'static str, u64> = HashMap::new();
    let by_name: HashMap<&'static [u8], &'static str> = COUNTED
        .iter()
        .flat_map(|(label, names)| names.iter().map(move |name| (name.as_bytes(), *label)))
        .collect();
    let mut entities = 0u64;
    let mut read = 0u64;
    let mut seen_iso = false;
    loop {
        record.clear();
        let n = read_record(&mut input, &mut record)?;
        if n == 0 {
            break;
        }
        read += n as u64;
        let line = record.trim_ascii_start();
        if !seen_iso {
            if !line.starts_with(b"ISO-10303-21") {
                return None;
            }
            seen_iso = true;
            continue;
        }
        if let Some(rest) = line.strip_prefix(b"#") {
            entities += 1;
            // Only the type's name is looked at of nearly all records (a model has millions).
            let Some(eq) = rest.iter().position(|&c| c == b'=') else {
                continue;
            };
            let after = rest[eq + 1..].trim_ascii_start();
            let name_len = after
                .iter()
                .position(|c| !(c.is_ascii_alphanumeric() || *c == b'_'))
                .unwrap_or(after.len());
            let mut name = [0u8; NAME_MAX];
            let Some(name) = name.get_mut(..name_len) else {
                continue;
            };
            name.copy_from_slice(&after[..name_len]);
            name.make_ascii_uppercase();
            let name = &*name;
            if let Some(&label) = by_name.get(name) {
                *counts.entry(label).or_default() += 1;
                continue;
            }
            // Name is the third attribute of these.
            let slot = match name {
                b"IFCPROJECT" if project.is_none() => &mut project,
                b"IFCSITE" if site.is_none() => &mut site,
                b"IFCBUILDING" if building.is_none() => &mut building,
                _ => continue,
            };
            let a = args(&String::from_utf8_lossy(after));
            *slot = a
                .get(2)
                .and_then(Arg::text)
                .or_else(|| a.get(3).and_then(Arg::text));
            continue;
        }
        let text = String::from_utf8_lossy(line);
        let text = text.as_ref();
        if text.starts_with("FILE_NAME") {
            let a = args(text);
            let mut put = |key, ix: usize| {
                if let Some(v) = a.get(ix).and_then(Arg::text) {
                    header.push(Fact::key(key, v));
                }
            };
            put("ifc_application", 5);
            put("ifc_preprocessor", 4);
            put("author", 2);
            put("organization", 3);
            put("ifc_timestamp", 1);
        } else if text.starts_with("FILE_SCHEMA") {
            schema = args(text).first().and_then(Arg::text);
        } else if text.starts_with("FILE_DESCRIPTION")
            && let Some(view) = args(text).first().and_then(Arg::text)
        {
            header.push(Fact::key("ifc_view", view));
        }
    }
    if !seen_iso {
        return None;
    }
    let mut facts = Vec::new();
    if let Some(s) = schema {
        facts.push(Fact::key("ifc_schema", s));
    }
    for (key, value) in [
        ("ifc_project", project),
        ("ifc_site", site),
        ("ifc_building", building),
    ] {
        if let Some(v) = value {
            facts.push(Fact::key(key, v));
        }
    }
    // Header order: application first, view last.
    header.sort_by_key(|f| match &f.label {
        super::Label::Key("ifc_view") => 1,
        _ => 0,
    });
    facts.extend(header);
    let partial = read < len;
    let entity_note = if partial { " +" } else { "" };
    facts.push(Fact::key(
        "ifc_entities",
        format!("{}{entity_note}", group(entities)),
    ));
    for (label, _) in COUNTED {
        if let Some(&n) = counts.get(label) {
            facts.push(Fact::raw(*label, format!("{}{entity_note}", group(n))));
        }
    }
    Some(ModelInfo {
        picture: None,
        facts,
    })
}

/// One record through its `;` (outside strings), without the `;`. Returns the bytes consumed,
/// 0 at the end. Comments are left out; a record past [`RECORD_MAX`] keeps only its start.
fn read_record<B: BufRead>(input: &mut B, out: &mut Vec<u8>) -> Option<usize> {
    let mut consumed = 0;
    let mut in_str = false;
    let mut in_comment = false;
    let mut prev = 0u8;
    loop {
        let buf = input.fill_buf().ok()?;
        if buf.is_empty() {
            return Some(consumed);
        }
        let mut end = None;
        for (i, &c) in buf.iter().enumerate() {
            if in_comment {
                if prev == b'*' && c == b'/' {
                    in_comment = false;
                    prev = 0;
                    continue;
                }
            } else if in_str {
                if c == b'\'' {
                    in_str = false;
                }
                if out.len() < RECORD_MAX {
                    out.push(c);
                }
            } else if prev == b'/' && c == b'*' {
                // The '/' went in already.
                if out.last() == Some(&b'/') {
                    out.pop();
                }
                in_comment = true;
                prev = 0;
                continue;
            } else if c == b';' {
                end = Some(i);
                break;
            } else {
                if c == b'\'' {
                    in_str = true;
                }
                if out.len() < RECORD_MAX {
                    out.push(c);
                }
            }
            prev = c;
        }
        let take = end.map_or(buf.len(), |e| e + 1);
        input.consume(take);
        consumed += take;
        if end.is_some() {
            return Some(consumed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const SAMPLE: &str = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('ViewDefinition [CoordinationView_V2.0]'),'2;1');
FILE_NAME('Nha A.ifc','2024-05-01T10:00:00',('Nguy\\X2\\1EC5\\X0\\n V\\X2\\0103\\X0\\n A'),('Cty X'),'IFC Exporter 24.1','Autodesk Revit 2024 (ENU)','');
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#1= IFCPROJECT('0YvctVUKr0kugbFTf53O9L',#2,'D\\X2\\1EF1\\X0\\ \\X2\\00E1\\X0\\n; A',$,$,$,$,(#20),#7);
#5= IFCBUILDING('2',#2,'Toa nha',$,$,$,$,$,.ELEMENT.,$,$,$);
/* a comment; with a semicolon */
#10= IFCWALLSTANDARDCASE('a',#2,'Wall ''x''',$,$,$,$,$);
#11=IFCWALL('b',#2,'Wall',$,$,$,$,$,$);
#12= IFCBEAM('c',#2,$,$,$,$,$,$,$);
#13= IFCBUILDINGSTOREY('d',#2,'Tang 1',$,$,$,$,$,.ELEMENT.,0.);
ENDSEC;
END-ISO-10303-21;
";

    #[test]
    fn decodes_strings() {
        assert_eq!(decode("Nguy\\X2\\1EC5\\X0\\n"), "Nguyễn");
        assert_eq!(decode("It''s"), "It's");
        assert_eq!(decode("\\X\\E9t\\X\\E9"), "été");
        assert_eq!(decode("\\X4\\0001F600\\X0\\"), "😀");
    }

    #[test]
    fn header_and_counts() {
        let len = SAMPLE.len() as u64;
        let info = info(&mut Cursor::new(SAMPLE.as_bytes()), len).unwrap();
        let facts: Vec<(String, &str)> = info
            .facts
            .iter()
            .map(|f| {
                let l = match &f.label {
                    super::super::Label::Key(k) => (*k).to_string(),
                    super::super::Label::Raw(r) => r.clone(),
                };
                (l, f.value.as_str())
            })
            .collect();
        let get = |k: &str| facts.iter().find(|(l, _)| l == k).map(|(_, v)| *v);
        assert_eq!(get("ifc_schema"), Some("IFC4"));
        assert_eq!(get("ifc_project"), Some("Dự án; A"));
        assert_eq!(get("ifc_building"), Some("Toa nha"));
        assert_eq!(get("author"), Some("Nguyễn Văn A"));
        assert_eq!(get("ifc_application"), Some("Autodesk Revit 2024 (ENU)"));
        assert_eq!(
            get("ifc_view"),
            Some("ViewDefinition [CoordinationView_V2.0]")
        );
        assert_eq!(get("ifc_entities"), Some("6"));
        assert_eq!(get("IfcWall"), Some("2"));
        assert_eq!(get("IfcBeam"), Some("1"));
        assert_eq!(get("IfcBuildingStorey"), Some("1"));
        assert_eq!(get("IfcSlab"), None);
    }

    #[test]
    fn not_ifc() {
        let text = b"hello; world;";
        assert!(info(&mut Cursor::new(&text[..]), 13).is_none());
    }
}
