//! Requests to the patch server, and what is made of its answers.
//!
//! Waiting for a server cannot be broken off: a request ends when the server answers or when
//! a time limit runs out, and until then the thread that made it is held. So every request is
//! made on a thread of its own, and waited for here, where a pause is heard within a moment.
//! After a pause that thread is left to end by itself, and what it brings is dropped.

use std::io::Read;
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};

use crate::error::ServerError;
use crate::zip::days_since_1970;

/// Answers whether the caller wants the work to stop.
pub type Stop<'a> = &'a (dyn Fn() -> bool + Sync);

/// How long a server is given.
#[derive(Debug, Clone, Copy)]
pub struct Patience {
    /// How often it is asked in a row without getting on by a single byte.
    pub attempts: u32,
    /// The wait before it is asked for the second time. Every later wait is twice as long,
    /// up to [`LONGEST_WAIT`].
    pub first_wait: Duration,
    /// How long it may say nothing in the middle of an answer.
    pub silence: Duration,
}

impl Default for Patience {
    /// Rides out about half a minute without a connection.
    fn default() -> Patience {
        Patience { attempts: 8, first_wait: Duration::from_millis(500), silence: Duration::from_secs(30) }
    }
}

const LONGEST_WAIT: Duration = Duration::from_secs(8);

impl Patience {
    fn wait(&self, failures: u32) -> Duration {
        self.first_wait.saturating_mul(1 << failures.saturating_sub(1).min(8)).min(LONGEST_WAIT)
    }
}

/// How often it is looked whether to stop while there is nothing else to do.
const LOOK: Duration = Duration::from_millis(50);

/// Waits, and stops waiting as soon as the caller wants to stop.
pub fn wait(time: Duration, stop: Stop) -> Result<(), ServerError> {
    let end = Instant::now() + time;
    loop {
        if stop() {
            return Err(ServerError::Stopped);
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        std::thread::sleep(LOOK.min(left));
    }
}

/// How much of a file is asked for at once. A file that is replaced on the server is noticed
/// with the next request. Smaller pieces would notice it sooner and leave the line idle more
/// often, for as long as a question takes to the server and back.
const PIECE: u64 = 64 << 20;

/// The bytes of an answer are handed on in portions of this size, and this many of them may
/// wait for whoever unpacks and writes them. A disk that is slow for a moment does not hold
/// up the line, and one that stays slow slows the download down instead of filling the memory.
const PORTION: usize = 256 << 10;
const WAITING: usize = 64;
/// How long a portion is filled up. On a slow line one that is not full is handed on after
/// this, so that a download that goes on is seen to.
const FILLING: Duration = Duration::from_millis(100);

/// How often a file that comes only whole is begun again without getting further than ever
/// before, and what counts as further.
const RESTARTS: u32 = 5;
const FURTHER: u64 = 1 << 20;

/// Why a request came to nothing.
#[derive(Debug)]
enum Trouble {
    /// The line failed or the server is having a bad moment. Asking again may well work.
    Passing(String),
    /// All of the file came where a part of it was asked for.
    Whole,
    /// Asking again would bring the same.
    Final(ServerError),
}

impl From<ServerError> for Trouble {
    fn from(e: ServerError) -> Trouble {
        Trouble::Final(e)
    }
}

pub(crate) struct Net {
    agent: ureq::Agent,
    pub(crate) patience: Patience,
}

/// Which part of a file a request is for.
#[derive(Clone, Copy)]
enum Part {
    All,
    /// From the first byte up to the one before the second.
    Span(u64, u64),
    /// This many bytes at the end.
    Last(u64),
}

struct Ask<'a> {
    url: &'a str,
    part: Part,
    /// The tag of what is known already: the server then says no more than that it is.
    known: Option<&'a str>,
}

/// The head of an answer. The body is taken from [`Net::ask`]'s channel.
#[derive(Debug, Clone, Default)]
struct Head {
    status: u16,
    len: Option<u64>,
    /// The part of the file this is, and how long all of the file is.
    span: Option<(u64, u64, u64)>,
    etag: Option<String>,
    modified: Option<String>,
    date: Option<String>,
    encoded: bool,
}

enum Arrival {
    Head(Head),
    Bytes(Vec<u8>),
    End,
    Lost(Trouble),
}

