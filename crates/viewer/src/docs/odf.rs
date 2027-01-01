//! Documents that are XML: OpenDocument texts and presentations, FictionBook, and newer Office
//! files under an old name.

use std::collections::HashMap;
use std::io::{Cursor, Read};

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use super::{Block, Doc, Page, Slide, Span, broken};
use crate::Error;

/// The most XML read.
const MAX_XML: u64 = 200 << 20;

fn member(bytes: &[u8], name: &str) -> Result<Vec<u8>, Error> {
    let mut zip =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| Error::Unreadable(e.to_string()))?;
    let part = zip.by_name(name).map_err(|e| match e {
        zip::result::ZipError::UnsupportedArchive(_) => Error::Protected,
        e => Error::Unreadable(e.to_string()),
    })?;
    let mut out = Vec::new();
    part.take(MAX_XML).read_to_end(&mut out)?;
    Ok(out)
}

fn attribute(e: &BytesStart<'_>, name: &str) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|a| a.key.local_name().as_ref() == name)
        .and_then(|a| {
            a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .ok()
                .map(std::borrow::Cow::into_owned)
        })
}

pub(super) fn package(bytes: &[u8]) -> Result<Doc, Error> {
    // A password leaves the text scrambled.
    if let Ok(list) = member(bytes, "META-INF/manifest.xml")
        && String::from_utf8_lossy(&list).contains("encryption-data")
    {
        return Err(Error::Protected);
    }
    flat(&member(bytes, "content.xml")?)
}

