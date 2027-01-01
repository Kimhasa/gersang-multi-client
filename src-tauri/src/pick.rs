//! The dialog of Windows a folder is picked in. It is asked for directly: the plugin of Tauri for
//! this also takes the place of `alert` and `confirm` in every page.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, IShellItem,
    SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
};
use windows::core::{HSTRING, Result};

/// Has the user pick a folder, beginning at `from`. `None` if they pick none. This is as long as
/// they take, and is for a thread of its own.
pub fn folder(owner: Option<HWND>, title: &str, from: Option<&Path>) -> Option<PathBuf> {
    // SAFETY: COM is there for this thread as long as the dialog is.
    unsafe {
        if CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).is_err() {
            return None;
        }
        let picked = pick(owner, title, from);
        CoUninitialize();
        // An error is what a dialog that was closed answers with as well.
        picked.ok()
    }
}

unsafe fn pick(owner: Option<HWND>, title: &str, from: Option<&Path>) -> Result<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR)?;
        dialog.SetTitle(&HSTRING::from(title))?;
        if let Some(from) = from
            && let Ok(from) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(from), None)
        {
            dialog.SetFolder(&from)?;
        }
        dialog.Show(owner)?;
        let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = name.to_hstring();
        CoTaskMemFree(Some(name.0.cast()));
        Ok(PathBuf::from(path.to_os_string()))
    }
}
