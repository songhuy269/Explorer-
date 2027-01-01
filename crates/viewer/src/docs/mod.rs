//! Documents the preview shows as text, sheets, slides or a picture and that `arke-formats` doesn't
//! read: Office's old binary files, OpenDocument, RTF, mail, e-books, and pictures of formats
//! Windows doesn't know. What counts is what they say, not how the program that made them lays it
//! out. Read in the model host like the models.

mod html;
mod mail;
mod odf;
mod pictures;
mod powerpoint;
mod rtf;
mod sheets;
pub(crate) mod vietnamese;
mod word;

use std::io::{self, Read, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::Error;

/// Begins what [`Doc::write`] writes.
pub const DOC_BEGINS: &[u8; 8] = b"SHdocum1";
/// The largest file read.
const MAX_FILE: u64 = 512 << 20;
/// Blocks and characters kept of a text.
const MAX_BLOCKS: usize = 1_500;
const MAX_CHARS: usize = 400_000;
/// Rows and columns kept of a table in a text.
const MAX_TABLE: usize = 2_000;

/// A run of text with one formatting.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    /// The text
    pub text: String,
    /// Bold
    pub bold: bool,
    /// Italic
    pub italic: bool,
}

/// A piece of a text, in order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Block {
    /// A heading of this level, from 1
    Heading(u8, Vec<Span>),
    /// A paragraph, empty for a blank line
    Paragraph(Vec<Span>),
    /// A list item, this deep (0 outermost)
    Item(u8, Vec<Span>),
    /// A table's rows of cell texts
    Table(Vec<Vec<String>>),
    /// A page ends here
    PageBreak,
    /// A picture stands here
    Image,
    /// Something known of the file (who sent a mail): a key the app translates, and the value; a
    /// value of `@` and seconds since 1970 is a time
    Fact(String, String),
}

/// A sheet's cell.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cell {
    /// Its text
    pub text: String,
    /// A number or a date, set to the right
    pub numeric: bool,
}

/// One sheet of a workbook.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sheet {
    /// The names of all visible sheets
    pub names: Vec<String>,
    /// Which of them this is
    pub index: usize,
    /// The cells, from A1
    pub rows: Vec<Vec<Cell>>,
    /// Rows the sheet has in all
    pub total_rows: u32,
    /// More columns than are here
    pub more_cols: bool,
    /// Joined cells: first row and column, rows and columns covered
    pub merges: Vec<[u32; 4]>,
}

/// A slide's text.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slide {
    /// Its title
    pub title: String,
    /// The other lines and how deep they are set
    pub lines: Vec<(u8, String)>,
}

/// What a document shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Doc {
    /// Text
    Text {
        /// Its pieces
        blocks: Vec<Block>,
        /// There is more than is kept
        cut: bool,
    },
    /// One sheet
    Sheet(Sheet),
    /// Slides
    Slides(Vec<Slide>),
    /// A picture, four bytes a pixel (red, green, blue, opacity)
    Picture {
        /// Its width
        width: u32,
        /// Its height
        height: u32,
        /// The pixels
        #[serde(skip)]
        rgba: Vec<u8>,
        /// The file's own size; `None` for a small picture standing for the file
        own: Option<(u32, u32)>,
    },
}

impl Doc {
    /// Writes it for [`Self::read`] in another process.
    pub fn write(&self, out: &mut impl Write) -> io::Result<()> {
        let text = serde_json::to_vec(self)?;
        out.write_all(DOC_BEGINS)?;
        out.write_all(&(text.len() as u64).to_le_bytes())?;
        out.write_all(&text)?;
        if let Self::Picture { rgba, .. } = self {
            out.write_all(rgba)?;
        }
        Ok(())
    }

    /// Reads what [`Self::write`] wrote, after [`DOC_BEGINS`].
    pub fn read(from: &mut impl Read) -> io::Result<Self> {
        let broken = || io::Error::new(io::ErrorKind::InvalidData, "a broken document");
        let mut len = [0; 8];
        from.read_exact(&mut len)?;
        let len = u64::from_le_bytes(len);
        if len > 1 << 30 {
            return Err(broken());
        }
        let mut text = Vec::new();
        from.take(len).read_to_end(&mut text)?;
        let mut doc: Self = serde_json::from_slice(&text)?;
        if let Self::Picture {
            width,
            height,
            rgba,
            ..
        } = &mut doc
        {
            let size = u64::from(*width) * u64::from(*height) * 4;
            if size == 0 || size > 1 << 31 {
                return Err(broken());
            }
            from.take(size).read_to_end(rgba)?;
            if rgba.len() as u64 != size {
                return Err(broken());
            }
        }
        Ok(doc)
    }
}

