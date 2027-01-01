//! The server: files by their paths, answered for as the game's server does.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::game::Game;
use crate::{lists, pack, seven};

/// Where the patches are on the server, and the full install.
const PATCHES: &str = "Gersang/Patch/Gersang_Server";
const INSTALL: &str = "FullClient/Gersang_Install.7z";

/// How much of the full install is packed together.
const BLOCK: usize = 300_000;

/// What the game's server says of a file it does not have.
const MISSING: usize = 1238;

/// A server on this PC, on until it is dropped.
pub struct Stage {
    inner: Arc<Inner>,
    port: u16,
}

struct Inner {
    state: Mutex<State>,
    closing: AtomicBool,
    sent: AtomicU64,
}

#[derive(Default)]
struct State {
    files: HashMap<String, File>,
    faults: Vec<Planned>,
    hooks: Vec<Hook>,
    asked: Vec<Asked>,
    /// How often a file was put on the server. Every file so gets a time of its own.
    puts: u64,
    /// Bytes a second for each connection.
    speed: Option<u64>,
}

#[derive(Clone)]
struct File {
    bytes: Arc<Vec<u8>>,
    etag: String,
    modified: u64,
}

struct Planned {
    part: String,
    left: Option<u32>,
    fault: Fault,
}

struct Hook {
    part: String,
    after: u32,
    does: Box<dyn FnOnce(&Stage) + Send>,
}

/// A request the server has had.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub path: String,
    pub range: Option<String>,
    pub status: u16,
    /// What the sender calls itself.
    pub agent: String,
}

/// Something that goes wrong with an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// The connection breaks after this many bytes.
    Cut(u64),
    /// The byte at this place in the file arrives as another one.
    Flip(u64),
    /// Nothing more comes after this many bytes, and the connection stays.
    Stall(u64),
    /// No answer comes at all, and the connection stays.
    Mute,
    Status(u16),
    /// All of the file comes where a part of it was asked for.
    Whole,
    /// Another part comes than was asked for.
    OtherPart,
    /// A page to log in at comes in place of every file, as in a café.
    Page,
    Redirect(String),
    /// The answer does not say how long it is, and ends with the connection.
    NoLength,
    /// The file is said to be packed on the way.
    Packed,
}

impl Stage {
    /// Starts a server with the patches and the install of `game`.
    pub fn new(game: &Game) -> Stage {
        let stage = Stage::empty(0).expect("a port of this PC is free");
        stage.publish(game);
        stage
    }