/// An answer as it comes in.
struct Answer {
    head: Head,
    arrivals: Receiver<Arrival>,
}

/// A file on the server, as it was when it was first asked about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteFile {
    pub url: String,
    pub len: u64,
    pub etag: Option<String>,
    pub modified: Option<String>,
    /// How long before that it was put there, by the server's own clock.
    pub age: Option<Duration>,
    /// Whether a part of it came when a part of it was asked for. Something between the PC and
    /// the server may let files through only whole.
    pub in_parts: bool,
}

/// A small file, all of it.
pub(crate) struct Small {
    pub file: RemoteFile,
    pub bytes: Vec<u8>,
}

impl Net {
    pub(crate) fn new(https_only: bool, patience: Patience) -> Net {
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::NativeTls)
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .build();
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .https_only(https_only)
            .tls_config(tls)
            // The server has no reason to send anyone elsewhere. Whoever does is not it.
            .max_redirects(0)
            .max_redirects_will_error(false)
            // The server drops a connection that was not used for ten seconds.
            .max_idle_age(Duration::from_secs(8))
            // As many as are ever used at once, to look for versions.
            .max_idle_connections_per_host(8)
            .timeout_resolve(Some(Duration::from_secs(15)))
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(patience.silence))
            .timeout_per_read(Some(patience.silence))
            .build()
            .into();
        Net { agent, patience }
    }

    /// Sends a request and waits for the head of the answer.
    fn ask(&self, ask: &Ask, stop: Stop) -> Result<Answer, Trouble> {
        let mut request = self.agent.get(ask.url);
        match ask.part {
            Part::All => {}
            Part::Span(from, to) => request = request.header("Range", format!("bytes={from}-{}", to - 1)),
            Part::Last(len) => request = request.header("Range", format!("bytes=-{len}")),
        }
        if let Some(known) = ask.known {
            request = request.header("If-None-Match", known);
        }
        let (arrived, arrivals) = sync_channel(WAITING);
        let work = move || {
            // Once nobody waits for it any more, whatever comes is dropped with the thread.
            let mut body = match request.call() {
                Ok(response) => {
                    if arrived.send(Arrival::Head(head_of(&response))).is_err() {
                        return;
                    }
                    response.into_body().into_reader()
                }
                Err(e) => return drop(arrived.send(Arrival::Lost(trouble_of(e)))),
            };
            loop {
                let mut portion = vec![0; PORTION];
                let (len, end) = fill(&mut body, &mut portion);
                portion.truncate(len);
                if len > 0 && arrived.send(Arrival::Bytes(portion)).is_err() {
                    return;
                }
                if let Some(end) = end {
                    return drop(arrived.send(end));
                }
            }
        };
        std::thread::Builder::new()
            .name("gmc-request".to_owned())
            .spawn(work)
            .map_err(|e| Trouble::Passing(format!("no thread for a request: {e}")))?;
        match next(&arrivals, stop)? {
            Arrival::Head(head) => Ok(Answer { head, arrivals }),
            Arrival::Lost(trouble) => Err(trouble),
            Arrival::Bytes(_) | Arrival::End => Err(Trouble::Passing("an answer without a head".to_owned())),
        }
    }

    /// Runs `attempt` until it comes to an end that asking again would not change.
    fn patiently<T>(&self, stop: Stop, mut attempt: impl FnMut() -> Result<T, Trouble>) -> Result<T, ServerError> {
        let mut failures = 0;
        loop {
            if stop() {
                return Err(ServerError::Stopped);
            }
            match attempt() {
                Ok(value) => return Ok(value),
                Err(Trouble::Final(e)) => return Err(e),
                Err(Trouble::Whole) => return Err(ServerError::Odd("all of a file for a part of it".to_owned())),
                Err(Trouble::Passing(detail)) => {
                    failures += 1;
                    if failures >= self.patience.attempts {
                        return Err(ServerError::NoAnswer(detail));
                    }
                    wait(self.patience.wait(failures), stop)?;
                }
            }
        }
    }

    /// Fetches a file of at most `limit` bytes. `None` where it is still the one tagged
    /// `known`.
    pub(crate) fn small(
        &self,
        url: &str,
        limit: u64,
        known: Option<&str>,
        stop: Stop,
    ) -> Result<Option<Small>, ServerError> {
        self.patiently(stop, || {
            let answer = self.ask(&Ask { url, part: Part::All, known }, stop)?;
            match answer.head.status {
                200 => {}
                304 if known.is_some() => return Ok(None),
                status => return Err(refused(status)),
            }
            let head = answer.head.clone();
            let bytes = collect(answer, limit, stop)?;
            let file = head.file(url, bytes.len() as u64);
            Ok(Some(Small { file, bytes }))
        })
    }

    /// Fetches the last `len` bytes of a file, or all of it where it is shorter.
    pub(crate) fn tail(&self, url: &str, len: u64, stop: Stop) -> Result<Small, ServerError> {
        self.patiently(stop, || {
            let answer = self.ask(&Ask { url, part: Part::Last(len), known: None }, stop)?;
            match (answer.head.status, answer.head.span, answer.head.len) {
                (206, Some((from, to, total)), _) if to == total && from == total.saturating_sub(len) => {
                    let file = answer.head.file(url, total);
                    answer.head.check(&file, from, to)?;
                    Ok(Small { file, bytes: collect(answer, to - from, stop)? })
                }
                // The whole file comes instead. It may be a gigabyte, of which the end is kept.
                (200, _, Some(total)) if total > 0 => {
                    let file = answer.head.file(url, total);
                    let mut bytes = Vec::new();
                    let mut whole = Whole { answer: Some(answer), ..Whole::default() };
                    whole.read(self, &file, total.saturating_sub(len), total, stop, &mut |part| {
                        bytes.extend_from_slice(part);
                        Ok(())
                    })?;
                    Ok(Small { file, bytes })
                }
                (200 | 206, ..) => Err(ServerError::Odd(format!("another part of {url} than asked for")).into()),
                // There is no last byte: the file is empty.
                (416, ..) => Err(ServerError::form(None, format!("{url} is empty")).into()),
                (status, ..) => Err(refused(status)),
            }
        })
    }

    /// Whether the file is still the one it was.
    pub(crate) fn is_same(&self, file: &RemoteFile, stop: Stop) -> Result<bool, ServerError> {
        let found = self.patiently(stop, || {
            let known = file.etag.as_deref();
            let answer = self.ask(&Ask { url: &file.url, part: Part::Span(0, 1), known }, stop)?;
            Ok(match answer.head.status {
                304 => true,
                206 => answer.head.check(file, 0, 1).is_ok(),
                200 => answer.head.len.is_none_or(|len| len == file.len) && answer.head.tags_match(file),
                404 => false,
                status => return Err(refused(status)),
            })
        })?;
        Ok(found)
    }
}

