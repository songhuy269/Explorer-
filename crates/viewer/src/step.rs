//! The text coding of STEP and IFC files (ISO 10303-21): numbered records, each a type and its
//! values. Records are found in one pass and read when asked for, so a file of hundreds of
//! megabytes isn't held twice.

use std::collections::HashMap;

/// A value of a record.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Val {
    Ref(u32),
    Num(f64),
    Text(String),
    /// A word between dots, without them
    Word(String),
    List(Vec<Self>),
    /// A value with its type said
    Typed(String, Vec<Self>),
    Nothing,
}

impl Val {
    pub(crate) fn id(&self) -> Option<u32> {
        match self {
            Self::Ref(id) => Some(*id),
            _ => None,
        }
    }

    pub(crate) fn num(&self) -> Option<f64> {
        match self {
            Self::Num(n) => Some(*n),
            Self::Typed(_, v) => v.first()?.num(),
            _ => None,
        }
    }

    pub(crate) fn list(&self) -> &[Self] {
        match self {
            Self::List(v) => v,
            _ => &[],
        }
    }

    pub(crate) fn text(&self) -> &str {
        match self {
            Self::Text(t) | Self::Word(t) => t,
            _ => "",
        }
    }

    /// `.T.`
    pub(crate) fn yes(&self) -> bool {
        matches!(self, Self::Word(w) if w == "T")
    }

    pub(crate) fn numbers(&self) -> Vec<f64> {
        self.list().iter().filter_map(Self::num).collect()
    }

    /// The records a list names.
    pub(crate) fn ids(&self) -> Vec<u32> {
        self.list().iter().filter_map(Self::id).collect()
    }
}

/// A record: its type, without `IFC` and underscores, and its values.
#[derive(Clone, Debug)]
pub(crate) struct Record {
    pub(crate) name: String,
    pub(crate) args: Vec<Val>,
    /// A record of several types at once: each with its own values
    pub(crate) parts: Vec<(String, Vec<Val>)>,
}

static NOTHING: Val = Val::Nothing;

impl Record {
    pub(crate) fn arg(&self, i: usize) -> &Val {
        self.args.get(i).unwrap_or(&NOTHING)
    }

    pub(crate) fn id(&self, i: usize) -> Option<u32> {
        self.arg(i).id()
    }

    pub(crate) fn num(&self, i: usize) -> Option<f64> {
        self.arg(i).num()
    }

    /// The values of one of its types.
    pub(crate) fn part(&self, name: &str) -> Option<&[Val]> {
        self.parts
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| &v[..])
    }
}

/// A file's records.
pub(crate) struct File {
    bytes: Vec<u8>,
    /// Where each record's type begins
    places: HashMap<u32, usize>,
    /// The records in the file's order
    pub(crate) order: Vec<u32>,
    /// STEP records begin with a name that IFC's don't have
    pub(crate) lead: usize,
}

impl File {
    pub(crate) fn open(bytes: Vec<u8>) -> Option<Self> {
        let head = &bytes[..bytes.len().min(4096)];
        if !head.windows(9).any(|w| w == b"ISO-10303") {
            return None;
        }
        let mut places = HashMap::new();
        let mut order = Vec::new();
        let mut at = bytes.windows(5).position(|w| w == b"DATA;")?;
        let mut fresh = true;
        while at < bytes.len() {
            match bytes[at] {
                b'\'' => {
                    at += 1;
                    while at < bytes.len() && bytes[at] != b'\'' {
                        at += 1;
                    }
                }
                b'/' if bytes.get(at + 1) == Some(&b'*') => {
                    while at < bytes.len() && !bytes[at..].starts_with(b"*/") {
                        at += 1;
                    }
                }
                b';' => fresh = true,
                b'#' if fresh => {
                    let mut id = 0_u32;
                    at += 1;
                    while let Some(d) = bytes.get(at).filter(|b| b.is_ascii_digit()) {
                        id = id.wrapping_mul(10).wrapping_add(u32::from(d - b'0'));
                        at += 1;
                    }
                    while bytes.get(at).is_some_and(|b| *b != b'=') {
                        at += 1;
                    }
                    places.insert(id, at + 1);
                    order.push(id);
                    fresh = false;
                }
                _ => {}
            }
            at += 1;
        }
        let ifc = head.windows(4).any(|w| w.eq_ignore_ascii_case(b"IFC2"))
            || head.windows(4).any(|w| w.eq_ignore_ascii_case(b"IFC4"));
        Some(Self {
            bytes,
            places,
            order,
            lead: usize::from(!ifc),
        })
    }

    /// The type of a record, reading nothing else of it.
    pub(crate) fn name(&self, id: u32) -> String {
        self.places.get(&id).map_or_default(|at| {
            Parser {
                bytes: &self.bytes,
                at: *at,
            }
            .word()
        })
    }

    pub(crate) fn get(&self, id: u32) -> Option<Record> {
        let mut from = Parser {
            bytes: &self.bytes,
            at: *self.places.get(&id)?,
        };
        from.skip();
        if from.peek() == Some(b'(') {
            from.at += 1;
            let mut parts = Vec::new();
            loop {
                from.skip();
                if matches!(from.peek(), None | Some(b')' | b';')) {
                    break;
                }
                let name = from.word();
                if name.is_empty() {
                    break;
                }
                parts.push((name, from.values(0)?));
            }
            return Some(Record {
                name: parts
                    .iter()
                    .map(|(n, _)| &n[..])
                    .collect::<Vec<_>>()
                    .join("+"),
                args: Vec::new(),
                parts,
            });
        }
        let name = from.word();
        Some(Record {
            name,
            args: from.values(0)?,
            parts: Vec::new(),
        })
    }

