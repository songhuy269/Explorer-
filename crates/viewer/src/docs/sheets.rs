//! Workbooks `arke-formats` doesn't read: Excel's old `.xls` and binary `.xlsb`, OpenDocument
//! sheets, and the tables programs write as HTML under those names.

use std::io::Cursor;

use calamine::{Data, Reader as _, SheetVisible, Sheets};

use super::{Block, Cell, Doc, Sheet};
use crate::Error;

/// Rows and columns shown.
const ROWS: usize = arke_formats::office::SHEET_ROWS as usize;
const COLS: usize = arke_formats::office::SHEET_COLS as usize;

pub(super) fn read(bytes: &[u8], wanted: usize) -> Result<Doc, Error> {
    let wrong = |e: calamine::Error| {
        let text = e.to_string();
        if text.to_ascii_lowercase().contains("password")
            || text.contains("encrypt")
            || super::odf::holds(bytes, "EncryptedPackage")
        {
            Error::Protected
        } else {
            Error::Unreadable(text)
        }
    };
    // By what the file is, so that what is wrong with it is told of the right kind.
    let from = Cursor::new(bytes);
    let mut book: Sheets<_> = if !bytes.starts_with(b"PK") {
        Sheets::Xls(calamine::Xls::new(from).map_err(|e| wrong(e.into()))?)
    } else if holds(bytes, b"xl/workbook.bin") {
        Sheets::Xlsb(calamine::Xlsb::new(from).map_err(|e| wrong(e.into()))?)
    } else if holds(bytes, b"content.xml") {
        Sheets::Ods(calamine::Ods::new(from).map_err(|e| wrong(e.into()))?)
    } else {
        Sheets::Xlsx(calamine::Xlsx::new(from).map_err(|e| wrong(e.into()))?)
    };
    let names: Vec<String> = book
        .sheets_metadata()
        .iter()
        .filter(|s| s.visible == SheetVisible::Visible)
        .map(|s| s.name.clone())
        .collect();
    let index = wanted.min(names.len().saturating_sub(1));
    let Some(name) = names.get(index) else {
        return Err(Error::Nothing);
    };
    let range = book.worksheet_range(name).map_err(wrong)?;
    let (top, left) = range.start().unwrap_or((0, 0));
    let (bottom, right) = range.end().unwrap_or((0, 0));
    let (top, left) = (top as usize, left as usize);
    let mut rows: Vec<Vec<Cell>> = vec![Vec::new(); top.min(ROWS)];
    for row in range.rows().take(ROWS.saturating_sub(top)) {
        let mut cells = vec![Cell::default(); left.min(COLS)];
        cells.extend(row.iter().take(COLS.saturating_sub(left)).map(cell));
        while cells.last().is_some_and(|c| c.text.is_empty()) {
            cells.pop();
        }
        rows.push(cells);
    }
    while rows.last().is_some_and(Vec::is_empty) {
        rows.pop();
    }
    let merges = match &mut book {
        Sheets::Xls(b) => b.merge_cells_by_sheet_name(name).ok(),
        _ => None,
    };
    let merges = merges
        .unwrap_or_default()
        .into_iter()
        .map(|d| {
            let (a, b) = (d.start, d.end);
            [
                a.0,
                a.1,
                b.0.saturating_sub(a.0) + 1,
                b.1.saturating_sub(a.1) + 1,
            ]
        })
        .take(4_000)
        .collect();
    Ok(Doc::Sheet(Sheet {
        names,
        index,
        rows,
        total_rows: bottom + 1,
        more_cols: right as usize >= COLS,
        merges,
    }))
}

/// Whether a zip names this member.
fn holds(bytes: &[u8], name: &[u8]) -> bool {
    bytes.windows(name.len()).any(|w| w == name)
}

fn cell(data: &Data) -> Cell {
    let (text, numeric) = match data {
        Data::Empty => (String::new(), false),
        Data::String(s) => (s.trim_end().to_owned(), false),
        Data::Float(f) => (plain(*f), true),
        Data::Int(i) => (i.to_string(), true),
        Data::Bool(b) => (if *b { "TRUE" } else { "FALSE" }.to_owned(), false),
        Data::DateTime(d) => {
            let (y, mo, d_, h, mi, s, _) = d.to_ymd_hms_milli();
            let text = if d.is_duration() || d.as_f64() < 1. {
                format!("{h}:{mi:02}:{s:02}")
            } else if (h, mi, s) == (0, 0, 0) {
                format!("{d_:02}/{mo:02}/{y}")
            } else {
                format!("{d_:02}/{mo:02}/{y} {h:02}:{mi:02}")
            };
            (text, true)
        }
        Data::DateTimeIso(t) => (day_first(t), true),
        Data::DurationIso(t) => (t.clone(), true),
        Data::Error(e) => (e.to_string(), false),
    };
    Cell { text, numeric }
}

/// `2027-01-02T09:30:00` as the old workbooks' dates are written above.
fn day_first(iso: &str) -> String {
    let (date, time) = iso.split_once('T').unwrap_or((iso, ""));
    let mut parts = date.split('-');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(y), Some(m), Some(d), None) => {
            let time = time.get(..5).unwrap_or_default();
            format!("{d}/{m}/{y} {time}").trim_end().to_owned()
        }
        _ => iso.replace('T', " "),
    }
}