/// Takes the bytes of a file as they come. An error of its own ends the reading.
pub type Each<'a> = &'a mut dyn FnMut(&[u8]) -> Result<(), ServerError>;

/// Fills `portion` from the body of an answer. Says how much of it is filled, and how the
/// body ended if it did.
fn fill(body: &mut impl Read, portion: &mut [u8]) -> (usize, Option<Arrival>) {
    let begun = Instant::now();
    let mut len = 0;
    while len < portion.len() && (len == 0 || begun.elapsed() < FILLING) {
        match body.read(&mut portion[len..]) {
            Ok(0) => return (len, Some(Arrival::End)),
            Ok(count) => len += count,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return (len, Some(Arrival::Lost(Trouble::Passing(format!("connection lost: {e}"))))),
        }
    }
    (len, None)
}

/// Waits for what comes next, and hears a pause while it does.
fn next(arrivals: &Receiver<Arrival>, stop: Stop) -> Result<Arrival, Trouble> {
    loop {
        if stop() {
            return Err(ServerError::Stopped.into());
        }
        match arrivals.recv_timeout(LOOK) {
            Ok(arrival) => return Ok(arrival),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err(Trouble::Passing("the request was given up".to_owned()));
            }
        }
    }
}

/// Reads the body of an answer, which may be `limit` bytes long.
fn collect(answer: Answer, limit: u64, stop: Stop) -> Result<Vec<u8>, Trouble> {
    let mut bytes = Vec::new();
    loop {
        match next(&answer.arrivals, stop)? {
            Arrival::Bytes(portion) => bytes.extend_from_slice(&portion),
            Arrival::End => break,
            Arrival::Lost(trouble) => return Err(trouble),
            Arrival::Head(_) => {}
        }
        if bytes.len() as u64 > limit {
            return Err(ServerError::Odd(format!("an answer of more than {limit} bytes")).into());
        }
    }
    if answer.head.len.is_some_and(|len| len != bytes.len() as u64) {
        return Err(Trouble::Passing("the answer was cut off".to_owned()));
    }
    Ok(bytes)
}

