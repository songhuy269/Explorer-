//! The text of a PDF and where each letter of it is on its page. The pages themselves are drawn
//! by Windows; this lies over them, so their text can be selected and copied.

use std::io::{self, Read, Write};
use std::path::Path;

use hayro_interpret::font::{Glyph, GlyphRun};
use hayro_interpret::hayro_cmap::BfString;
use hayro_interpret::hayro_syntax::Pdf;
use hayro_interpret::kurbo::{Affine, BezPath, Point, Rect, Shape as _};
use hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, SoftMask, TransformExt as _, interpret_page,
};

use crate::Error;

/// Letters kept of one page; a page of more is a drawing, not text.
const MOST_LETTERS: usize = 200_000;

/// Words that follow each other on a line of a page. Places are parts of the page's width and
/// height, from its top left corner.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    /// What it says
    pub text: String,
    /// Left, top, right, bottom
    pub bounds: [f32; 4],
    /// Where each letter of [`Self::text`] begins: its byte, and how far along the line from its
    /// left; then the end of the last one
    pub stops: Vec<(u32, f32)>,
}

/// A page's lines in the order the file has them.
pub type PageText = Vec<Line>;

/// Reads the text of the PDF at `path` page by page and hands each to `each`, which returns
/// whether to go on.
pub fn read(path: &Path, mut each: impl FnMut(usize, PageText) -> bool) -> Result<(), Error> {
    let data = std::fs::read(path)?;
    let pdf = Pdf::new(data).map_err(|e| Error::Unreadable(format!("{e:?}")))?;
    let cache = InterpreterCache::new();
    for (i, page) in pdf.pages().iter().enumerate() {
        let (width, height) = page.render_dimensions();
        let (width, height) = (f64::from(width), f64::from(height));
        // A page that can't be read is a page without text.
        let lines = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut letters = Letters::default();
            let mut context = Context::new(
                page.initial_transform(true).to_kurbo(),
                Rect::new(0., 0., width, height),
                &cache,
                pdf.xref(),
                InterpreterSettings::default(),
            );
            interpret_page(page, &mut context, &mut letters);
            letters.lines(width, height)
        }));
        if !each(i, lines.unwrap_or_default()) {
            break;
        }
    }
    Ok(())
}

/// A letter on the page: what it is, where it begins on its line, and how big it is.
struct Letter {
    text: String,
    at: Point,
    /// The direction its line runs
    along: (f64, f64),
    size: f64,
    /// How far along the line it reaches
    wide: f64,
}

#[derive(Default)]
struct Letters(Vec<Letter>);

impl<'a> Device<'a> for Letters {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        for glyph in run.glyphs() {
            if self.0.len() >= MOST_LETTERS {
                return;
            }
            let text = match glyph.as_unicode() {
                Some(BfString::Char(c)) => c.to_string(),
                Some(BfString::String(s)) => s,
                // A letter the file gives no meaning of is kept as a gap, not as a wrong one.
                None => "\u{fffd}".to_owned(),
            };
            // Letters are a thousand units big in their own space.
            let place: Affine = props.transform * glyph.transform();
            let [a, b, c, d, ..] = place.as_coeffs();
            let size = c.hypot(d) * 1000.;
            let long = a.hypot(b);
            if !(size.is_finite() && long > 0. && size > 0.) {
                continue;
            }
            // As far as its ink goes and a little more; a space has none.
            let ink = match &**glyph {
                Glyph::Outline(g) => g.outline().bounding_box().x1,
                Glyph::Type3(_) => 0.,
            };
            let wide = if ink > 0. {
                ink * long + size * 0.07
            } else {
                width_of(&text) * size
            };
            self.0.push(Letter {
                text,
                wide,
                at: place * Point::ZERO,
                along: (a / long, b / long),
                size,
            });
        }
    }
}

impl Letters {
    /// The letters put together to lines.
    fn lines(self, width: f64, height: f64) -> PageText {
        let mut out = PageText::new();
        let mut open: Vec<Letter> = Vec::new();
        for letter in self.0 {
            let follows = open.last().is_some_and(|last| {
                let (dx, dy) = (letter.at.x - last.at.x, letter.at.y - last.at.y);
                let on = dx * last.along.0 + dy * last.along.1;
                let off = (dy * last.along.0 - dx * last.along.1).abs();
                let same = (letter.along.0 - last.along.0).abs() < 0.02
                    && (letter.along.1 - last.along.1).abs() < 0.02;
                let size = last.size.max(letter.size);
                // Far to the right is another column; back to the left another line.
                same && off < size * 0.45 && on > -size * 0.4 && on < size * 2.6
            });
            if !follows {
                out.extend(line(&open, width, height));
                open.clear();
            }
            open.push(letter);
        }
        out.extend(line(&open, width, height));
        out
    }
}

/// How wide a letter without an outline probably is, in parts of its size.
fn width_of(text: &str) -> f64 {
    text.chars()
        .map(|c| match c {
            ' ' | 'i' | 'l' | 'j' | '.' | ',' | ':' | ';' | '\'' | '|' | '!' | 't' | 'f' | 'I' => {
                0.28
            }
            'm' | 'w' | 'M' | 'W' => 0.83,
            c if c >= '\u{2e80}' => 1.,
            c if c.is_uppercase() => 0.68,
            _ => 0.53,
        })
        .sum()
}

