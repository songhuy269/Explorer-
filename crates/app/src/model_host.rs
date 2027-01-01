//! Drawings and 3D models for the preview are read in a process of their own, `arke.exe
//! --model-host`, one for each file: they come from many programs, some are of formats nobody
//! documents, and a broken one may make its reader crash, hang or take all memory. Then only that
//! process ends, and the preview shows what it showed before.
//!
//! The path goes in as one line of JSON; what comes out is the scene as
//! [`arke_viewer::Scene::write`] writes it, or [`FAILED`] and the reason.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use arke_viewer::Scene;
use arke_viewer::docs::Doc;
use serde::{Deserialize, Serialize};

use crate::shell::OpProgress;

/// Starts arke.exe as a model host only: no window, no tray, no settings.
pub(crate) const HOST_ARG: &str = "--model-host";
/// Longest a model may take to read.
const TIMEOUT: Duration = Duration::from_secs(180);
/// Begins what the host writes when it has no scene; as long as a scene's own beginning.
const FAILED: &[u8; 8] = b"SHfailed";
/// Begins each page of a PDF's text.
const PAGE: &[u8; 8] = b"SHpdfpge";

/// Why there is no scene of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoScene {
    /// It can't be read, or there is nothing to draw in it
    Unreadable,
    /// A SketchUp file, and no SketchUp on this PC
    NeedsSketchUp,
    /// It wants a password
    Protected,
    /// Another item is on screen by now
    MovedOn,
}

/// Entry point of `arke.exe --model-host`.
pub(crate) fn run() {
    let mut line = String::new();
    if std::io::stdin().lock().read_line(&mut line).is_err() {
        return;
    }
    let Ok(Ask { path, want }) = serde_json::from_str::<Ask>(&line) else {
        return;
    };
    let mut out = std::io::BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    let sent = match want {
        Want::PdfText => {
            send_text(&path, &mut out);
            Ok(Ok(()))
        }
        Want::Scene => arke_viewer::read(&path).map(|scene| scene.write(&mut out)),
        Want::Doc { sheet, side } => {
            arke_viewer::docs::read_doc(&path, sheet, side).map(|doc| doc.write(&mut out))
        }
    };
    let sent = match sent {
        Ok(sent) => sent,
        Err(error) => {
            let mark = match error {
                arke_viewer::Error::NeedsSketchUp => 1,
                arke_viewer::Error::Protected => 2,
                _ => 0,
            };
            out.write_all(FAILED)
                .and_then(|()| out.write_all(&[mark]))
                .and_then(|()| out.write_all(error.to_string().as_bytes()))
        }
    };
    let _ = sent.and_then(|()| out.flush());
    drop(out);
    // At once: taking a big model apart piece by piece would only take time.
    std::process::exit(0);
}