fn head_of(response: &ureq::http::Response<ureq::Body>) -> Head {
    let text = |name: &str| Some(response.headers().get(name)?.to_str().ok()?.to_owned());
    Head {
        status: response.status().as_u16(),
        len: text("content-length").and_then(|len| len.parse().ok()),
        span: text("content-range").and_then(|range| span(&range)),
        etag: text("etag").filter(|etag| !etag.starts_with("W/")),
        modified: text("last-modified"),
        date: text("date"),
        encoded: text("content-encoding").is_some_and(|encoding| encoding != "identity"),
    }
}

/// Reads `bytes 0-65535/4141457`: the first byte, the one after the last, and all there are.
fn span(range: &str) -> Option<(u64, u64, u64)> {
    let (part, total) = range.strip_prefix("bytes ")?.split_once('/')?;
    let (first, last) = part.split_once('-')?;
    let (first, last, total): (u64, u64, u64) = (first.parse().ok()?, last.parse().ok()?, total.parse().ok()?);
    (first <= last && last < total).then_some((first, last + 1, total))
}

impl Head {
    fn file(&self, url: &str, len: u64) -> RemoteFile {
        let time = |text: &Option<String>| text.as_deref().and_then(seconds);
        let age = match (time(&self.date), time(&self.modified)) {
            (Some(now), Some(then)) => Some(Duration::from_secs(now.saturating_sub(then))),
            _ => None,
        };
        RemoteFile {
            url: url.to_owned(),
            len,
            etag: self.etag.clone(),
            modified: self.modified.clone(),
            age,
            in_parts: self.status == 206,
        }
    }

    fn tags_match(&self, file: &RemoteFile) -> bool {
        self.etag == file.etag && self.modified == file.modified
    }

    /// Holds an answer for a part of a file against what is known of the file. The server
    /// does not do this for us: it was seen to send a part of the new file to someone who
    /// had asked for a part of the old one, and said so, with `If-Range`.
    fn check(&self, file: &RemoteFile, from: u64, to: u64) -> Result<(), Trouble> {
        match self.status {
            206 => {}
            // The file is shorter than it was.
            416 => return Err(ServerError::Changed.into()),
            status => return Err(refused(status)),
        }
        if self.encoded {
            return Err(ServerError::Odd("a part of a file, and packed".to_owned()).into());
        }
        let Some((sent_from, sent_to, len)) = self.span else {
            return Err(ServerError::Odd("a part of a file that does not say which".to_owned()).into());
        };
        if len != file.len || !self.tags_match(file) {
            return Err(ServerError::Changed.into());
        }
        if (sent_from, sent_to) != (from, to) {
            let detail = format!("asked for {from} to {to} and was sent {sent_from} to {sent_to}");
            return Err(Trouble::Passing(detail));
        }
        Ok(())
    }
}

/// What an answer with another status than the one hoped for means.
fn refused(status: u16) -> Trouble {
    match status {
        404 | 410 => ServerError::NotThere.into(),
        // Busy, or in the middle of a change. "Forbidden" is what some servers say of a file
        // that is just being put there.
        403 | 408 | 429 | 500.. => Trouble::Passing(format!("status {status}")),
        _ => ServerError::Odd(format!("status {status}")).into(),
    }
}

fn trouble_of(e: ureq::Error) -> Trouble {
    let detail = e.to_string();
    if is_about_certificate(&detail) {
        return ServerError::Certificate(detail).into();
    }
    match e {
        ureq::Error::BadUri(_) | ureq::Error::RequireHttpsOnly(_) | ureq::Error::Http(_) => {
            ServerError::Odd(detail).into()
        }
        _ => Trouble::Passing(detail),
    }
}