pub(super) fn flat(xml: &[u8]) -> Result<Doc, Error> {
    let xml = String::from_utf8_lossy(xml);
    let mut reader = Reader::from_str(&xml);
    let mut page = Page::default();
    let mut slides: Vec<Slide> = Vec::new();
    // Styles that are bold or italic.
    let mut styles: HashMap<String, (bool, bool)> = HashMap::new();
    let mut style = String::new();
    let mut look = vec![(false, false)];
    let (mut lists, mut level) = (0_u8, 1_u8);
    // Tables in one another: rows, and whether a cell is open.
    let mut tables: Vec<Vec<Vec<String>>> = Vec::new();
    let mut cells = 0_usize;
    let mut repeat = 1_usize;
    let (mut text, mut notes, mut title) = (0_usize, 0_usize, false);
    loop {
        let event = reader
            .read_event()
            .map_err(|e| Error::Unreadable(e.to_string()))?;
        let empty = matches!(event, Event::Empty(_));
        match event {
            Event::Start(e) | Event::Empty(e) => match e.local_name().as_ref() {
                "style" => style = attribute(&e, "name").unwrap_or_default(),
                "text-properties" => {
                    let bold = attribute(&e, "font-weight").is_some_and(|w| w == "bold");
                    let italic = attribute(&e, "font-style").is_some_and(|w| w == "italic");
                    if bold || italic {
                        styles.insert(style.clone(), (bold, italic));
                    }
                }
                name @ ("p" | "h") => {
                    if empty {
                        if cells == 0 && slides.is_empty() {
                            page.paragraph();
                        }
                        continue;
                    }
                    text += 1;
                    level = attribute(&e, "outline-level")
                        .and_then(|l| l.parse().ok())
                        .unwrap_or(1);
                    let named = attribute(&e, "style-name").unwrap_or_default();
                    if name == "p" && named == "Title" {
                        level = 0;
                    }
                    look.push(styles.get(&named).copied().unwrap_or_default());
                }
                "span" if !empty => {
                    let named = attribute(&e, "style-name").unwrap_or_default();
                    let before = look.last().copied().unwrap_or_default();
                    look.push(styles.get(&named).copied().unwrap_or(before));
                }
                "s" if text > 0 => {
                    let count = attribute(&e, "c").and_then(|c| c.parse().ok()).unwrap_or(1);
                    page.text(&" ".repeat(usize::min(count, 200)));
                }
                "tab" if text > 0 => page.text("\t"),
                "line-break" if text > 0 => page.text("\n"),
                "list" if !empty => lists = lists.saturating_add(1),
                "table" if !empty => {
                    if tables.is_empty() {
                        page.end();
                    }
                    tables.push(Vec::new());
                }
                "table-row" => {
                    if let Some(table) = tables.last_mut() {
                        table.push(Vec::new());
                    }
                }
                "table-cell" | "covered-table-cell" => {
                    repeat = attribute(&e, "number-columns-repeated")
                        .and_then(|n| n.parse().ok())
                        .unwrap_or(1);
                    if empty {
                        put_cell(&mut tables, String::new(), repeat);
                    } else {
                        cells += 1;
                    }
                }
                "frame" => title = attribute(&e, "class").is_some_and(|c| c == "title"),
                "image" if cells == 0 && slides.is_empty() && page.spans.is_empty() => {
                    page.block(Block::Image);
                }
                "page" if !empty => slides.push(Slide::default()),
                // What the speaker reads, comments, and what was deleted.
                "notes" | "annotation" | "tracked-changes" if !empty => notes += 1,
                _ => {}
            },
            Event::Text(t) if text > 0 && notes == 0 => {
                (page.bold, page.italic) = look.last().copied().unwrap_or_default();
                let said = t.xml_content(quick_xml::XmlVersion::Implicit1_0);
                page.text(&said.replace(['\n', '\r'], " "));
            }
            Event::GeneralRef(r) if text > 0 && notes == 0 => {
                if let Ok(Some(c)) = r.resolve_char_ref() {
                    page.text(c.encode_utf8(&mut [0; 4]));
                } else if let Some(t) = quick_xml::escape::resolve_predefined_entity(&r) {
                    page.text(t);
                }
            }
            Event::End(e) => match e.local_name().as_ref() {
                name @ ("p" | "h") => {
                    text = text.saturating_sub(1);
                    look.pop();
                    if notes > 0 {
                        page.spans.clear();
                    } else if let Some(slide) = slides.last_mut() {
                        let line = page.plain();
                        if line.is_empty() {
                        } else if title && slide.title.is_empty() {
                            slide.title = line;
                        } else if slide.lines.len() < 200 {
                            slide.lines.push((lists.saturating_sub(1), line));
                        }
                    } else if cells > 0 {
                        page.text("\n");
                    } else if name == "h" || level == 0 {
                        page.heading(level.max(1));
                    } else if lists > 0 {
                        page.item(lists - 1);
                    } else {
                        page.paragraph();
                    }
                }
                "span" => {
                    look.pop();
                }
                "list" => lists = lists.saturating_sub(1),
                "table-cell" => {
                    cells = cells.saturating_sub(1);
                    let said = page.plain();
                    put_cell(&mut tables, said, repeat);
                    repeat = 1;
                }
                "table" => {
                    if let Some(rows) = tables.pop() {
                        if tables.is_empty() {
                            page.table(rows);
                        } else {
                            for row in rows {
                                page.text(&row.join("  "));
                                page.text("\n");
                            }
                        }
                    }
                }
                "notes" | "annotation" | "tracked-changes" => notes = notes.saturating_sub(1),
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        if page.cut {
            break;
        }
    }
    Ok(if slides.is_empty() {
        page.finish()
    } else {
        Doc::Slides(slides)
    })
}

fn put_cell(tables: &mut [Vec<Vec<String>>], text: String, repeat: usize) {
    if let Some(row) = tables.last_mut().and_then(|t| t.last_mut()) {
        // The empty rest of a row is one cell repeated a thousand times.
        let times = if text.is_empty() {
            repeat.min(20)
        } else {
            repeat.min(100)
        };
        for _ in 0..times {
            row.push(text.clone());
        }
    }
}

/// A FictionBook.
pub(super) fn book(xml: &[u8]) -> Result<Doc, Error> {
    let xml = super::html::decode(xml, None);
    let mut reader = Reader::from_str(&xml);
    reader.config_mut().check_end_names = false;
    let mut page = Page::default();
    let (mut sections, mut title, mut inside, mut head) = (0_u8, false, false, false);
    while let Ok(event) = reader.read_event() {
        match event {
            Event::Start(e) => match e.local_name().as_ref() {
                "section" => sections = sections.saturating_add(1),
                "title" => title = true,
                "book-title" if head => inside = true,
                "title-info" => head = true,
                "p" | "v" | "subtitle" | "text-author" => inside = true,
                "strong" => page.bold = true,
                "emphasis" => page.italic = true,
                "binary" => break,
                _ => {}
            },
            Event::Empty(e) => match e.local_name().as_ref() {
                "image" => page.block(Block::Image),
                "empty-line" => page.paragraph(),
                _ => {}
            },
            Event::Text(t) if inside => {
                let said = t.xml_content(quick_xml::XmlVersion::Implicit1_0);
                page.text(&said);
            }
            Event::GeneralRef(r) if inside => {
                if let Ok(Some(c)) = r.resolve_char_ref() {
                    page.text(c.encode_utf8(&mut [0; 4]));
                } else if let Some(t) = quick_xml::escape::resolve_predefined_entity(&r) {
                    page.text(t);
                }
            }
            Event::End(e) => match e.local_name().as_ref() {
                "section" => sections = sections.saturating_sub(1),
                "title" => title = false,
                "title-info" => head = false,
                "book-title" if inside => {
                    page.heading(1);
                    inside = false;
                }
                "p" | "v" | "subtitle" | "text-author" => {
                    inside = false;
                    if title {
                        page.heading(sections.clamp(1, 5) + 1);
                    } else {
                        page.end();
                    }
                }
                "strong" => page.bold = false,
                "emphasis" => page.italic = false,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        if page.cut {
            break;
        }
    }
    Ok(page.finish())
}

/// A `.docx` named `.doc`.
pub(super) fn word_package(bytes: &[u8]) -> Result<Doc, Error> {
    use arke_formats::office::{self, Block as From, OfficeError};
    if !bytes.starts_with(b"PK") {
        return Err(
            if bytes.starts_with(&[0xD0, 0xCF]) && holds(bytes, "EncryptedPackage") {
                Error::Protected
            } else {
                broken("not a Word document")
            },
        );
    }
    let doc = office::read_document(Cursor::new(bytes)).map_err(|e| match e {
        OfficeError::Protected => Error::Protected,
        e => Error::Unreadable(e.to_string()),
    })?;
    let spans = |list: Vec<office::Span>| {
        list.into_iter()
            .map(|s| Span {
                text: s.text,
                bold: s.bold,
                italic: s.italic,
            })
            .collect()
    };
    Ok(Doc::Text {
        cut: doc.truncated,
        blocks: doc
            .blocks
            .into_iter()
            .map(|b| match b {
                From::Heading { level, spans: s } => Block::Heading(level, spans(s)),
                From::Paragraph(s) => Block::Paragraph(spans(s)),
                From::ListItem { depth, spans: s } => Block::Item(depth, spans(s)),
                From::Table(rows) => Block::Table(rows),
                From::PageBreak => Block::PageBreak,
                From::Image => Block::Image,
            })
            .collect(),
    })
}

/// A `.pptx` named `.ppt`.
pub(super) fn slides_package(bytes: &[u8]) -> Result<Doc, Error> {
    if !bytes.starts_with(b"PK") {
        return Err(if holds(bytes, "EncryptedPackage") {
            Error::Protected
        } else {
            broken("not a presentation")
        });
    }
    let deck = arke_formats::office::read_presentation(Cursor::new(bytes))
        .map_err(|e| Error::Unreadable(e.to_string()))?;
    Ok(Doc::Slides(
        deck.slides
            .into_iter()
            .map(|s| Slide {
                title: s.title,
                lines: s.lines,
            })
            .collect(),
    ))
}

/// Whether an old compound file has a stream with this name.
pub(super) fn holds(bytes: &[u8], name: &str) -> bool {
    let mut reader = Cursor::new(bytes);
    arke_formats::models::cfb::Cfb::open(&mut reader, bytes.len() as u64)
        .is_some_and(|f| f.entries().iter().any(|e| e.name == name))
}