    /// Three numbers of a point or a direction; missing ones are nought.
    pub(crate) fn triple(&self, id: u32) -> Option<[f64; 3]> {
        let record = self.get(id)?;
        let v = record.arg(self.lead).numbers();
        (!v.is_empty()).then(|| std::array::from_fn(|i| v.get(i).copied().unwrap_or(0.)))
    }

    /// The text before the records.
    pub(crate) fn header(&self, name: &str) -> Option<Vec<Val>> {
        let end = self.bytes.windows(5).position(|w| w == b"DATA;")?;
        let at = self.bytes[..end]
            .windows(name.len())
            .position(|w| w == name.as_bytes())?;
        Parser {
            bytes: &self.bytes,
            at: at + name.len(),
        }
        .values(0)
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn skip(&mut self) {
        loop {
            while self.peek().is_some_and(|b| b.is_ascii_whitespace()) {
                self.at += 1;
            }
            if !self.bytes[self.at.min(self.bytes.len())..].starts_with(b"/*") {
                return;
            }
            while self.at < self.bytes.len() && !self.bytes[self.at..].starts_with(b"*/") {
                self.at += 1;
            }
            self.at += 2;
        }
    }

    /// A type's name as it is compared here.
    fn word(&mut self) -> String {
        self.skip();
        let from = self.at;
        while self
            .peek()
            .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            self.at += 1;
        }
        let mut name: String = self.bytes[from..self.at]
            .iter()
            .filter(|b| **b != b'_')
            .map(|b| b.to_ascii_uppercase() as char)
            .collect();
        if name.starts_with("IFC") {
            name.drain(..3);
        }
        name
    }

    fn values(&mut self, deep: u8) -> Option<Vec<Val>> {
        self.skip();
        if self.peek() != Some(b'(') || deep > 30 {
            return None;
        }
        self.at += 1;
        let mut out = Vec::new();
        loop {
            self.skip();
            match self.peek()? {
                b')' => {
                    self.at += 1;
                    return Some(out);
                }
                b',' => self.at += 1,
                _ => out.push(self.value(deep)?),
            }
        }
    }

    fn value(&mut self, deep: u8) -> Option<Val> {
        let from = self.at;
        Some(match self.peek()? {
            b'(' => Val::List(self.values(deep + 1)?),
            b'#' => {
                self.at += 1;
                while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                    self.at += 1;
                }
                Val::Ref(
                    std::str::from_utf8(&self.bytes[from + 1..self.at])
                        .ok()?
                        .parse()
                        .ok()?,
                )
            }
            b'\'' => {
                let mut raw = Vec::new();
                self.at += 1;
                loop {
                    let b = self.peek()?;
                    self.at += 1;
                    if b == b'\'' {
                        // Two in a row are one of the text.
                        if self.peek() != Some(b'\'') {
                            break;
                        }
                        self.at += 1;
                    }
                    raw.push(b);
                }
                Val::Text(decoded(&raw))
            }
            b'.' if !self.bytes.get(from + 1).is_some_and(u8::is_ascii_digit) => {
                self.at += 1;
                while self.peek()? != b'.' {
                    self.at += 1;
                }
                self.at += 1;
                Val::Word(String::from_utf8_lossy(&self.bytes[from + 1..self.at - 1]).into_owned())
            }
            b'$' | b'*' => {
                self.at += 1;
                Val::Nothing
            }
            b'"' => {
                self.at += 1;
                while self.peek()? != b'"' {
                    self.at += 1;
                }
                self.at += 1;
                Val::Nothing
            }
            b'0'..=b'9' | b'-' | b'+' | b'.' => {
                while self
                    .peek()
                    .is_some_and(|b| matches!(b, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E'))
                {
                    self.at += 1;
                }
                let text = std::str::from_utf8(&self.bytes[from..self.at]).ok()?;
                Val::Num(text.trim_end_matches('.').parse().unwrap_or(0.))
            }
            b if b.is_ascii_alphabetic() => {
                let name = self.word();
                Val::Typed(name, self.values(deep + 1)?)
            }
            _ => return None,
        })
    }
}

/// Letters beyond ASCII are written as codes: `\X2\1EA1\X0\`, `\X\E9`, `\S\i`.
fn decoded(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    if !text.contains('\\') {
        return text.into_owned();
    }
    let mut out = String::new();
    let mut rest = &text[..];
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if let Some(codes) = rest.strip_prefix(r"\X2\")
            && let Some(end) = codes.find(r"\X0\")
        {
            let units: Vec<u16> = codes.as_bytes()[..end]
                .as_chunks::<4>()
                .0
                .iter()
                .filter_map(|c| u16::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok())
                .collect();
            out.push_str(&String::from_utf16_lossy(&units));
            rest = &codes[end + 4..];
        } else if let Some(code) = rest.strip_prefix(r"\X\")
            && let Some(byte) = code.get(..2).and_then(|c| u8::from_str_radix(c, 16).ok())
        {
            out.push(byte as char);
            rest = &code[2..];
        } else if let Some(c) = rest.strip_prefix(r"\S\").and_then(|r| r.chars().next()) {
            out.push(char::from_u32(u32::from(c) + 128).unwrap_or(c));
            rest = &rest[3 + c.len_utf8()..];
        } else {
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}