    /// Starts a server without files. Port 0 takes one that is free.
    pub fn empty(port: u16) -> io::Result<Stage> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        let port = listener.local_addr()?.port();
        let inner =
            Arc::new(Inner { state: Mutex::default(), closing: AtomicBool::new(false), sent: AtomicU64::new(0) });
        let served = Arc::clone(&inner);
        std::thread::spawn(move || {
            for connection in listener.incoming() {
                if served.closing.load(Ordering::Relaxed) {
                    return;
                }
                let (Ok(connection), served) = (connection, Arc::clone(&served)) else { continue };
                std::thread::spawn(move || {
                    drop(Connection { stage: Stage { inner: served, port: 0 }, stream: connection }.serve())
                });
            }
        });
        Ok(Stage { inner, port })
    }

    /// The address to give to the app as that of the server.
    pub fn address(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Puts everything of `game` on the server.
    pub fn publish(&self, game: &Game) {
        for version in game.patches.keys() {
            self.put_patch(game, *version);
        }
        self.put_newest(game.latest());
        self.put_notes(game.patches.keys().copied());
        let mut install = game.install.clone();
        install.insert(crate::MARK.to_owned(), lists::mark(game.installed).to_vec());
        self.put(INSTALL, seven::install(&install, BLOCK));
    }

    /// Puts the bundle of a version and its list on the server, and leaves the newest
    /// version what it was.
    pub fn put_patch(&self, game: &Game, version: u32) {
        let files = &game.patches[&version];
        self.put_bundle(version, pack::bundle(files.iter().map(|(path, bytes)| (path.as_str(), &bytes[..]))));
        self.put(&list_path(version), lists::list(version, crc32fast::hash(&files[0].1)));
    }

    pub fn put_bundle(&self, version: u32, bytes: Vec<u8>) {
        self.put(&bundle_path(version), bytes);
    }

    pub fn put_newest(&self, version: u32) {
        self.put(&format!("{PATCHES}/Client_Patch_File/Online/vsn.dat.gsz"), lists::mark_file(version));
    }

    pub fn put_notes(&self, versions: impl IntoIterator<Item = u32>) {
        self.put(&format!("{PATCHES}/Client_Readme/readme.txt"), lists::notes(versions));
    }

    /// Takes a version off the server, as the game's own does with the old ones.
    pub fn remove_patch(&self, version: u32) {
        self.remove(&bundle_path(version));
        self.remove(&list_path(version));
    }

    /// Puts a file on the server, as of a day ago. One that was there before is replaced.
    pub fn put(&self, path: &str, bytes: Vec<u8>) {
        self.put_aged(path, bytes, Duration::from_secs(24 * 3600));
    }

    /// [`Stage::put`], as of so long ago.
    pub fn put_aged(&self, path: &str, bytes: Vec<u8>, age: Duration) {
        let mut state = self.state();
        state.puts += 1;
        let modified = now().saturating_sub(age.as_secs()) + if age.as_secs() > 3600 { state.puts } else { 0 };
        let etag = format!("\"{modified:x}{:03x}:{:x}\"", state.puts & 0xfff, bytes.len());
        state.files.insert(path.to_ascii_lowercase(), File { bytes: Arc::new(bytes), etag, modified });
    }

    pub fn remove(&self, path: &str) {
        self.state().files.remove(&path.to_ascii_lowercase());
    }

    /// What lies at `path`.
    pub fn get(&self, path: &str) -> Option<Vec<u8>> {
        self.state().files.get(&path.to_ascii_lowercase()).map(|file| file.bytes.to_vec())
    }

    /// Makes every answer for a file whose path contains `part` go wrong.
    pub fn fault(&self, part: &str, fault: Fault) {
        self.state().faults.push(Planned { part: part.to_ascii_lowercase(), left: None, fault });
    }

    /// Makes the next `times` answers go wrong.
    pub fn fault_times(&self, part: &str, times: u32, fault: Fault) {
        self.state().faults.push(Planned { part: part.to_ascii_lowercase(), left: Some(times), fault });
    }

    pub fn heal(&self) {
        self.state().faults.clear();
    }

    /// Does something once `count` more requests for a file whose path contains `part` have
    /// come in, before the last of them is answered.
    pub fn at_request(&self, part: &str, count: u32, does: impl FnOnce(&Stage) + Send + 'static) {
        self.state().hooks.push(Hook { part: part.to_ascii_lowercase(), after: count, does: Box::new(does) });
    }

    pub fn limit(&self, bytes_a_second: Option<u64>) {
        self.state().speed = bytes_a_second;
    }

    /// Every request since the last time this was called.
    pub fn take_asked(&self) -> Vec<Asked> {
        std::mem::take(&mut self.state().asked)
    }

    /// How many bytes of files have been sent, whatever became of them.
    pub fn sent(&self) -> u64 {
        self.inner.sent.load(Ordering::Relaxed)
    }
}

/// Where the full install is on the server.
pub fn install_path() -> &'static str {
    INSTALL
}

/// Where the bundle of a version is on the server.
pub fn bundle_path(version: u32) -> String {
    format!("{PATCHES}/Client_Patch_File/_patchdata_{version}.gsz")
}

/// Where the list of a version is on the server.
pub fn list_path(version: u32) -> String {
    format!("{PATCHES}/Client_info_File/{version}")
}

impl Drop for Stage {
    fn drop(&mut self) {
        // The connections hold one each, and those are not the server.
        if self.port != 0 {
            self.inner.closing.store(true, Ordering::Relaxed);
            // Wakes the thread that waits for connections, so that it sees that.
            drop(TcpStream::connect(("127.0.0.1", self.port)));
        }
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs())
}

struct Connection {
    stage: Stage,
    stream: TcpStream,
}

/// What a request asks for.
#[derive(Default)]
struct Request {
    path: String,
    range: Option<String>,
    known: Option<String>,
    agent: String,
}

impl Connection {
    fn closing(&self) -> bool {
        self.stage.inner.closing.load(Ordering::Relaxed)
    }

    fn serve(&mut self) -> io::Result<()> {
        self.stream.set_nodelay(true)?;
        while let Some(request) = self.request()? {
            if !self.answer(&request)? {
                break;
            }
        }
        self.stream.shutdown(Shutdown::Both)
    }

