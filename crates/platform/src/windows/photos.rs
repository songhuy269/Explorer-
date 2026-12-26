//! SH: the photo library "Kho Ảnh" (`KhoAnh.exe`): a small web server on this computer, and a page
//! of it in a browser. Started by itself it opens the page in Edge; SH starts only the server
//! (`--no-open`) and shows the page in a tab (`brave_dock.rs`).

use std::io::{Error, ErrorKind, Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// The port it takes by itself. The same one each time: the page's own settings belong to it.
const PORT: u16 = 47831;
/// How long its server may take to answer (a virus scanner looks at the program first).
const START: Duration = Duration::from_secs(20);

/// The server SH started, its port, and how often it was asked for: an end put off
/// ([`end_after`]) is dropped when a tab or a drop asked again meanwhile.
struct Server {
    child: Option<Child>,
    port: u16,
    asked: u64,
    /// A tab shows its page.
    tab: bool,
    /// Drops on the floating box being sent to it ([`Borrowed`]).
    drops: u32,
}

static SERVER: Mutex<Server> = Mutex::new(Server {
    child: None,
    port: PORT,
    asked: 0,
    tab: false,
    drops: 0,
});

/// Whether the photo library answers on `port`.
fn answers(port: u16) -> bool {
    let wait = Duration::from_millis(700);
    let hello = || -> std::io::Result<Vec<u8>> {
        let at = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let mut stream = TcpStream::connect_timeout(&at, wait)?;
        stream.set_read_timeout(Some(wait))?;
        stream.set_write_timeout(Some(wait))?;
        write!(
            stream,
            "GET /api/hello HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\n\r\n"
        )?;
        let mut answer = Vec::new();
        stream.take(2000).read_to_end(&mut answer)?;
        Ok(answer)
    };
    hello().is_ok_and(|answer| answer.ends_with(b"\"khoanh\"\n"))
}

/// The page's address, its server started from `exe` unless one runs. Blocking.
///
/// # Errors
/// The program can't be started, or doesn't answer in time.
pub fn page(exe: &Path) -> std::io::Result<String> {
    let mut server = SERVER.lock().unwrap_or_else(PoisonError::into_inner);
    let port = running(&mut server, exe)?;
    server.tab = true;
    Ok(format!("http://127.0.0.1:{port}/"))
}

/// The server, kept running while pictures are sent to it.
pub struct Borrowed {
    /// The port it answers on.
    pub port: u16,
}

impl Drop for Borrowed {
    fn drop(&mut self) {
        SERVER.lock().unwrap_or_else(PoisonError::into_inner).drops -= 1;
        // Often more pictures follow.
        end_after(Duration::from_secs(60));
    }
}

/// The server for a drop, started from `exe` unless one runs; no tab needs to be open. Blocking.
///
/// # Errors
/// The program can't be started, or doesn't answer in time.
pub fn borrow(exe: &Path) -> std::io::Result<Borrowed> {
    let mut server = SERVER.lock().unwrap_or_else(PoisonError::into_inner);
    let port = running(&mut server, exe)?;
    server.drops += 1;
    Ok(Borrowed { port })
}

/// The port of the server, started unless one runs.
fn running(server: &mut Server, exe: &Path) -> std::io::Result<u16> {
    server.asked += 1;
    // SH's own, or one the user started: that one ends by itself once no page shows it.
    for port in [server.port, PORT] {
        if answers(port) {
            server.port = port;
            return Ok(port);
        }
    }
    // Another program may have the port; the photo library would then take one of its own choosing.
    let port = match TcpListener::bind((Ipv4Addr::LOCALHOST, PORT)) {
        Ok(_) => PORT,
        Err(_) => TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?
            .local_addr()?
            .port(),
    };
    let mut command = Command::new(exe);
    command.args(["--no-open", "--port", &port.to_string()]);
    if let Some(dir) = exe.parent() {
        command.current_dir(dir);
    }
    let mut child = command.spawn()?;
    // Told not to end by itself, so it ends with SH, however SH ends.
    super::process::end_with_arke(&child);
    let started = Instant::now();
    while !answers(port) {
        if child.try_wait()?.is_some() || started.elapsed() > START {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::new(
                ErrorKind::TimedOut,
                "the photo library doesn't answer",
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if let Some(mut old) = server.child.replace(child) {
        let _ = old.kill();
        let _ = old.wait();
    }
    server.port = port;
    Ok(port)
}

/// Its tab closed: the server SH started ends a little later, unless something asks for it again.
pub fn end_soon() {
    SERVER.lock().unwrap_or_else(PoisonError::into_inner).tab = false;
    end_after(Duration::from_secs(5));
}

fn end_after(wait: Duration) {
    let asked = SERVER.lock().unwrap_or_else(PoisonError::into_inner).asked;
    let _ = std::thread::Builder::new()
        .name("photos-end".into())
        .spawn(move || {
            std::thread::sleep(wait);
            let mut server = SERVER.lock().unwrap_or_else(PoisonError::into_inner);
            if server.asked == asked
                && !server.tab
                && server.drops == 0
                && let Some(mut child) = server.child.take()
            {
                let _ = child.kill();
                let _ = child.wait();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers one request on a port of its own with `body`.
    fn serve(body: &'static str) -> u16 {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 512];
            let n = stream.read(&mut request).unwrap();
            assert!(request[..n].starts_with(b"GET /api/hello "));
            write!(stream, "HTTP/1.0 200 OK\r\n\r\n{body}").unwrap();
        });
        port
    }

    #[test]
    fn photos_knows_its_server_from_another() {
        assert!(answers(serve("\"khoanh\"\n")));
        assert!(!answers(serve("<html>khoanh</html>\n")));
        let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        assert!(!answers(port));
    }
}