fn line(letters: &[Letter], width: f64, height: f64) -> Option<Line> {
    let first = letters.first()?;
    let (ux, uy) = first.along;
    let along = |p: Point| (p.x - first.at.x) * ux + (p.y - first.at.y) * uy;
    let size = letters.iter().map(|l| l.size).fold(0., f64::max);
    let mut text = String::new();
    let mut stops: Vec<(u32, f32)> = Vec::new();
    let mut end = 0_f64;
    for (i, letter) in letters.iter().enumerate() {
        let from = along(letter.at);
        let next = letters.get(i + 1).map(|l| along(l.at));
        let guess = from + letter.wide;
        // Words set apart without a space between them.
        let gap = from - end;
        if i > 0
            && gap > letter.size * 0.17
            && !text.ends_with(char::is_whitespace)
            && !letter.text.starts_with(char::is_whitespace)
        {
            stops.push((text.len() as u32, end as f32));
            text.push(' ');
        }
        stops.push((text.len() as u32, from as f32));
        // Ligatures are spelled out: each of their letters gets its share.
        let to = next
            .filter(|n| *n > from && *n < guess + letter.size * 0.17)
            .unwrap_or(guess);
        let count = letter.text.chars().count().max(1);
        for (k, (at, _)) in letter.text.char_indices().enumerate().skip(1) {
            let share = from + (to - from) * k as f64 / count as f64;
            stops.push((text.len() as u32 + at as u32, share as f32));
        }
        text.push_str(&letter.text);
        end = to;
    }
    if text
        .trim_matches(|c: char| c.is_whitespace() || c == '\u{fffd}')
        .is_empty()
        || end <= 0.
    {
        return None;
    }
    let text = text.replace('\u{fffd}', "\u{200b}");
    stops.push((text.len() as u32, end as f32));
    // The box around it: from a little under its foot to the height of its capitals.
    let corner = |on: f64, up: f64| {
        (
            first.at.x + ux * on + uy * up,
            first.at.y + uy * on - ux * up,
        )
    };
    let corners = [
        corner(0., -size * 0.24),
        corner(end, -size * 0.24),
        corner(0., size * 0.86),
        corner(end, size * 0.86),
    ];
    let low = |f: fn(&(f64, f64)) -> f64| corners.iter().map(f).fold(f64::INFINITY, f64::min);
    let high = |f: fn(&(f64, f64)) -> f64| corners.iter().map(f).fold(f64::NEG_INFINITY, f64::max);
    let bounds = [
        low(|c| c.0) / width,
        low(|c| c.1) / height,
        high(|c| c.0) / width,
        high(|c| c.1) / height,
    ];
    if bounds[2] < 0. || bounds[0] > 1. || bounds[3] < 0. || bounds[1] > 1. {
        return None;
    }
    for stop in &mut stops {
        stop.1 /= end as f32;
    }
    Some(Line {
        text,
        bounds: bounds.map(|c| c as f32),
        stops,
    })
}

/// Writes a page for [`read_page`].
pub fn write_page(out: &mut impl Write, page: usize, lines: &[Line]) -> io::Result<()> {
    let word = |out: &mut dyn Write, n: usize| {
        out.write_all(&u32::try_from(n).unwrap_or(u32::MAX).to_le_bytes())
    };
    word(out, page)?;
    word(out, lines.len())?;
    for line in lines {
        word(out, line.text.len())?;
        out.write_all(line.text.as_bytes())?;
        for c in line.bounds {
            out.write_all(&c.to_le_bytes())?;
        }
        word(out, line.stops.len())?;
        for (at, x) in &line.stops {
            out.write_all(&at.to_le_bytes())?;
            out.write_all(&x.to_le_bytes())?;
        }
    }
    out.flush()
}

/// Reads what [`write_page`] wrote: the page's number and its lines.
pub fn read_page(from: &mut impl Read) -> io::Result<(usize, PageText)> {
    let broken = || io::Error::new(io::ErrorKind::InvalidData, "not a whole page");
    let four = |from: &mut dyn Read| -> io::Result<[u8; 4]> {
        let mut b = [0; 4];
        from.read_exact(&mut b)?;
        Ok(b)
    };
    let word = |from: &mut dyn Read, most: u32| -> io::Result<usize> {
        let n = u32::from_le_bytes(four(from)?);
        if n <= most {
            Ok(n as usize)
        } else {
            Err(broken())
        }
    };
    let page = word(from, 10_000_000)?;
    let count = word(from, 1_000_000)?;
    let mut lines = Vec::with_capacity(count.min(4096));
    for _ in 0..count {
        let mut text = vec![0; word(from, 4_000_000)?];
        from.read_exact(&mut text)?;
        let text = String::from_utf8(text).map_err(|_| broken())?;
        let mut bounds = [0.; 4];
        for c in &mut bounds {
            *c = f32::from_le_bytes(four(from)?);
        }
        let n = word(from, 4_000_000)?;
        let mut stops = Vec::with_capacity(n.min(4096));
        for _ in 0..n {
            let at = u32::from_le_bytes(four(from)?);
            if !text.is_char_boundary(at as usize) {
                return Err(broken());
            }
            stops.push((at, f32::from_le_bytes(four(from)?)));
        }
        lines.push(Line {
            text,
            bounds,
            stops,
        });
    }
    Ok((page, lines))
}
