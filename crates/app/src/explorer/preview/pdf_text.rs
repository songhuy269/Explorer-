//! The text of a PDF's pages, which can be selected and copied in the pane and in Quick Look.
//! Windows draws the pages as pictures; where their letters are comes from the file, read page by
//! page in the model host (`arke_viewer::pdf`), and lies over the picture unseen until some of it
//! is selected. A scanned page has none.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{Bounds, Context, Pixels, SharedString, canvas, point, prelude::*, size};

use super::super::{AppEvent, spawn_thread};
use super::pane::PreviewPane;
use super::select::{Spot, TextSelect};
use super::{Preview, PreviewBody};
use crate::theme;

/// Lines a page's numbers leave room for: a line of page 2 is piece `2 * PAGE + line`.
const PAGE: usize = 1 << 20;
/// The biggest PDF whose text is read.
const MAX_PDF: u64 = 500 << 20;

/// A line of a page, as the selection takes it.
pub(super) struct PdfLine {
    pub(super) text: SharedString,
    /// Left, top, right, bottom in parts of the page
    bounds: [f32; 4],
    /// Where its letters begin: a byte, and the part of the line before it
    stops: Rc<[(u32, f32)]>,
}

/// The lines of the pages read so far.
#[derive(Default)]
pub(crate) struct PdfText {
    pages: HashMap<u32, Rc<Vec<PdfLine>>>,
}

impl PdfText {
    pub(super) fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    /// What is selected, line by line.
    pub(super) fn copied(&self, from: Spot, to: Spot) -> String {
        let mut out = String::new();
        let mut pages: Vec<u32> = self.pages.keys().copied().collect();
        pages.sort_unstable();
        for page in pages {
            for (i, line) in self.pages[&page].iter().enumerate() {
                let piece = page as usize * PAGE + i;
                if piece < from.piece || piece > to.piece {
                    continue;
                }
                let cut = |at: usize| line.text.floor_char_boundary(at.min(line.text.len()));
                let start = if piece == from.piece {
                    cut(from.offset)
                } else {
                    0
                };
                let end = if piece == to.piece {
                    cut(to.offset)
                } else {
                    line.text.len()
                };
                if !out.is_empty() {
                    out.push_str("\r\n");
                }
                out.push_str(line.text.get(start..end.max(start)).unwrap_or_default());
            }
        }
        // Letters the file gives no meaning of.
        out.replace('\u{200b}', "")
    }

    /// The last piece there is.
    pub(super) fn last(&self) -> Option<usize> {
        self.pages
            .iter()
            .filter(|(_, lines)| !lines.is_empty())
            .map(|(page, lines)| *page as usize * PAGE + lines.len() - 1)
            .max()
    }

    /// An unseen layer over page `page`'s picture that tells `select` where its lines are, and
    /// marks the selected ones. Goes in a box of the picture's size that is `relative`.
    pub(super) fn layer(&self, page: u32, select: &TextSelect) -> Option<impl IntoElement + use<>> {
        let lines = Rc::clone(self.pages.get(&page).filter(|l| !l.is_empty())?);
        let select = select.clone();
        let layer = canvas(
            move |area, _, _| {
                let mut marks: Vec<Bounds<Pixels>> = Vec::new();
                for (i, line) in lines.iter().enumerate() {
                    let piece = page as usize * PAGE + i;
                    let at = placed(line.bounds, area);
                    if let Some(range) = select.range_in(piece, &line.text) {
                        marks.push(mark(at, &line.stops, range));
                    }
                    select.letters(piece, line.text.clone(), at, Rc::clone(&line.stops));
                }
                marks
            },
            |_, marks, window, _| {
                let color = gpui::Rgba {
                    a: 0.35,
                    ..theme::signal()
                };
                for at in marks {
                    window.paint_quad(gpui::fill(at, color));
                }
            },
        );
        Some(layer.absolute().top_0().left_0().size_full())
    }
}

/// Parts of a page as a place on the screen.
fn placed([left, top, right, bottom]: [f32; 4], area: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds::new(
        point(
            area.origin.x + area.size.width * left,
            area.origin.y + area.size.height * top,
        ),
        size(
            area.size.width * (right - left),
            area.size.height * (bottom - top),
        ),
    )
}

