//! Prints what the preview reads of documents: `doctext FILE...`; `-q` only a line for each.
#![allow(clippy::print_stdout, clippy::use_debug, reason = "a tool run by hand")]

use arke_viewer::docs::{Block, Doc};

fn main() {
    let mut quiet = false;
    for path in std::env::args().skip(1) {
        if path == "-q" {
            quiet = true;
            continue;
        }
        let began = std::time::Instant::now();
        let read = std::panic::catch_unwind(|| {
            arke_viewer::docs::read_doc(std::path::Path::new(&path), 0, 800)
        });
        let took = began.elapsed().as_millis();
        let Ok(read) = read else {
            println!("PANIC {path}");
            continue;
        };
        let doc = match read {
            Ok(doc) => doc,
            Err(e) => {
                println!("no    {path}: {e} ({took} ms)");
                continue;
            }
        };
        let mut said = String::new();
        match &doc {
            Doc::Text { blocks, .. } => {
                for b in blocks {
                    match b {
                        Block::Heading(l, s) => {
                            said += &format!("{} {}\n", "#".repeat((*l).into()), text(s));
                        }
                        Block::Paragraph(s) => said += &format!("{}\n", text(s)),
                        Block::Item(d, s) => {
                            said += &format!("{}- {}\n", "  ".repeat((*d).into()), text(s));
                        }
                        Block::Table(rows) => {
                            for r in rows {
                                said += &format!("| {} |\n", r.join(" | "));
                            }
                        }
                        b => said += &format!("<{b:?}>\n"),
                    }
                }
            }
            Doc::Sheet(s) => {
                said += &format!(
                    "{:?} {} rows, {} joined\n",
                    s.names,
                    s.total_rows,
                    s.merges.len()
                );
                for r in &s.rows {
                    let r: Vec<&str> = r.iter().map(|c| c.text.as_str()).collect();
                    said += &format!("{}\n", r.join(" | "));
                }
            }
            Doc::Slides(slides) => {
                for (i, s) in slides.iter().enumerate() {
                    said += &format!("[{}] {}\n", i + 1, s.title);
                    for (d, l) in &s.lines {
                        said += &format!("  {}{l}\n", "  ".repeat((*d).into()));
                    }
                }
            }
            Doc::Picture {
                width, height, own, ..
            } => {
                said += &format!("picture {width}x{height} of {own:?}\n");
            }
        }
        if quiet {
            let start: String = said.chars().take(70).collect();
            println!("ok    {path} {took} ms {} {start:?}", said.len());
        } else {
            println!("===== {path} ({took} ms)\n{said}");
        }
    }
}

fn text(spans: &[arke_viewer::docs::Span]) -> String {
    spans
        .iter()
        .map(|s| match (s.bold, s.italic) {
            (true, _) => format!("**{}**", s.text),
            (_, true) => format!("_{}_", s.text),
            _ => s.text.clone(),
        })
        .collect()
}