/// What kind of thing a file with this extension (lowercase) shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocKind {
    /// Text
    Text,
    /// Sheets
    Sheet,
    /// Slides
    Slides,
    /// A picture
    Picture,
}

/// The kind of a file with this extension (lowercase, no dot), if it can be read here.
pub fn doc_kind(ext: &str) -> Option<DocKind> {
    Some(match ext {
        "doc" | "dot" | "rtf" | "odt" | "ott" | "fodt" | "fb2" | "eml" | "msg" | "mht"
        | "mhtml" | "ipynb" => DocKind::Text,
        "xls" | "xlt" | "xla" | "xlsb" | "ods" | "ots" => DocKind::Sheet,
        "ppt" | "pps" | "pot" | "odp" | "otp" => DocKind::Slides,
        _ if pictures::reads(ext) => DocKind::Picture,
        _ => return None,
    })
}

/// Whether the picture of a file with this extension is the file's own content, not one that
/// stands for it.
pub fn is_picture(ext: &str) -> bool {
    pictures::whole(ext)
}

/// Reads the document at `path`; `sheet` is which sheet of a workbook, `side` the longest side a
/// picture needs.
pub fn read_doc(path: &Path, sheet: usize, side: u32) -> Result<Doc, Error> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let size = std::fs::metadata(path)?.len();
    if size > MAX_FILE {
        return Err(Error::Unreadable("too large".into()));
    }
    if size == 0 {
        return Err(Error::Nothing);
    }
    let kind = doc_kind(&ext).ok_or_else(|| broken("not a document"))?;
    if kind == DocKind::Picture {
        return pictures::read(path, &ext, side);
    }
    let bytes = std::fs::read(path)?;
    let mut doc = match ext.as_str() {
        "odt" | "ott" | "odp" | "otp" => odf::package(&bytes)?,
        "fodt" => odf::flat(&bytes)?,
        "fb2" => odf::book(&bytes)?,
        "eml" | "mht" | "mhtml" => mail::eml(&bytes)?,
        "msg" => mail::msg(&bytes)?,
        "ipynb" => notebook(&bytes)?,
        _ => by_content(&bytes, kind, sheet)?,
    };
    vietnamese::restore(&mut doc, &bytes);
    let empty = match &doc {
        Doc::Text { blocks, .. } => blocks.is_empty(),
        Doc::Slides(slides) => slides.is_empty(),
        Doc::Sheet(_) | Doc::Picture { .. } => false,
    };
    if empty { Err(Error::Nothing) } else { Ok(doc) }
}

/// Old Office names stand for many things: programs export HTML or RTF as `.xls` and `.doc`.
fn by_content(bytes: &[u8], kind: DocKind, sheet: usize) -> Result<Doc, Error> {
    let start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(0);
    let start = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        3
    } else {
        start
    };
    let head = &bytes[start..bytes.len().min(start + 2_000)];
    if head.starts_with(b"{\\rtf") {
        return rtf::read(&bytes[start..]);
    }
    let marked = head.first() == Some(&b'<') || bytes.starts_with(&[0xFF, 0xFE, b'<']);
    if marked {
        let text = html::decode(bytes, None);
        let doc = html::page(&text);
        return if kind == DocKind::Sheet {
            sheets::from_tables(doc, &text)
        } else {
            Ok(doc)
        };
    }
    if head.starts_with(b"MIME-Version") {
        return mail::eml(bytes);
    }
    // Values with tabs between them.
    let tabs = !bytes.starts_with(&[0xD0, 0xCF]) && !head.contains(&0) && head.contains(&b'\t');
    if kind == DocKind::Sheet && tabs {
        return Ok(sheets::from_lines(&html::decode(bytes, None)));
    }
    match kind {
        DocKind::Sheet => sheets::read(bytes, sheet),
        DocKind::Slides => powerpoint::read(bytes),
        DocKind::Text | DocKind::Picture => word::read(bytes),
    }
}

/// A Jupyter notebook: its notes, and its code and what that printed as they are.
fn notebook(bytes: &[u8]) -> Result<Doc, Error> {
    let root: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|e| Error::Unreadable(e.to_string()))?;
    let lines = |v: &serde_json::Value| -> String {
        match v {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Array(parts) => {
                parts.iter().filter_map(|p| p.as_str()).collect::<String>()
            }
            _ => String::new(),
        }
    };
    let mut page = Page::default();
    for cell in root["cells"].as_array().into_iter().flatten() {
        let text = lines(&cell["source"]);
        if cell["cell_type"] == "markdown" {
            for line in text.lines() {
                let level = line.bytes().take_while(|b| *b == b'#').count();
                let line = line.trim_start_matches('#').trim();
                page.text(line);
                match u8::try_from(level) {
                    Ok(level @ 1..=6) => page.heading(level),
                    _ => page.paragraph(),
                }
            }
        } else {
            page.text(text.trim_end());
            page.paragraph();
            for output in cell["outputs"].as_array().into_iter().flatten() {
                let said = lines(&output["text"]) + &lines(&output["data"]["text/plain"]);
                if !said.trim().is_empty() {
                    page.italic = true;
                    page.text(said.trim_end());
                    page.paragraph();
                    page.italic = false;
                }
                if output["data"]["image/png"].is_string() {
                    page.block(Block::Image);
                }
            }
        }
    }
    Ok(page.finish())
}

