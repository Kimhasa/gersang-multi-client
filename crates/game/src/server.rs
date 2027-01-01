//! The server the game's patches come from.

use std::fmt;
use std::time::Duration;

use crate::error::ServerError;
use crate::full::{self, Install};
use crate::manifest::{self, Manifest};
use crate::net::{Net, Patience, Reader, RemoteFile, Stop, wait};
use crate::version::Version;
use crate::zip::{self, Directory, Entry, Method};

/// Where the patches of the game are, and its full install.
const PATCHES: &str = "https://akgersang.xdn.kinxcdn.com";
const INSTALL: &str = "https://ak-gersangkr.xcache.kinxcdn.com";

/// A server that holds the patches of the game and its full install.
pub struct Server {
    patches: String,
    install: String,
    net: Net,
}

/// An address that is not used for a server: it is not `https://`, and not `http://` on this
/// PC either.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadAddress(pub String);

/// The newest version on the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Latest {
    pub version: Version,
    /// Lets the server say in a word that nothing has changed: see [`Server::newer`].
    pub file: RemoteFile,
}

/// The bundle of a version: every file the version changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bundle {
    pub version: Version,
    pub file: RemoteFile,
    pub directory: Directory,
}

/// Longer than any file asked for this way has ever been.
const LONGEST_SMALL: u64 = 8 << 20;

impl Server {
    /// The game's own server.
    pub fn official() -> Server {
        Server {
            patches: format!("{PATCHES}/Gersang/Patch/Gersang_Server"),
            install: format!("{INSTALL}/FullClient/Gersang_Install.7z"),
            net: Net::new(true, Patience::default()),
        }
    }

    /// A server that is laid out as the game's own, at another address. For tests and for
    /// trying out the app: one on this PC may do without HTTPS.
    pub fn at(address: &str) -> Result<Server, BadAddress> {
        let address = address.trim_end_matches('/');
        let local = address.strip_prefix("http://").is_some_and(|host| {
            let host = host.split('/').next().unwrap_or_default();
            let host = host.rsplit_once(':').map_or(host, |(host, _)| host);
            ["127.0.0.1", "localhost"].contains(&host)
        });
        if !local && !address.starts_with("https://") {
            return Err(BadAddress(address.to_owned()));
        }
        Ok(Server {
            patches: format!("{address}/Gersang/Patch/Gersang_Server"),
            install: format!("{address}/FullClient/Gersang_Install.7z"),
            net: Net::new(!local, Patience::default()),
        })
    }

    /// The same server, given another time to answer. For tests, which cannot wait as long
    /// as a user can.
    #[doc(hidden)]
    pub fn with_patience(self, patience: Patience) -> Server {
        let https_only = !self.patches.starts_with("http://");
        Server { net: Net::new(https_only, patience), ..self }
    }

    pub fn patience(&self) -> Patience {
        self.net.patience
    }

    /// Asks for the newest version.
    pub fn latest(&self, stop: Stop) -> Result<Latest, ServerError> {
        // "Nothing has changed" is no answer to a question that names nothing.
        self.mark(None, stop)?.ok_or_else(|| ServerError::Odd("no mark".to_owned()))
    }

    /// Asks for the newest version when `known` is what the server said the last time.
    /// `None` where it still says the same.
    pub fn newer(&self, known: &Latest, stop: Stop) -> Result<Option<Latest>, ServerError> {
        self.mark(known.file.etag.as_deref(), stop)
    }

    fn mark(&self, known: Option<&str>, stop: Stop) -> Result<Option<Latest>, ServerError> {
        let url = format!("{}/Client_Patch_File/Online/vsn.dat.gsz", self.patches);
        let Some(small) = self.net.small(&url, LONGEST_SMALL, known, stop)? else { return Ok(None) };
        let version = read_mark(&small.bytes).map_err(|detail| ServerError::form(None, format!("mark: {detail}")))?;
        Ok(Some(Latest { version, file: small.file }))
    }