/// The box around the letters `range` of a line at `at`.
fn mark(at: Bounds<Pixels>, stops: &[(u32, f32)], range: Range<usize>) -> Bounds<Pixels> {
    let x = |byte: usize| {
        let i = stops.partition_point(|(b, _)| (*b as usize) < byte);
        stops.get(i).or(stops.last()).map_or(0., |s| s.1)
    };
    let (from, to) = (x(range.start), x(range.end));
    Bounds::new(
        point(at.origin.x + at.size.width * from, at.origin.y),
        size(at.size.width * (to - from).max(0.), at.size.height),
    )
}

impl PreviewPane {
    /// Reads the text of the PDF on screen, page after page, in the background.
    pub(super) fn start_pdf_text(&self) {
        let Some(Preview {
            path,
            entry,
            body: PreviewBody::Pdf(_),
        }) = &self.preview
        else {
            return;
        };
        let Some(file) = self.on_disk(path).filter(|_| entry.size <= MAX_PDF) else {
            return;
        };
        if !std::fs::metadata(file).is_ok_and(|m| m.is_file()) {
            return;
        }
        let file = file.to_path_buf();
        let generation = self.previewer.generation;
        let stop = Arc::clone(&self.previewer.unpacking);
        let tx = self.events_tx.clone();
        spawn_thread("pdf-text", move || {
            crate::model_host::read_pdf_text(&file, &stop, |page, lines| {
                let page = u32::try_from(page).unwrap_or(u32::MAX);
                tx.send(AppEvent::PreviewPdfText {
                    generation,
                    page,
                    lines,
                })
                .is_ok()
            });
        });
    }

    /// A page's text is read.
    pub(in crate::explorer) fn handle_pdf_text(
        &mut self,
        generation: u64,
        page: u32,
        lines: arke_viewer::pdf::PageText,
        cx: &mut Context<Self>,
    ) {
        if generation != self.previewer.generation || lines.is_empty() {
            return;
        }
        if let Some(PreviewBody::Pdf(view)) = self.preview.as_mut().map(|p| &mut p.body) {
            let lines = lines
                .into_iter()
                .take(PAGE)
                .map(|line| PdfLine {
                    text: SharedString::from(line.text),
                    bounds: line.bounds,
                    stops: line.stops.into(),
                })
                .collect();
            view.text.pages.insert(page, Rc::new(lines));
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text() -> PdfText {
        let line = |text: &str| PdfLine {
            text: SharedString::from(text.to_owned()),
            bounds: [0.1, 0.1, 0.9, 0.2],
            stops: text
                .char_indices()
                .map(|(i, _)| (i as u32, i as f32 / text.len() as f32))
                .chain([(text.len() as u32, 1.)])
                .collect(),
        };
        let mut text = PdfText::default();
        text.pages
            .insert(0, Rc::new(vec![line("Dầm chính"), line("Q345B")]));
        text.pages.insert(2, Rc::new(vec![line("Ghi chú")]));
        text
    }

    #[test]
    fn a_selection_over_pages_copies_their_lines() {
        let text = text();
        let spot = |piece, offset| Spot { piece, offset };
        let all = text.copied(spot(0, 0), spot(text.last().unwrap(), usize::MAX));
        assert_eq!(all, "Dầm chính\r\nQ345B\r\nGhi chú");
        // From inside a letter of several bytes: from its beginning.
        assert_eq!(text.copied(spot(0, 2), spot(1, 2)), "ầm chính\r\nQ3");
    }

    #[test]
    fn a_mark_covers_the_letters_selected() {
        let at = Bounds::new(
            point(gpui::px(100.), gpui::px(10.)),
            size(gpui::px(50.), gpui::px(12.)),
        );
        let text = text();
        let line = &text.pages[&0][1];
        let marked = mark(at, &line.stops, 1..3);
        assert_eq!(marked.origin.x.round(), gpui::px(110.));
        assert_eq!(marked.size.width.round(), gpui::px(20.));
    }
}