fn broken(what: &str) -> Error {
    Error::Unreadable(what.to_owned())
}

/// Collects a text piece by piece.
#[derive(Default)]
struct Page {
    blocks: Vec<Block>,
    spans: Vec<Span>,
    bold: bool,
    italic: bool,
    chars: usize,
    cut: bool,
}

impl Page {
    fn text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if self.chars >= MAX_CHARS {
            self.cut = true;
            return;
        }
        self.chars += text.len();
        match self.spans.last_mut() {
            Some(s) if s.bold == self.bold && s.italic == self.italic => s.text.push_str(text),
            _ => self.spans.push(Span {
                text: text.to_owned(),
                bold: self.bold,
                italic: self.italic,
            }),
        }
    }

    fn block(&mut self, block: Block) {
        if self.blocks.len() >= MAX_BLOCKS {
            self.cut = true;
            return;
        }
        // Blank lines and pictures in a row say no more than one.
        let blank = |b: &Block| matches!(b, Block::Paragraph(s) if s.is_empty());
        let again = self.blocks.last().is_some_and(|last| {
            (blank(last) && blank(&block))
                || (matches!(last, Block::Image) && matches!(block, Block::Image))
                || (matches!(last, Block::PageBreak) && matches!(block, Block::PageBreak))
        });
        if !again {
            self.blocks.push(block);
        }
    }

    fn take(&mut self) -> Vec<Span> {
        let mut spans = std::mem::take(&mut self.spans);
        if spans.iter().all(|s| s.text.trim().is_empty()) {
            spans.clear();
        }
        spans
    }

    fn plain(&mut self) -> String {
        let text: String = self.take().into_iter().map(|s| s.text).collect();
        text.trim().to_owned()
    }

    fn paragraph(&mut self) {
        let spans = self.take();
        self.block(Block::Paragraph(spans));
    }

    /// Ends the paragraph only if something is in it.
    fn end(&mut self) {
        let spans = self.take();
        if !spans.is_empty() {
            self.block(Block::Paragraph(spans));
        }
    }

    fn heading(&mut self, level: u8) {
        let spans = self.take();
        if !spans.is_empty() {
            self.block(Block::Heading(level.clamp(1, 6), spans));
        }
    }

    fn item(&mut self, depth: u8) {
        let spans = self.take();
        if !spans.is_empty() {
            self.block(Block::Item(depth.min(8), spans));
        }
    }

    fn table(&mut self, mut rows: Vec<Vec<String>>) {
        rows.retain(|r| !r.is_empty());
        if rows.len() > MAX_TABLE {
            rows.truncate(MAX_TABLE);
            self.cut = true;
        }
        if !rows.is_empty() {
            self.chars += rows.iter().flatten().map(String::len).sum::<usize>();
            self.block(Block::Table(rows));
        }
    }

    fn finish(mut self) -> Doc {
        self.end();
        let blank = |b: Option<&Block>| matches!(b, Some(Block::Paragraph(s)) if s.is_empty());
        while blank(self.blocks.last()) {
            self.blocks.pop();
        }
        let lead = self.blocks.iter().take_while(|b| blank(Some(b))).count();
        self.blocks.drain(..lead);
        Doc::Text {
            blocks: self.blocks,
            cut: self.cut,
        }
    }
}

/// A file made by an old Office program.
fn compound(bytes: &[u8]) -> Result<Streams<'_>, Error> {
    Ok(Streams(std::io::Cursor::new(bytes)))
}

/// The named streams in it.
struct Streams<'b>(std::io::Cursor<&'b [u8]>);

impl Streams<'_> {
    fn get(&mut self, name: &str) -> Option<Vec<u8>> {
        let len = self.0.get_ref().len() as u64;
        arke_formats::models::cfb::Cfb::open(&mut self.0, len)?.stream_in_root(name, MAX_FILE)
    }
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        b.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        b.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

/// The same as a place in a file.
fn at(b: &[u8], from: usize) -> Option<usize> {
    u32_at(b, from).map(|v| v as usize)
}

fn utf16(b: &[u8]) -> String {
    char::decode_utf16(b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])))
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}