    /// Reads the next request. `None` once there is none within ten seconds.
    fn request(&mut self) -> io::Result<Option<Request>> {
        self.stream.set_read_timeout(Some(Duration::from_millis(100)))?;
        let (begun, mut head) = (Instant::now(), Vec::new());
        while !head.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            match self.stream.read(&mut byte) {
                Ok(0) => return Ok(None),
                Ok(_) => head.push(byte[0]),
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                    if self.closing() || begun.elapsed() > Duration::from_secs(10) {
                        return Ok(None);
                    }
                }
                Err(e) => return Err(e),
            }
        }
        let head = String::from_utf8_lossy(&head).into_owned();
        let mut lines = head.lines();
        let path = lines.next().and_then(|line| line.split(' ').nth(1)).unwrap_or("/");
        let mut request = Request { path: path.trim_start_matches('/').to_owned(), ..Request::default() };
        for line in lines {
            match line.split_once(": ").map(|(name, value)| (name.to_ascii_lowercase(), value.to_owned())) {
                Some((name, value)) if name == "range" => request.range = Some(value),
                Some((name, value)) if name == "if-none-match" => request.known = Some(value),
                Some((name, value)) if name == "user-agent" => request.agent = value,
                _ => {}
            }
        }
        Ok(Some(request))
    }

    /// Answers a request. Says whether the connection can take another one.
    fn answer(&mut self, request: &Request) -> io::Result<bool> {
        let key = request.path.to_ascii_lowercase();
        self.run_hooks(&key);
        let faults = self.faults(&key);
        let (file, speed) = {
            let state = self.stage.state();
            (state.files.get(&key).cloned(), state.speed)
        };

        if faults.contains(&Fault::Mute) {
            self.log(request, 0);
            return self.keep_silent();
        }
        let status =
            faults.iter().find_map(|fault| if let Fault::Status(status) = fault { Some(*status) } else { None });
        if let Some(status) = status {
            return self.short(request, status, "text/html", b"<html>made up</html>", "");
        }
        if faults.contains(&Fault::Page) {
            return self.short(request, 200, "text/html", b"<html><form>log in here</form></html>", "");
        }
        if let Some(Fault::Redirect(to)) = faults.iter().find(|fault| matches!(fault, Fault::Redirect(_))) {
            return self.short(request, 302, "text/html", b"", &format!("Location: {to}\r\n"));
        }
        let Some(file) = file else {
            return self.short(request, 404, "text/html", &[b' '; MISSING], "");
        };

        let len = file.bytes.len() as u64;
        let mut span = request.range.as_deref().and_then(|range| span_of(range, len));
        if request.known.as_deref() == Some(&file.etag) {
            return self.short(request, 304, "application/octet-stream", b"", &format!("ETag: {}\r\n", file.etag));
        }
        if request.range.is_some() && span.is_none() {
            return self.short(request, 416, "text/html", b"", &format!("Content-Range: bytes */{len}\r\n"));
        }
        if faults.contains(&Fault::Whole) {
            span = None;
        }
        if let (true, Some((from, to))) = (faults.contains(&Fault::OtherPart), &mut span) {
            (*from, *to) = (from.saturating_sub(1), *to - 1);
        }

        let (from, to) = span.unwrap_or((0, len));
        let mut head = format!(
            "HTTP/1.1 {}\r\nDate: {}\r\nETag: {}\r\nLast-Modified: {}\r\nAccept-Ranges: bytes\r\n",
            if span.is_some() { "206 Partial Content" } else { "200 OK" },
            http_time(now()),
            file.etag,
            http_time(file.modified),
        );
        if span.is_some() {
            head += &format!("Content-Range: bytes {from}-{}/{len}\r\n", to - 1);
        }
        let endless = faults.contains(&Fault::NoLength);
        if endless {
            head += "Connection: close\r\n";
        } else {
            head += &format!("Content-Length: {}\r\nKeep-Alive: timeout=10\r\n", to - from);
        }
        if faults.contains(&Fault::Packed) {
            head += "Content-Encoding: gzip\r\n";
        }
        head += "Content-Type: application/octet-stream\r\n\r\n";
        self.log(request, if span.is_some() { 206 } else { 200 });
        self.stream.write_all(head.as_bytes())?;

        let (mut cut, mut stall) = (None, None);
        for fault in &faults {
            match fault {
                Fault::Cut(after) => cut = Some(*after),
                Fault::Stall(after) => stall = Some(*after),
                _ => {}
            }
        }
        let last = cut.or(stall).map_or(to, |after| to.min(from + after));
        let (begun, mut at) = (Instant::now(), from);
        while at < last {
            let end = last.min(at + (64 << 10));
            let mut bytes = file.bytes[at as usize..end as usize].to_vec();
            for fault in &faults {
                if let Fault::Flip(place) = fault
                    && (at..end).contains(place)
                {
                    bytes[(place - at) as usize] ^= 0x55;
                }
            }
            self.stream.write_all(&bytes)?;
            self.stage.inner.sent.fetch_add(end - at, Ordering::Relaxed);
            at = end;
            if let Some(speed) = speed {
                let due = Duration::from_secs_f64((at - from) as f64 / speed as f64);
                std::thread::sleep(due.saturating_sub(begun.elapsed()));
            }
            if self.closing() {
                return Ok(false);
            }
        }
        if cut.is_some() {
            return Ok(false);
        }
        if stall.is_some() {
            return self.keep_silent();
        }
        Ok(!endless)
    }

    fn run_hooks(&self, key: &str) {
        let mut due = Vec::new();
        {
            let mut state = self.stage.state();
            let mut at = 0;
            while at < state.hooks.len() {
                let hook = &mut state.hooks[at];
                if key.contains(&hook.part) {
                    hook.after -= 1;
                    if hook.after == 0 {
                        due.push(state.hooks.remove(at));
                        continue;
                    }
                }
                at += 1;
            }
        }
        due.into_iter().for_each(|hook| (hook.does)(&self.stage));
    }

    fn faults(&self, key: &str) -> Vec<Fault> {
        let mut state = self.stage.state();
        let mut faults = Vec::new();
        for planned in &mut state.faults {
            if key.contains(&planned.part) && planned.left != Some(0) {
                planned.left = planned.left.map(|left| left - 1);
                faults.push(planned.fault.clone());
            }
        }
        faults
    }

    fn log(&self, request: &Request, status: u16) {
        let (path, range, agent) = (request.path.clone(), request.range.clone(), request.agent.clone());
        self.stage.state().asked.push(Asked { path, range, status, agent });
    }

    fn short(&mut self, request: &Request, status: u16, kind: &str, body: &[u8], more: &str) -> io::Result<bool> {
        self.log(request, status);
        let head = format!(
            "HTTP/1.1 {status} Made up\r\nDate: {}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n{more}\r\n",
            http_time(now()),
            body.len()
        );
        self.stream.write_all(head.as_bytes())?;
        self.stream.write_all(body)?;
        Ok(true)
    }

    /// Says nothing until the other side gives up, or half a minute has gone by.
    fn keep_silent(&mut self) -> io::Result<bool> {
        self.stream.set_read_timeout(Some(Duration::from_millis(50)))?;
        for _ in 0..600 {
            match self.stream.read(&mut [0]) {
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
                _ => break,
            }
            if self.closing() {
                break;
            }
        }
        Ok(false)
    }
}