/// Whether an error of Windows says that it does not trust a certificate. The number is all
/// there is to tell by, and it only comes with the text.
fn is_about_certificate(detail: &str) -> bool {
    let number = detail.rsplit_once("(os error ").and_then(|(_, rest)| rest.split(')').next()?.parse::<i32>().ok());
    // Everything the part of Windows that judges certificates finds wrong is 0x800B01xx. The
    // others are what the part that speaks TLS says about them: an unknown root, a wrong
    // name, out of date, not known, for another use, and withdrawn.
    number.is_some_and(|number| {
        let number = number as u32;
        number >> 8 == 0x80_0b01
            || [0x8009_0325, 0x8009_0322, 0x8009_0328, 0x8009_0327, 0x8009_0349, 0x8009_2010].contains(&number)
    })
}

/// Reads a time as HTTP writes it, `Wed, 30 Dec 2026 23:18:44 GMT`, as seconds since 1970.
fn seconds(text: &str) -> Option<u64> {
    let mut fields = text.split_once(", ")?.1.split(' ');
    let day: u32 = fields.next()?.parse().ok()?;
    let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let month = fields.next()?;
    let month = months.iter().position(|name| *name == month)? as u32 + 1;
    let year: u32 = fields.next()?.parse().ok().filter(|year| *year >= 1970)?;
    let mut clock = fields.next()?.split(':').map(|part| part.parse::<u64>().ok());
    let (hour, minute, second) = (clock.next()??, clock.next()??, clock.next()??);
    Some(days_since_1970(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second)
}

/// Reads parts of one file, from its beginning towards its end.
///
/// A connection that is lost is made up for here: whoever takes the bytes gets every byte of
/// what they asked for once and in order, and does not hear of it.
pub struct Reader<'a> {
    net: &'a Net,
    pub file: RemoteFile,
    /// Set once the server, or something on the way to it, turned out to send files only
    /// whole.
    whole: Option<Whole>,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(net: &'a Net, file: RemoteFile) -> Reader<'a> {
        Reader { net, file, whole: None }
    }

    /// Whether the file comes only whole, so that everything between the parts comes too.
    pub fn is_whole(&self) -> bool {
        self.whole.is_some()
    }

    /// Hands the bytes from `from` up to `to` to `each`. The parts asked for one after the
    /// other have to come one after the other in the file as well.
    pub fn read(&mut self, from: u64, to: u64, stop: Stop, each: Each) -> Result<(), ServerError> {
        let mut at = from;
        let mut failures = 0;
        while at < to {
            if stop() {
                return Err(ServerError::Stopped);
            }
            let before = at;
            let outcome = match &mut self.whole {
                Some(whole) => whole.read(self.net, &self.file, at, to, stop, &mut |bytes| {
                    at += bytes.len() as u64;
                    each(bytes)
                }),
                None => self.piece(&mut at, to, stop, each),
            };
            match outcome {
                Ok(()) => failures = 0,
                Err(Trouble::Whole) => self.whole = Some(Whole::default()),
                Err(Trouble::Final(e)) => return Err(e),
                Err(Trouble::Passing(detail)) => {
                    failures = if at > before { 1 } else { failures + 1 };
                    if failures >= self.net.patience.attempts {
                        return Err(ServerError::NoAnswer(detail));
                    }
                    wait(self.net.patience.wait(failures), stop)?;
                }
            }
        }
        Ok(())
    }

    /// Asks for the next piece, and moves `at` on by what arrives of it.
    fn piece(&self, at: &mut u64, to: u64, stop: Stop, each: Each) -> Result<(), Trouble> {
        let to = to.min(*at + PIECE);
        let answer = self.net.ask(&Ask { url: &self.file.url, part: Part::Span(*at, to), known: None }, stop)?;
        if answer.head.status == 200 {
            return Err(Trouble::Whole);
        }
        answer.head.check(&self.file, *at, to)?;
        loop {
            match next(&answer.arrivals, stop)? {
                Arrival::Bytes(bytes) => {
                    if bytes.len() as u64 > to - *at {
                        return Err(Trouble::Passing("the server sent more than it said".to_owned()));
                    }
                    *at += bytes.len() as u64;
                    each(&bytes)?;
                }
                Arrival::End if *at == to => return Ok(()),
                Arrival::End => return Err(Trouble::Passing("the answer was cut off".to_owned())),
                Arrival::Lost(trouble) => return Err(trouble),
                Arrival::Head(_) => {}
            }
        }
    }
}

/// A file that is read from its first byte on because no part of it can be asked for. What
/// lies before the bytes that are wanted is passed over.
///
/// Every lost connection means starting over, so a line that never holds long enough would
/// be tried for ever. It is given up once it no longer gets further than it did before.
#[derive(Default)]
struct Whole {
    answer: Option<Answer>,
    /// How much of the file was taken from the answer.
    at: u64,
    /// What came with the last portion and was not wanted yet.
    rest: Vec<u8>,
    furthest: u64,
    restarts: u32,
}

impl Whole {
    fn read(
        &mut self,
        net: &Net,
        file: &RemoteFile,
        from: u64,
        to: u64,
        stop: Stop,
        each: Each,
    ) -> Result<(), Trouble> {
        if self.answer.is_none() || self.at > from {
            let answer = net.ask(&Ask { url: &file.url, part: Part::All, known: None }, stop)?;
            if answer.head.status != 200 {
                return Err(refused(answer.head.status));
            }
            if answer.head.len.is_some_and(|len| len != file.len) || !answer.head.tags_match(file) {
                return Err(ServerError::Changed.into());
            }
            (self.answer, self.at) = (Some(answer), 0);
            self.rest.clear();
        }
        let mut wanted = from;
        while wanted < to {
            if self.rest.is_empty() {
                let answer = self.answer.as_ref().expect("an answer was asked for above");
                match next(&answer.arrivals, stop) {
                    Ok(Arrival::Bytes(bytes)) => self.rest = bytes,
                    Ok(Arrival::Head(_)) => continue,
                    Ok(Arrival::End) => return Err(self.lost("the answer was cut off".to_owned())),
                    Ok(Arrival::Lost(Trouble::Passing(detail))) => return Err(self.lost(detail)),
                    Ok(Arrival::Lost(trouble)) | Err(trouble) => return Err(trouble),
                }
            }
            let (start, len) = (self.at, self.rest.len() as u64);
            let first = wanted.saturating_sub(start).min(len);
            let last = (to - start).min(len);
            if first < last {
                each(&self.rest[first as usize..last as usize])?;
                wanted += last - first;
            }
            self.rest.drain(..last as usize);
            self.at += last;
        }
        Ok(())
    }

    /// The connection is gone. Counts how often that happened without getting anywhere.
    fn lost(&mut self, detail: String) -> Trouble {
        if self.at >= self.furthest + FURTHER {
            self.restarts = 0;
        } else {
            self.restarts += 1;
        }
        self.furthest = self.furthest.max(self.at);
        (self.answer, self.at) = (None, 0);
        self.rest.clear();
        if self.restarts >= RESTARTS {
            return ServerError::NoAnswer(format!("{detail}, {RESTARTS} times without getting further")).into();
        }
        Trouble::Passing(detail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_of_the_server_are_read() {
        assert_eq!(seconds("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(seconds("Wed, 30 Dec 2026 23:18:44 GMT"), Some(1_798_672_724));
        assert_eq!(seconds("Thu, 29 Feb 2024 12:00:01 GMT"), Some(1_709_208_001));
        for odd in ["", "yesterday", "Wed, 30 Foo 2026 23:18:44 GMT", "Wed, 30 Dec 2026", "Wed, x Dec 2026 1:2:3 GMT"] {
            assert_eq!(seconds(odd), None, "{odd:?}");
        }
    }

    #[test]
    fn untrusted_certificate_is_told_from_a_line_that_fails() {
        for (number, about) in [
            (0x8009_0325u32, true),
            (0x800b_0101, true),
            (0x800b_0109, true),
            (0x800b_010f, true),
            (0x8009_0326, false),
            (10_054, false),
        ] {
            let text = format!("native-tls: something in the user's language. (os error {})", number as i32);
            assert_eq!(is_about_certificate(&text), about, "{number:#x}");
        }
        assert!(!is_about_certificate("timeout: connect"));
    }

    #[test]
    fn waits_grow_and_stay_bearable() {
        let patience = Patience::default();
        let waits: Vec<u64> = (1..=8).map(|failures| patience.wait(failures).as_millis() as u64).collect();
        assert_eq!(waits, [500, 1000, 2000, 4000, 8000, 8000, 8000, 8000]);
    }
}
