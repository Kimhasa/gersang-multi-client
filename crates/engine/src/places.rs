//! The folders of Windows, of the user and of the app itself. None of them is ever made a
//! client's, and nothing that is one of them or holds one is ever deleted.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_LocalAppData, FOLDERID_Music, FOLDERID_Pictures,
    FOLDERID_Profile, FOLDERID_ProgramData, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86, FOLDERID_Public,
    FOLDERID_PublicDesktop, FOLDERID_RoamingAppData, FOLDERID_SavedGames, FOLDERID_Videos, FOLDERID_Windows,
    KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath,
};
use windows_sys::core::GUID;

use crate::disk::{Id, ids_above};

const KNOWN: [GUID; 15] = [
    FOLDERID_Profile,
    FOLDERID_Desktop,
    FOLDERID_Documents,
    FOLDERID_Downloads,
    FOLDERID_Music,
    FOLDERID_Pictures,
    FOLDERID_Videos,
    FOLDERID_SavedGames,
    FOLDERID_Public,
    FOLDERID_PublicDesktop,
    FOLDERID_ProgramData,
    FOLDERID_ProgramFiles,
    FOLDERID_ProgramFilesX86,
    FOLDERID_LocalAppData,
    FOLDERID_RoamingAppData,
];

/// Whether `dir` is one of those folders or holds one, or lies in that of Windows or of the
/// app. It is looked at as what it is, whatever its path says.
pub fn is_reserved(dir: &Path) -> bool {
    let windows = where_is(&FOLDERID_Windows);
    let app = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf));
    let closed: Vec<PathBuf> = windows.into_iter().chain(app).collect();
    // The user may have moved the others anywhere, a cloud's folder most often.
    let clouds = ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"].into_iter().filter_map(std::env::var_os);
    let open = KNOWN.iter().filter_map(where_is).chain(clouds.map(PathBuf::from));

    let own = Id::of(dir).ok();
    let holds = |folder: &PathBuf| own.is_some_and(|own| ids_above(folder).is_ok_and(|above| above.contains(&own)));
    let above = ids_above(dir).unwrap_or_default();
    let lies_in = |folder: &PathBuf| Id::of(folder).is_ok_and(|id| above.contains(&id));
    closed.iter().any(|folder| holds(folder) || lies_in(folder))
        || open.filter(|folder| folder.is_dir()).any(|folder| holds(&folder))
}

fn where_is(folder: &GUID) -> Option<PathBuf> {
    let mut text = null_mut();
    // SAFETY: the call fills `text` with a string that ends with a zero, or leaves it null.
    // Nothing is looked for on the disk or on the network by it.
    let found = unsafe { SHGetKnownFolderPath(folder, KF_FLAG_DONT_VERIFY as u32, null_mut(), &mut text) };
    let path = (found >= 0 && !text.is_null()).then(|| {
        // SAFETY: as above. The string is read up to its zero and no further.
        let units = unsafe {
            let len = (0..).take_while(|at| *text.add(*at) != 0).count();
            std::slice::from_raw_parts(text, len)
        };
        PathBuf::from(OsString::from_wide(units))
    });
    // SAFETY: it is this side's to give back, also where it is null or the call has failed.
    unsafe { CoTaskMemFree(text.cast()) };
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_of_windows_and_of_the_user_are_known() {
        let desktop = where_is(&FOLDERID_Desktop).unwrap();
        let windows = where_is(&FOLDERID_Windows).unwrap();
        for folder in [&desktop, &windows, &windows.join("System32"), &where_is(&FOLDERID_ProgramFiles).unwrap()] {
            assert!(is_reserved(folder), "{folder:?}");
        }
        assert!(desktop.ancestors().skip(1).all(is_reserved) && windows.ancestors().all(is_reserved));
        let app = std::env::current_exe().unwrap();
        assert!(is_reserved(app.parent().unwrap()) && is_reserved(app.parent().unwrap().parent().unwrap()));
        // One in the user's own folder is as good as anywhere else.
        assert!(!is_reserved(tempfile::tempdir().unwrap().path()));
        assert!(!is_reserved(&desktop.join("not there")));
    }
}