/// Which bytes of a file that is `len` long a request asks for.
fn span_of(range: &str, len: u64) -> Option<(u64, u64)> {
    let (first, last) = range.strip_prefix("bytes=")?.split_once('-')?;
    if first.is_empty() {
        let count: u64 = last.parse().ok()?;
        return (len > 0 && count > 0).then_some((len.saturating_sub(count), len));
    }
    let first: u64 = first.parse().ok()?;
    let last = if last.is_empty() { len } else { last.parse::<u64>().ok()?.saturating_add(1).min(len) };
    (first < last).then_some((first, last))
}

/// A time as HTTP writes it: `Wed, 30 Dec 2026 23:18:44 GMT`.
fn http_time(seconds: u64) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let (days, clock) = (seconds / 86_400, seconds % 86_400);
    // Counted from March of the year 0, in spans of 400 years.
    let from_march = days + 719_468;
    let (era, day) = (from_march / 146_097, from_march % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day_of_year = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day_of_year + 2) / 153;
    let (day, month) = (day_of_year - (153 * month + 2) / 5 + 1, (month + 2) % 12);
    let year = era * 400 + year + u64::from(month < 2);
    format!(
        "{}, {day:02} {} {year} {:02}:{:02}:{:02} GMT",
        DAYS[(days % 7) as usize],
        MONTHS[month as usize],
        clock / 3600,
        clock / 60 % 60,
        clock % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_written_as_the_server_writes_them() {
        assert_eq!(http_time(0), "Thu, 01 Jan 1970 00:00:00 GMT");
        assert_eq!(http_time(1_798_672_724), "Wed, 30 Dec 2026 23:18:44 GMT");
        assert_eq!(http_time(1_709_208_001), "Thu, 29 Feb 2024 12:00:01 GMT");
        assert_eq!(http_time(1_709_251_200), "Fri, 01 Mar 2024 00:00:00 GMT");
    }

    #[test]
    fn parts_of_a_file_are_found() {
        assert_eq!(span_of("bytes=0-9", 100), Some((0, 10)));
        assert_eq!(span_of("bytes=90-200", 100), Some((90, 100)));
        assert_eq!(span_of("bytes=-10", 100), Some((90, 100)));
        assert_eq!(span_of("bytes=-200", 100), Some((0, 100)));
        assert_eq!(span_of("bytes=100-101", 100), None);
    }
}
