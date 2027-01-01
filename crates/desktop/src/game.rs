//! What the game's own programs go by on this PC: where the game is said to be, the official
//! starter that takes a login over from the homepage, and the port the two talk over.

use std::io;
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID,
    TCP_TABLE_OWNER_PID_LISTENER,
};
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE};

/// Where the official programs keep where the game is.
const PLACE: &str = r"SOFTWARE\JOYON\Gersang\Korean";
/// The value with the folder of the game on the live server.
const FOLDER: &str = "InstallPath";
/// Where the installer of the starter writes down where it is, for every user of this PC. Only
/// an administrator can have written there, and the starter is given the rights of one.
const STARTER: [&str; 2] = [
    r"SOFTWARE\Classes\Gersang\shell\open\command",
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\GersangGameStarter.exe",
];
/// The port of this PC the homepage hands the login over to the starter on.
pub const PORT: u16 = 1818;

/// Where the folder of the game is written down.
fn place() -> String {
    crate::given("GMC_PLACE").unwrap_or_else(|| PLACE.into())
}

/// The folder the official programs start the game from, if they know of one.
pub fn folder() -> Option<PathBuf> {
    let place = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(place(), KEY_QUERY_VALUE).ok()?;
    let folder: String = place.get_value(FOLDER).ok()?;
    let folder = folder.trim().trim_end_matches(['\\', '/']);
    (!folder.is_empty()).then(|| PathBuf::from(folder))
}

/// Has the official programs start the game from `folder` from now on.
pub fn set_folder(folder: &Path) -> io::Result<()> {
    let (place, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey_with_flags(place(), KEY_SET_VALUE)?;
    place.set_value(FOLDER, &folder.to_string_lossy().as_ref())
}

/// The official starter, where it is installed.
pub fn starter() -> Option<PathBuf> {
    if let Some(starter) = crate::given("GMC_STARTER") {
        return Some(PathBuf::from(starter)).filter(|program| program.is_file());
    }
    STARTER.into_iter().find_map(|place| {
        let place = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(place, KEY_QUERY_VALUE).ok()?;
        let command: String = place.get_value("").ok()?;
        program_in(&command).filter(|program| program.is_file())
    })
}

/// The program a command begins with: `"C:\A folder\Starter.exe" "%1"`.
fn program_in(command: &str) -> Option<PathBuf> {
    let command = command.trim();
    let program = match command.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?,
        // Without quotes the program ends where its name does: a folder may have spaces.
        None => match command.to_ascii_lowercase().find(".exe") {
            Some(end) => &command[..end + 4],
            None => command,
        },
    };
    let program = program.trim();
    (!program.is_empty()).then(|| PathBuf::from(program))
}

/// Starts the starter as the homepage does: with nothing told to it. It waits for the
/// homepage by itself, and is gone once it has started the game.
pub fn start(starter: &Path) -> io::Result<Child> {
    let mut command = Command::new(starter);
    if let Some(folder) = starter.parent() {
        command.current_dir(folder);
    }
    command.spawn()
}

/// How the port of the starter stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Port {
    Free,
    /// The program with this number listens on it.
    Taken(u32),
    /// Nobody listens on it, and Windows gives it to nobody: Hyper-V and what builds on it
    /// have ranges of ports put aside for them.
    PutAside,
}

/// Asks how the port of the starter stands. It is tried out for that, so this is not for the
/// time in which the starter may be about to take it: see [`listener`].
pub fn port() -> Port {
    if let Some(pid) = listener() {
        return Port::Taken(pid);
    }
    match TcpListener::bind((Ipv4Addr::LOCALHOST, PORT)) {
        Ok(_) => Port::Free,
        // Somebody took it in this very moment.
        Err(_) => listener().map_or(Port::PutAside, Port::Taken),
    }
}

/// The number of the program that listens on the port of the starter. Windows is asked for
/// its own list: the port itself is not touched.
pub fn listener() -> Option<u32> {
    let port = u32::from(PORT.to_be());
    let four = table(AF_INET.into(), |bytes| {
        // SAFETY: Windows wrote the table, which begins with how many rows there are, and the
        // buffer has room for all of them and is aligned as they are.
        let rows = unsafe {
            let table = bytes.cast::<MIB_TCPTABLE_OWNER_PID>();
            std::slice::from_raw_parts(
                (&raw const (*table).table).cast::<MIB_TCPROW_OWNER_PID>(),
                (*table).dwNumEntries as usize,
            )
        };
        rows.iter().find(|row| row.dwLocalPort == port).map(|row| row.dwOwningPid)
    });
    four.or_else(|| {
        table(AF_INET6.into(), |bytes| {
            // SAFETY: as above.
            let rows = unsafe {
                let table = bytes.cast::<MIB_TCP6TABLE_OWNER_PID>();
                std::slice::from_raw_parts(
                    (&raw const (*table).table).cast::<MIB_TCP6ROW_OWNER_PID>(),
                    (*table).dwNumEntries as usize,
                )
            };
            rows.iter().find(|row| row.dwLocalPort == port).map(|row| row.dwOwningPid)
        })
    })
}

/// Has `read` look at the list of who listens on which port, for one kind of address.
fn table<T>(family: u32, read: impl Fn(*const u32) -> Option<T>) -> Option<T> {
    let mut bytes = 16 * 1024u32;
    for _ in 0..4 {
        let mut buffer = vec![0u32; bytes as usize / 4 + 1];
        // SAFETY: Windows is told how large the buffer is, and writes no more.
        let status = unsafe {
            GetExtendedTcpTable(buffer.as_mut_ptr().cast(), &mut bytes, 0, family, TCP_TABLE_OWNER_PID_LISTENER, 0)
        };
        const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
        match status {
            0 => return read(buffer.as_ptr()),
            // It has grown since it was asked how large it is. Now it says so.
            ERROR_INSUFFICIENT_BUFFER => bytes += 4096,
            _ => return None,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_has_the_port_is_known() {
        // The starter may be at work on this very PC: nothing is taken from it then.
        let Ok(own) = TcpListener::bind((Ipv4Addr::LOCALHOST, PORT)) else { return };
        assert_eq!(listener(), Some(std::process::id()));
        assert_eq!(port(), Port::Taken(std::process::id()));
        drop(own);
        assert_eq!((listener(), port()), (None, Port::Free));
        let Ok(own) = TcpListener::bind((std::net::Ipv6Addr::LOCALHOST, PORT)) else { return };
        assert_eq!(listener(), Some(std::process::id()));
        drop(own);
    }

    #[test]
    fn the_program_is_found_in_its_command() {
        let read = |text| program_in(text).map(|path| path.to_string_lossy().to_string());
        assert_eq!(read(r#""C:\AK Interactive\Starter.exe" "%1""#).unwrap(), r"C:\AK Interactive\Starter.exe");
        assert_eq!(read(r"C:\AK Interactive\Starter.exe %1").unwrap(), r"C:\AK Interactive\Starter.exe");
        assert_eq!(read(r"C:\Starter.EXE").unwrap(), r"C:\Starter.EXE");
        assert_eq!(read(r#""C:\Starter.exe""#).unwrap(), r"C:\Starter.exe");
        assert_eq!(read(""), None);
        assert_eq!(read(r#""""#), None);
    }
}