/// A number as a sheet shows one without a format: 15 digits that count.
fn plain(v: f64) -> String {
    if v == v.trunc() && v.abs() < 1e15 {
        return format!("{v:.0}");
    }
    let digits = v.abs().log10().floor() as i32;
    if (-5..15).contains(&digits) {
        let places = (11 - digits).clamp(0, 15) as usize;
        let text = format!("{v:.places$}");
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        format!("{v:E}")
    }
}

/// Whether a text is a number as people write them.
fn numeric(text: &str) -> bool {
    text.chars().any(|c| c.is_ascii_digit())
        && text
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '-' | '%' | ' '))
}

/// Lines of values with tabs between them.
pub(super) fn from_lines(text: &str) -> Doc {
    let rows: Vec<Vec<Cell>> = text
        .lines()
        .take(ROWS)
        .map(|line| {
            line.split('\t')
                .take(COLS)
                .map(|v| {
                    let text = v.trim().trim_matches('"').to_owned();
                    Cell {
                        numeric: numeric(&text),
                        text,
                    }
                })
                .collect()
        })
        .collect();
    Doc::Sheet(Sheet {
        names: vec!["Sheet1".into()],
        total_rows: u32::try_from(text.lines().count()).unwrap_or(u32::MAX),
        rows,
        ..Sheet::default()
    })
}

/// A page of HTML named as a sheet: its tables are the sheet, one under the other.
pub(super) fn from_tables(doc: Doc, html: &str) -> Result<Doc, Error> {
    let Doc::Text { blocks, .. } = doc else {
        return Ok(doc);
    };
    let mut rows: Vec<Vec<Cell>> = Vec::new();
    for block in blocks {
        let texts: Vec<Vec<String>> = match block {
            Block::Table(table) => table,
            Block::Heading(_, spans) | Block::Paragraph(spans) | Block::Item(_, spans) => {
                vec![vec![spans.into_iter().map(|s| s.text).collect()]]
            }
            _ => continue,
        };
        rows.extend(texts.into_iter().map(|row| {
            row.into_iter()
                .map(|text| Cell {
                    numeric: numeric(&text),
                    text,
                })
                .collect()
        }));
    }
    if rows.is_empty() {
        // Excel's own XML of 2003 has no HTML tables.
        rows = xml_rows(html);
    }
    if rows.is_empty() {
        return Err(Error::Nothing);
    }
    let total = u32::try_from(rows.len()).unwrap_or(u32::MAX);
    rows.truncate(ROWS);
    Ok(Doc::Sheet(Sheet {
        names: vec!["Sheet1".into()],
        total_rows: total,
        rows,
        ..Sheet::default()
    }))
}

/// The first sheet of "XML Spreadsheet 2003".
fn xml_rows(xml: &str) -> Vec<Vec<Cell>> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut rows: Vec<Vec<Cell>> = Vec::new();
    let (mut data, mut numeric) = (None::<String>, false);
    let index = |e: &quick_xml::events::BytesStart<'_>| {
        e.attributes()
            .flatten()
            .find(|a| a.key.local_name().as_ref() == "Index")
            .and_then(|a| a.value.parse::<usize>().ok())
            .filter(|n| (1..=ROWS).contains(n))
    };
    while let Ok(event) = reader.read_event() {
        match event {
            Event::Start(e) | Event::Empty(e) => match e.local_name().as_ref() {
                "Row" => {
                    if let Some(n) = index(&e) {
                        while rows.len() + 1 < n {
                            rows.push(Vec::new());
                        }
                    }
                    rows.push(Vec::new());
                }
                "Cell" => {
                    if let Some(row) = rows.last_mut() {
                        if let Some(n) = index(&e).filter(|n| *n <= COLS) {
                            while row.len() + 1 < n {
                                row.push(Cell::default());
                            }
                        }
                        row.push(Cell::default());
                    }
                }
                "Data" => {
                    data = Some(String::new());
                    numeric = e.attributes().flatten().any(|a| &*a.value == "Number");
                }
                _ => {}
            },
            Event::Text(t) => {
                if let Some(data) = &mut data {
                    data.push_str(&t.xml_content(quick_xml::XmlVersion::Implicit1_0));
                }
            }
            Event::GeneralRef(r) => {
                if let Some(data) = &mut data {
                    if let Ok(Some(c)) = r.resolve_char_ref() {
                        data.push(c);
                    } else if let Some(t) = quick_xml::escape::resolve_predefined_entity(&r) {
                        data.push_str(t);
                    }
                }
            }
            Event::End(e) => match e.local_name().as_ref() {
                "Data" => {
                    if let (Some(text), Some(cell)) =
                        (data.take(), rows.last_mut().and_then(|r| r.last_mut()))
                    {
                        *cell = Cell { text, numeric };
                    }
                }
                "Worksheet" => break,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        if rows.len() > ROWS {
            break;
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_as_a_sheet_shows_them() {
        for (v, text) in [
            (12., "12"),
            (0.1 + 0.2, "0.3"),
            (-1234.5, "-1234.5"),
            (2.0 / 3.0, "0.666666666667"),
            (0., "0"),
        ] {
            assert_eq!(plain(v), text);
        }
    }
}
