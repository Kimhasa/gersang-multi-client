//! Which programs run, and from where.

use std::path::PathBuf;

/// The programs that run now, as far as a folder of the game can matter to them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Running {
    /// Where the executables of the running programs are.
    pub programs: Vec<PathBuf>,
    /// The names of the programs that Windows does not say this of: they are guarded, or run
    /// by someone else. One of the game's programs among them could be any client's.
    pub hidden: Vec<String>,
}

/// Lists the programs that run now, without this one.
///
/// Nothing is asked of a program beyond where its executable is, and the right that takes
/// (`PROCESS_QUERY_LIMITED_INFORMATION`) lets nobody read or change anything inside the
/// program. The game runs under a guard against cheating, and an app that patches it has no
/// business asking for more.
#[cfg(windows)]
pub fn running() -> Running {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };

    let mut found = Running::default();
    // SAFETY: the call takes no pointers. The handle it returns is closed below.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return found;
    }
    // The longest path Windows hands out has 32,767 units.
    let mut path = vec![0u16; 32_768];
    let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    // SAFETY: `snapshot` is an open snapshot of the process list, and `entry` says its own
    // size, as both calls on it require.
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
    while more {
        if entry.th32ProcessID != std::process::id() {
            match executable_of(entry.th32ProcessID, &mut path) {
                Some(program) => found.programs.push(program),
                None => {
                    let len = entry.szExeFile.iter().position(|unit| *unit == 0).unwrap_or(entry.szExeFile.len());
                    found.hidden.push(String::from_utf16_lossy(&entry.szExeFile[..len]));
                }
            }
        }
        // SAFETY: as for the first entry.
        more = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
    }
    // SAFETY: the snapshot is open and is not used after this.
    unsafe { CloseHandle(snapshot) };
    found
}

#[cfg(not(windows))]
pub fn running() -> Running {
    Running::default()
}

/// Where the executable of the process numbered `id` is. `buffer` is room for the answer.
#[cfg(windows)]
fn executable_of(id: u32, buffer: &mut [u16]) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };

    // SAFETY: the call takes no pointers. A handle it returns is closed below.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id) };
    if process.is_null() {
        return None;
    }
    let mut len = buffer.len() as u32;
    // SAFETY: `process` is open, `buffer` has room for `len` units, and the call writes to
    // `len` how many of them it filled in.
    let found = unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, buffer.as_mut_ptr(), &mut len) } != 0;
    // SAFETY: the process handle is open and is not used after this.
    unsafe { CloseHandle(process) };
    let path = buffer.get(..len as usize).filter(|path| found && !path.is_empty())?;
    Some(PathBuf::from(std::ffi::OsString::from_wide(path)))
}