    /// The list of a version. [`ServerError::NotThere`] says that there is no such version,
    /// and no other answer does.
    pub fn manifest(&self, version: Version, stop: Stop) -> Result<Manifest, ServerError> {
        Ok(self.manifest_with_age(version, stop)?.0)
    }

    /// [`Server::manifest`], with how long ago the list was put on the server.
    pub fn manifest_with_age(&self, version: Version, stop: Stop) -> Result<(Manifest, Option<Duration>), ServerError> {
        let url = format!("{}/Client_info_File/{version}", self.patches);
        for _ in 0..3 {
            let Some(small) = self.net.small(&url, LONGEST_SMALL, None, stop)? else { continue };
            if !manifest::is_cut_off(&small.bytes) {
                return Ok((manifest::parse(version, &small.bytes)?, small.file.age));
            }
            // A list without its end came through a line that broke without saying so, or is
            // being written this moment.
            wait(self.net.patience.first_wait, stop)?;
        }
        Err(ServerError::form(version, "list: it has no end"))
    }

    /// The versions the server's notes tell of, the newest first.
    pub fn notes(&self, stop: Stop) -> Result<Vec<Version>, ServerError> {
        let url = format!("{}/Client_Readme/readme.txt", self.patches);
        let small = self.net.small(&url, LONGEST_SMALL, None, stop)?;
        Ok(small.map(|small| manifest::versions_in_notes(&small.bytes)).unwrap_or_default())
    }

    /// The bundle of a version, of which nothing but the directory at its end is fetched.
    pub fn bundle(&self, version: Version, stop: Stop) -> Result<Bundle, ServerError> {
        let url = format!("{}/Client_Patch_File/{}", self.patches, manifest::bundle_name(version));
        let form = |unknown: zip::Unknown| ServerError::form(version, format!("bundle: {}", unknown.0));
        let end = self.net.tail(&url, zip::TAIL, stop)?;
        let place = zip::find(&end.bytes, end.file.len).map_err(form)?;
        let end_at = end.file.len - end.bytes.len() as u64;
        let bytes = if place.at >= end_at {
            let from = (place.at - end_at) as usize;
            end.bytes[from..from + place.len as usize].to_vec()
        } else {
            let mut bytes = Vec::with_capacity(place.len as usize);
            self.reader(&end.file).read(place.at, place.at + place.len, stop, &mut |part| {
                bytes.extend_from_slice(part);
                Ok(())
            })?;
            bytes
        };
        let directory = zip::read(place, &bytes).map_err(form)?;
        Ok(Bundle { version, file: end.file, directory })
    }

    /// How long ago the bundle of a version was put on the server, by the server's own clock.
    /// Also of one that cannot be read, which may be because it is just being put there.
    pub fn bundle_age(&self, version: Version, stop: Stop) -> Result<Option<Duration>, ServerError> {
        let url = format!("{}/Client_Patch_File/{}", self.patches, manifest::bundle_name(version));
        Ok(self.net.tail(&url, 1, stop)?.file.age)
    }

    /// The full install, of which nothing but the list at its end is fetched.
    pub fn install(&self, stop: Stop) -> Result<Install, ServerError> {
        // The end of the file says how its list is packed, and is asked for first: that also
        // tells how long the file is, and which it is.
        let mut end = self.net.tail(&self.install, 1 << 10, stop)?;
        let mut reader = self.reader(&end.file);
        let mut fetch = |at: u64, len: u64| {
            let mut bytes = Vec::with_capacity(len as usize);
            reader.read(at, at + len, stop, &mut |part| {
                bytes.extend_from_slice(part);
                Ok(())
            })?;
            Ok::<_, ServerError>(bytes)
        };
        if end.file.len < full::START {
            return Err(full::unknown("too short"));
        }
        let start = fetch(0, full::START)?;
        let place = full::list_place(&start, end.file.len).map_err(full::unknown)?;
        let end_at = end.file.len - end.bytes.len() as u64;
        let bytes = if place.at >= end_at {
            end.bytes.split_off((place.at - end_at) as usize)[..place.size as usize].to_vec()
        } else {
            fetch(place.at, place.size)?
        };
        if !place.matches(&bytes) {
            return Err(full::unknown("its end is damaged"));
        }
        let packed = full::packed_list(&bytes, end.file.len).map_err(full::unknown)?;
        let list = packed.unpack(&fetch(packed.at, packed.packed)?).map_err(full::unknown)?;
        full::parse(end.file, &list).map_err(full::unknown)
    }

