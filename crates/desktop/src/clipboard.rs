//! The clipboard: putting a text on it that Windows is not to remember or send anywhere, and
//! reading what is on it.

use std::io;
use std::time::Duration;

use windows_sys::Win32::Foundation::{GlobalFree, HANDLE};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;

use crate::to_wide;

/// The clipboard, opened. One program at a time has it, and gives it back at once.
struct Opened;

impl Opened {
    fn now() -> io::Result<Opened> {
        // Another program may have it for a moment.
        for _ in 0..20 {
            // SAFETY: with no window it is opened for this thread.
            if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                return Ok(Opened);
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        Err(io::Error::last_os_error())
    }

    fn put(&self, format: u32, bytes: &[u8]) -> io::Result<()> {
        // SAFETY: the memory is as large as what is written to it. From the moment Windows
        // takes it, it is Windows' own, and until then it is freed here.
        unsafe {
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
            if memory.is_null() {
                return Err(io::Error::last_os_error());
            }
            let place = GlobalLock(memory);
            if place.is_null() {
                let why = io::Error::last_os_error();
                GlobalFree(memory);
                return Err(why);
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), place.cast::<u8>(), bytes.len());
            GlobalUnlock(memory);
            if SetClipboardData(format, memory as HANDLE).is_null() {
                let why = io::Error::last_os_error();
                GlobalFree(memory);
                return Err(why);
            }
        }
        Ok(())
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        // SAFETY: it was opened by this thread.
        unsafe { CloseClipboard() };
    }
}

/// Puts `text` on the clipboard. Windows is asked to leave it out of the history of the
/// clipboard, and not to take it to the user's other devices.
pub fn put_once(text: &str) -> io::Result<()> {
    let clipboard = Opened::now()?;
    // SAFETY: it is open, and by this thread.
    if unsafe { EmptyClipboard() } == 0 {
        return Err(io::Error::last_os_error());
    }
    let no = 0u32.to_ne_bytes();
    for format in
        ["ExcludeClipboardContentFromMonitorProcessing", "CanIncludeInClipboardHistory", "CanUploadToCloudClipboard"]
    {
        // SAFETY: the name ends with a zero.
        let number = unsafe { RegisterClipboardFormatW(to_wide(format).as_ptr()) };
        if number != 0 {
            clipboard.put(number, &no)?;
        }
    }
    let units: Vec<u8> = to_wide(text).iter().flat_map(|unit| unit.to_ne_bytes()).collect();
    clipboard.put(u32::from(CF_UNICODETEXT), &units)
}

/// The text on the clipboard. Empty where there is none.
pub fn text() -> String {
    let Ok(_clipboard) = Opened::now() else { return String::new() };
    // SAFETY: the memory belongs to the clipboard, which stays open while it is read, and no
    // more is read than it is large.
    unsafe {
        let memory = GetClipboardData(u32::from(CF_UNICODETEXT));
        if memory.is_null() {
            return String::new();
        }
        let place = GlobalLock(memory);
        if place.is_null() {
            return String::new();
        }
        let units = std::slice::from_raw_parts(place.cast::<u16>(), GlobalSize(memory) / 2);
        let end = units.iter().position(|unit| *unit == 0).unwrap_or(units.len());
        let text = String::from_utf16_lossy(&units[..end]);
        GlobalUnlock(memory);
        text
    }
}
