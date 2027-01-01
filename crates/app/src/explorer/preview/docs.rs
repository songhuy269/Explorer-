//! SH: documents `arke-formats` doesn't read (old Office files, OpenDocument, RTF, mails, e-books,
//! rarer pictures): read in the model host ([`crate::model_host`]), shown like those it does.

use std::path::Path;

use arke_core::office::{self, Block, Cell, Document, Merge, Presentation, Sheet, Slide, Span};
use arke_viewer::docs::{self, Doc, DocKind};
use rust_i18n::t;

use super::PreviewData;
use super::{Entry, IMAGE_SIDE};
use crate::model_host::NoScene;
use crate::shell::{OpProgress, Shell};

/// The kind of document `entry` is, by its name, if it is read here.
pub(super) fn kind(entry: &Entry) -> Option<DocKind> {
    (!entry.is_dir_like() && !entry.is_cloud_placeholder() && entry.size > 0)
        .then(|| docs::doc_kind(&entry.extension().to_ascii_lowercase()))
        .flatten()
}

/// Whether it gets a frame as tall as a page.
pub(super) fn page_shaped(entry: &Entry) -> bool {
    kind(entry).is_some_and(|k| k != DocKind::Picture)
}

/// The document in `file` (`sheet` picks a workbook's sheet). `Ok(None)`: it isn't what its name
/// says, so it is shown as if this didn't know it; `Err`: another item is previewed by now.
/// Background thread.
pub(super) fn load(
    file: &Path,
    entry: &Entry,
    sheet: usize,
    shell: &dyn Shell,
    stop: &OpProgress,
) -> Result<Option<PreviewData>, ()> {
    if kind(entry).is_none() || !std::fs::metadata(file).is_ok_and(|m| m.is_file()) {
        return Ok(None);
    }
    match crate::model_host::read_doc(file, sheet, IMAGE_SIDE, stop) {
        Ok(doc) => Ok(shown(doc, shell)),
        Err(NoScene::MovedOn) => Err(()),
        Err(NoScene::Protected) => Ok(Some(PreviewData::Unreadable(
            t!("preview.office_protected").into_owned(),
        ))),
        Err(NoScene::Unreadable | NoScene::NeedsSketchUp) => Ok(None),
    }
}

fn shown(doc: Doc, shell: &dyn Shell) -> Option<PreviewData> {
    Some(match doc {
        Doc::Text { blocks, cut } => PreviewData::Document(Document {
            blocks: blocks.into_iter().map(|b| block(b, shell)).collect(),
            truncated: cut,
        }),
        Doc::Sheet(sheet) => PreviewData::Workbook(workbook(sheet)),
        Doc::Slides(slides) => PreviewData::Slides {
            thumb: None,
            deck: Presentation {
                count: slides.len(),
                slides: slides
                    .into_iter()
                    .map(|s| Slide {
                        title: s.title,
                        lines: s.lines,
                    })
                    .collect(),
                thumbnail: None,
                truncated: false,
            },
        },
        Doc::Picture {
            width,
            height,
            rgba,
            own,
        } => {
            let (w, h) = own.unwrap_or((width, height));
            PreviewData::Image {
                image: crate::media::to_render_image(arke_core::thumbs::Thumbnail {
                    width,
                    height,
                    rgba,
                })?,
                width: w,
                height: h,
                info: None,
            }
        }
    })
}

fn spans(list: Vec<docs::Span>) -> Vec<Span> {
    list.into_iter()
        .map(|s| Span {
            text: s.text,
            bold: s.bold,
            italic: s.italic,
        })
        .collect()
}

fn block(block: docs::Block, shell: &dyn Shell) -> Block {
    match block {
        docs::Block::Heading(level, text) => Block::Heading {
            level,
            spans: spans(text),
        },
        docs::Block::Paragraph(text) => Block::Paragraph(spans(text)),
        docs::Block::Item(depth, text) => Block::ListItem {
            depth,
            spans: spans(text),
        },
        docs::Block::Table(rows) => Block::Table(rows),
        docs::Block::PageBreak => Block::PageBreak,
        docs::Block::Image => Block::Image,
        docs::Block::Fact(key, value) => {
            let key = format!("preview.mail.{key}");
            let time = value.strip_prefix('@').and_then(|s| s.parse::<u64>().ok());
            let value = time.map_or(value, |s| {
                shell.format_time_long(std::time::UNIX_EPOCH + std::time::Duration::from_secs(s))
            });
            let span = |text: String, bold| Span {
                text,
                bold,
                italic: false,
            };
            Block::Paragraph(vec![
                span(format!("{}: ", t!(key.as_str())), true),
                span(value, false),
            ])
        }
    }
}

fn workbook(sheet: docs::Sheet) -> office::Workbook {
    let rows = u32::try_from(sheet.rows.len()).unwrap_or(u32::MAX);
    office::Workbook {
        names: sheet.names,
        index: sheet.index,
        sheet: Sheet {
            more_rows: sheet.total_rows > rows,
            more_cols: sheet.more_cols,
            total_rows: Some(sheet.total_rows),
            merges: sheet
                .merges
                .into_iter()
                .filter(|m| m[0] < rows)
                .map(|[row, col, tall, wide]| Merge {
                    row,
                    col,
                    rows: tall,
                    cols: wide,
                })
                .collect(),
            rows: sheet
                .rows
                .into_iter()
                .map(|row| {
                    row.into_iter()
                        .map(|c| Cell {
                            text: c.text,
                            numeric: c.numeric,
                            look: 0,
                        })
                        .collect()
                })
                .collect(),
            ..Sheet::default()
        },
    }
}