    /// Reads parts of a file of this server.
    pub fn reader(&self, file: &RemoteFile) -> Reader<'_> {
        Reader::new(&self.net, file.clone())
    }

    /// Whether a file of this server is still the one it was.
    pub fn is_same(&self, file: &RemoteFile, stop: Stop) -> Result<bool, ServerError> {
        self.net.is_same(file, stop)
    }
}

/// Reads the version out of the smallest of all bundles, the one with the mark in it.
fn read_mark(bytes: &[u8]) -> Result<Version, String> {
    let place = zip::find(bytes, bytes.len() as u64).map_err(|e| e.0)?;
    let directory = &bytes[place.at as usize..(place.at + place.len) as usize];
    let directory = zip::read(place, directory).map_err(|e| e.0)?;
    let [entry] = &directory.entries[..] else {
        return Err(format!("{} files instead of one", directory.entries.len()));
    };
    if entry.path.as_str() != "vsn.dat" || entry.size != 4 {
        return Err(format!("holds {} of {} bytes", entry.path, entry.size));
    }
    let mark = unpack(entry, &bytes[entry.at as usize..entry.end as usize])?;
    let mark = <[u8; 4]>::try_from(mark).map_err(|_| "not four bytes".to_owned())?;
    Version::from_mark(mark).ok_or_else(|| format!("{mark:02x?} is no version"))
}

/// Unpacks a small file of a bundle, all of which is in `bytes`.
fn unpack(entry: &Entry, bytes: &[u8]) -> Result<Vec<u8>, String> {
    let header = entry.check_header(bytes).map_err(|e| e.0)?.ok_or("cut off")?;
    let packed = &bytes[header..header + entry.packed as usize];
    let contents = match entry.method {
        Method::Stored => packed.to_vec(),
        Method::Deflated => {
            let mut contents = Vec::with_capacity(entry.size as usize);
            let mut inflate = flate2::Decompress::new(false);
            let status = inflate
                .decompress_vec(packed, &mut contents, flate2::FlushDecompress::Finish)
                .map_err(|e| e.to_string())?;
            if status != flate2::Status::StreamEnd || inflate.total_in() != entry.packed {
                return Err("its packed bytes do not end where they should".to_owned());
            }
            contents
        }
    };
    if contents.len() as u64 != entry.size || crc32fast::hash(&contents) != entry.crc {
        return Err("it is damaged".to_owned());
    }
    Ok(contents)
}

impl fmt::Debug for Server {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Server({})", self.patches)
    }
}

impl fmt::Display for BadAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} is not an address of a patch server", self.0)
    }
}

impl std::error::Error for BadAddress {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_is_asked_over_https_unless_it_is_on_this_pc() {
        for address in ["https://example.invalid", "http://127.0.0.1:8080/", "http://localhost:1", "http://127.0.0.1"] {
            assert!(Server::at(address).is_ok(), "{address} was refused");
        }
        for address in [
            "http://example.invalid",
            "http://127.0.0.1.example.invalid",
            "http://localhost.example.invalid:80",
            "http://example.invalid/127.0.0.1",
            "ftp://127.0.0.1",
            "127.0.0.1",
            "",
        ] {
            assert!(Server::at(address).is_err(), "{address} was taken");
        }
    }
}
