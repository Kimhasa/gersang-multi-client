//! The programs that are running, by the file each was started from. Windows is asked for its
//! own list and for the names in it: no process is opened for this, and the game's guard has
//! nothing to object to.

use std::ffi::{OsString, c_void};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE, UNICODE_STRING};
use windows_sys::Win32::Storage::FileSystem::{GetLogicalDrives, QueryDosDeviceW};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};

use crate::to_wide;

/// A program that is running.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub pid: u32,
    /// The file it was started from.
    pub path: PathBuf,
}

/// Every running program whose file is called one of `names`, whatever the case. One whose
/// file Windows does not name is left out.
pub fn called(names: &[&str]) -> Vec<Program> {
    let wanted = |name: &str| names.iter().any(|wanted| wanted.eq_ignore_ascii_case(name));
    files_of(listed().into_iter().filter(|(name, _)| wanted(name)).collect())
        .into_iter()
        .filter_map(|(_, program)| program)
        .collect()
}

/// Every running program by the name of its file, but this one. `None` where Windows does not
/// say which file that is.
pub fn all() -> Vec<(String, Option<Program>)> {
    files_of(listed().into_iter().filter(|(_, pid)| *pid != std::process::id()).collect())
}

fn files_of(programs: Vec<(String, u32)>) -> Vec<(String, Option<Program>)> {
    if programs.is_empty() {
        return Vec::new();
    }
    let drives = Drives::now();
    let file = |pid| device_path(pid).and_then(|path| drives.path(&path));
    programs.into_iter().map(|(name, pid)| (name, file(pid).map(|path| Program { pid, path }))).collect()
}

/// The names and the numbers of the running programs.
fn listed() -> Vec<(String, u32)> {
    let mut found = Vec::new();
    // SAFETY: the list is a snapshot of Windows' own, closed below on every way out.
    let list = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if list == INVALID_HANDLE_VALUE {
        return found;
    }
    let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    // SAFETY: the entry says how large it is, and Windows writes no more than that.
    let mut more = unsafe { Process32FirstW(list, &mut entry) };
    while more != 0 {
        let end = entry.szExeFile.iter().position(|unit| *unit == 0).unwrap_or(entry.szExeFile.len());
        found.push((String::from_utf16_lossy(&entry.szExeFile[..end]), entry.th32ProcessID));
        // SAFETY: as above.
        more = unsafe { Process32NextW(list, &mut entry) };
    }
    // SAFETY: the handle is the one made above and is not used again.
    unsafe { CloseHandle(list) };
    found
}

/// What `NtQuerySystemInformation` is asked with for the file of one process.
#[repr(C)]
struct ProcessIdInformation {
    pid: *mut c_void,
    image: UNICODE_STRING,
}

/// The number of that question. Windows' own Task Manager asks it: it names the file of any
/// process, guarded ones too, without opening it.
const SYSTEM_PROCESS_ID_INFORMATION: i32 = 88;

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQuerySystemInformation(class: i32, information: *mut c_void, length: u32, written: *mut u32) -> i32;
}

/// The file the process `pid` was started from, as the kernel names it:
/// `\Device\HarddiskVolume3\…`.
fn device_path(pid: u32) -> Option<String> {
    let mut name = vec![0u16; 1024];
    loop {
        let bytes = u16::try_from(name.len() * 2).ok()?;
        let mut asked = ProcessIdInformation {
            pid: pid as usize as *mut c_void,
            image: UNICODE_STRING { Length: 0, MaximumLength: bytes, Buffer: name.as_mut_ptr() },
        };
        // SAFETY: the buffer named in the question is as long as it says and outlives the call.
        let status = unsafe {
            NtQuerySystemInformation(
                SYSTEM_PROCESS_ID_INFORMATION,
                (&raw mut asked).cast(),
                size_of::<ProcessIdInformation>() as u32,
                std::ptr::null_mut(),
            )
        };
        /// The buffer was too small.
        const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;
        if status == STATUS_INFO_LENGTH_MISMATCH && name.len() < 16 * 1024 {
            name.resize(name.len() * 4, 0);
            continue;
        }
        let length = usize::from(asked.image.Length) / 2;
        return (status >= 0 && length > 0).then(|| String::from_utf16_lossy(&name[..length.min(name.len())]));
    }
}

/// The drive letters of this PC and what the kernel calls the volume behind each.
struct Drives(Vec<(char, String)>);

impl Drives {
    fn now() -> Drives {
        // SAFETY: the call takes nothing.
        let letters = unsafe { GetLogicalDrives() };
        let volumes = (0..26u8).filter(|bit| letters & (1 << bit) != 0).filter_map(|bit| {
            let letter = char::from(b'A' + bit);
            let mut target = [0u16; 512];
            let name = to_wide(format!("{letter}:"));
            // SAFETY: the name ends with a zero, and the call is told how long the buffer is.
            let written = unsafe { QueryDosDeviceW(name.as_ptr(), target.as_mut_ptr(), target.len() as u32) };
            // The first of the names is the one in use. The others are older ones.
            let end = target.iter().position(|unit| *unit == 0)?;
            (written > 0 && end > 0).then(|| (letter, String::from_utf16_lossy(&target[..end])))
        });
        Drives(volumes.collect())
    }

    /// `device`, a path as the kernel names it, as the user knows it: `D:\Gersang\Gersang.exe`.
    fn path(&self, device: &str) -> Option<PathBuf> {
        self.0.iter().find_map(|(letter, volume)| {
            let rest = device.get(volume.len()..).filter(|rest| rest.starts_with('\\'))?;
            device[..volume.len()].eq_ignore_ascii_case(volume).then(|| {
                let units: Vec<u16> = format!("{letter}:{rest}").encode_utf16().collect();
                PathBuf::from(OsString::from_wide(&units))
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_very_test_is_found_by_its_file() {
        let file = std::env::current_exe().unwrap();
        let name = file.file_name().unwrap().to_string_lossy().to_string();
        let found = called(&[&name.to_uppercase()]);
        let own = found.iter().find(|program| program.pid == std::process::id()).expect("this test is running");
        assert_eq!(own.path.to_string_lossy().to_lowercase(), file.to_string_lossy().to_lowercase());
    }

    #[test]
    fn nearly_every_program_has_a_file_that_is_known() {
        let all = all();
        let known = all.iter().filter(|(_, program)| program.is_some()).count();
        assert!(all.len() > 20 && known * 10 > all.len() * 9, "{known} of {}", all.len());
    }

    #[test]
    fn a_name_nothing_runs_by_finds_nothing() {
        assert!(called(&["no-such-program-7c1e.exe"]).is_empty());
    }

    #[test]
    fn a_volume_is_not_taken_for_one_whose_name_begins_the_same() {
        let drives = Drives(vec![('C', r"\Device\HarddiskVolume1".into()), ('D', r"\Device\HarddiskVolume12".into())]);
        assert_eq!(
            drives.path(r"\Device\HarddiskVolume12\Gersang\Gersang.exe").unwrap(),
            PathBuf::from(r"D:\Gersang\Gersang.exe")
        );
        assert_eq!(drives.path(r"\Device\HarddiskVolume1\a.exe").unwrap(), PathBuf::from(r"C:\a.exe"));
        assert_eq!(drives.path(r"\Device\Mup\server\share\a.exe"), None);
    }
}