/// What the host is asked for.
#[derive(Debug, Serialize, Deserialize)]
struct Ask {
    path: PathBuf,
    want: Want,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Want {
    /// A model or a drawing
    Scene,
    /// The text of a PDF's pages
    PdfText,
    /// A document: this sheet of a workbook, a picture with no side longer than this
    Doc { sheet: usize, side: u32 },
}

/// Writes a PDF's pages as they are read: [`PAGE`], then the page.
fn send_text(path: &Path, out: &mut impl Write) {
    let _ = arke_viewer::pdf::read(path, |page, lines| {
        out.write_all(PAGE)
            .and_then(|()| arke_viewer::pdf::write_page(out, page, &lines))
            .is_ok()
    });
    let _ = out.flush();
}

/// Starts a host and asks it.
fn start(path: &Path, want: Want) -> std::io::Result<Child> {
    let mut command = command()?;
    let mut child = crate::platform::sys::without_console(&mut command).spawn()?;
    crate::platform::sys::end_with_arke(&child);
    let ask = Ask {
        path: path.to_path_buf(),
        want,
    };
    if let (Some(mut stdin), Ok(line)) = (child.stdin.take(), serde_json::to_string(&ask)) {
        let _ = writeln!(stdin, "{line}");
    }
    Ok(child)
}

/// Reads the text of the PDF at `path` in a host process and hands each page to `each`, until
/// that returns false, `stop` is asked for or it takes too long. Background thread.
pub(crate) fn read_pdf_text(
    path: &Path,
    stop: &OpProgress,
    mut each: impl FnMut(usize, arke_viewer::pdf::PageText) -> bool,
) {
    let began = Instant::now();
    let mut child = match start(path, Want::PdfText) {
        Ok(child) => child,
        Err(error) => {
            log::warn!("model host can't start: {error}");
            return;
        }
    };
    let (tx, rx) = flume::bounded(16);
    if let Some(out) = child.stdout.take() {
        let _ = std::thread::Builder::new()
            .name("pdf-text-read".into())
            .spawn(move || {
                let mut from = BufReader::new(out);
                while past(&mut from, PAGE).is_ok() {
                    let Ok(page) = arke_viewer::pdf::read_page(&mut from) else {
                        return;
                    };
                    if tx.send(page).is_err() {
                        return;
                    }
                }
            });
    }
    loop {
        if stop.cancel.load(Ordering::Relaxed) || began.elapsed() > TIMEOUT {
            break;
        }
        match rx.recv_timeout(Duration::from_millis(40)) {
            Ok((page, lines)) => {
                if !each(page, lines) {
                    break;
                }
            }
            Err(flume::RecvTimeoutError::Disconnected) => break,
            Err(flume::RecvTimeoutError::Timeout) => {}
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Reads past `mark`, whatever was printed before it.
fn past(from: &mut impl Read, mark: &[u8; 8]) -> std::io::Result<()> {
    let mut last = [0_u8; 8];
    while last != *mark {
        let mut one = [0];
        from.read_exact(&mut one)?;
        last.rotate_left(1);
        last[7] = one[0];
    }
    Ok(())
}

/// The command that starts a host: this exe with [`HOST_ARG`]; in tests the test binary running
/// only `tests::host_child`.
fn command() -> std::io::Result<Command> {
    let mut command = Command::new(crate::paths::own_exe()?);
    if cfg!(test) {
        command
            .args(["model_host::tests::host_child", "--exact", "--ignored"])
            .args(["--nocapture", "--test-threads", "1"])
            .env("ARKE_MODEL_HOST_CHILD", "1");
    } else {
        command.arg(HOST_ARG);
    }
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    Ok(command)
}

/// The scene of the file at `path`, read in a host process, which is ended when `stop` is asked
/// for or it takes too long. Background thread.
pub(crate) fn read(path: &Path, stop: &OpProgress) -> Result<Scene, NoScene> {
    let began = Instant::now();
    let scene = ask(path, Want::Scene, arke_viewer::BEGINS, stop, |from| {
        Scene::read(&mut (&arke_viewer::BEGINS[..]).chain(from))
    })?;
    log::info!(
        "model: {} triangles and {} lines of a .{} file in {} ms",
        scene.tris.len(),
        scene.paths.len(),
        extension(path),
        began.elapsed().as_millis(),
    );
    Ok(scene)
}

/// The document at `path`, read like a model: sheet `sheet` of a workbook, a picture no longer
/// than `side` on a side.
pub(crate) fn read_doc(
    path: &Path,
    sheet: usize,
    side: u32,
    stop: &OpProgress,
) -> Result<Doc, NoScene> {
    let began = Instant::now();
    let want = Want::Doc { sheet, side };
    let doc = ask(path, want, arke_viewer::docs::DOC_BEGINS, stop, |from| {
        Doc::read(from)
    })?;
    log::info!(
        "document: a .{} file read in {} ms",
        extension(path),
        began.elapsed().as_millis(),
    );
    Ok(doc)
}

/// Asks a host for `want` and reads the answer, which begins with `mark`, with `parse`.
fn ask<T: Send + 'static>(
    path: &Path,
    want: Want,
    mark: &'static [u8; 8],
    stop: &OpProgress,
    parse: fn(&mut BufReader<std::process::ChildStdout>) -> std::io::Result<T>,
) -> Result<T, NoScene> {
    let began = Instant::now();
    let mut child = match start(path, want) {
        Ok(child) => child,
        Err(error) => {
            log::warn!("model host can't start: {error}");
            return Err(NoScene::Unreadable);
        }
    };
    let (tx, rx) = flume::bounded(1);
    if let Some(out) = child.stdout.take() {
        let _ = std::thread::Builder::new()
            .name("model-host-read".into())
            .spawn(move || {
                let from = BufReader::with_capacity(1 << 20, out);
                tx.send(receive(from, mark, parse))
            });
    }
    let answer = loop {
        match rx.recv_timeout(Duration::from_millis(40)) {
            Ok(answer) => break Some(answer),
            Err(flume::RecvTimeoutError::Disconnected) => break None,
            Err(flume::RecvTimeoutError::Timeout) => {
                if stop.cancel.load(Ordering::Relaxed) || began.elapsed() > TIMEOUT {
                    break None;
                }
            }
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    if stop.cancel.load(Ordering::Relaxed) {
        return Err(NoScene::MovedOn);
    }
    match answer {
        Some(Ok(found)) => Ok(found),
        Some(Err((no, why))) => {
            log::info!("model: none of a .{} file: {why}", extension(path));
            Err(no)
        }
        None => {
            log::warn!(
                "model host gave up on a .{} file after {} ms",
                extension(path),
                began.elapsed().as_millis(),
            );
            Err(NoScene::Unreadable)
        }
    }
}

fn extension(path: &Path) -> String {
    path.extension()
        .map_or_default(|e| e.to_string_lossy().to_ascii_lowercase())
}

/// What the host wrote: what was asked for after `mark`, or why there is none. Anything printed before it (the test
/// harness's lines) is passed over.
fn receive<R: BufRead, T>(
    mut from: R,
    mark: &[u8; 8],
    parse: fn(&mut R) -> std::io::Result<T>,
) -> Result<T, (NoScene, String)> {
    let broken = |e: std::io::Error| (NoScene::Unreadable, e.to_string());
    let mut last = [0_u8; 8];
    for passed in 0.. {
        let mut one = [0];
        from.read_exact(&mut one).map_err(broken)?;
        last.rotate_left(1);
        last[7] = one[0];
        if last == *mark {
            return parse(&mut from).map_err(broken);
        }
        if last == *FAILED {
            break;
        }
        if passed > 100_000 {
            return Err((NoScene::Unreadable, "no scene in what it wrote".into()));
        }
    }
    let mut why = Vec::new();
    let _ = from.take(10_000).read_to_end(&mut why);
    let no = match why.first() {
        Some(1) => NoScene::NeedsSketchUp,
        Some(2) => NoScene::Protected,
        _ => NoScene::Unreadable,
    };
    let why = why.get(1..).unwrap_or_default();
    Err((no, String::from_utf8_lossy(why).into_owned()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The host process in tests: the test binary started by [`command`] runs only this.
    #[test]
    #[ignore = "started by the model host tests as their host process"]
    fn host_child() {
        if std::env::var_os("ARKE_MODEL_HOST_CHILD").is_some() {
            run();
        }
    }

    /// A box of two triangles on each side, as a text STL.
    pub(crate) const STL: &str = "solid a\nfacet\nouter loop\nvertex 0 0 0\nvertex 2 0 0\n\
                                  vertex 0 1 0\nendloop\nendfacet\nendsolid\n";

    #[test]
    fn a_real_host_reads_a_document_and_a_picture() {
        let dir = tempfile::tempdir().unwrap();
        let text = dir.path().join("thư.rtf");
        std::fs::write(&text, r"{\rtf1 Xin \b ch\u224?o\par}").unwrap();
        let stop = OpProgress::default();
        let Ok(Doc::Text { blocks, .. }) = read_doc(&text, 0, 100, &stop) else {
            panic!("a text");
        };
        assert!(
            matches!(&blocks[0], arke_viewer::docs::Block::Paragraph(s) if s[1].text == "chào"),
            "{blocks:?}"
        );
        let picture = dir.path().join("a.ppm");
        std::fs::write(&picture, b"P6 2 1 255 abcdef").unwrap();
        let Ok(Doc::Picture { width, rgba, .. }) = read_doc(&picture, 0, 100, &stop) else {
            panic!("a picture");
        };
        assert_eq!((width, &rgba[..]), (2, &b"abc\xFFdef\xFF"[..]));
    }

    #[test]
    fn a_real_host_reads_a_model_and_says_why_not() {
        let dir = tempfile::tempdir().unwrap();
        let model = dir.path().join("một mặt.stl");
        std::fs::write(&model, STL).unwrap();
        let scene = read(&model, &OpProgress::default()).unwrap();
        assert_eq!(scene.tris.len(), 1);
        assert_eq!(scene.size(), Some([2., 1., 0.]));

        let broken = dir.path().join("broken.dwg");
        std::fs::write(&broken, "nothing of the sort").unwrap();
        assert_eq!(
            read(&broken, &OpProgress::default()),
            Err(NoScene::Unreadable)
        );
        let stop = OpProgress::default();
        stop.request_cancel();
        assert_eq!(read(&model, &stop), Err(NoScene::MovedOn));
    }
}
