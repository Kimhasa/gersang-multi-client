//! Opening an address in the user's own browser, or a folder in the Explorer, and starting a
//! program that needs the rights of an administrator.
//!
//! The app runs with administrator rights, and what it opens itself would have them too. So
//! the desktop is asked to open it, the shell the user's own double clicks go to: what
//! answers then has the rights it always has, and none of this app's.

use std::fs::OpenOptions;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance, CoInitializeEx,
    CoUninitialize, IDispatch, IServiceProvider,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{
    IShellBrowser, IShellDispatch2, IShellFolderViewDual, IShellWindows, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC,
    SHELLEXECUTEINFOW, SID_STopLevelBrowser, SVGIO_BACKGROUND, SWC_DESKTOP, SWFO_NEEDDISPATCH, ShellExecuteExW,
    ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{BSTR, HSTRING, Interface, PCWSTR};

/// How long the desktop is given to take a request. It answers at once, unless it hangs.
const TAKES_AT_MOST: Duration = Duration::from_secs(5);

/// Has the desktop open `what`, an address of a web page or a folder. Where it cannot be
/// asked, an app without rights of its own opens it itself. The error is a line for the log
/// and names nothing of this PC.
pub fn open(what: &str) -> Result<(), String> {
    if let Some(list) = crate::given("GMC_OPENED") {
        // A test opens nothing on the screen of whoever is at this PC, and reads what it would.
        let list = OpenOptions::new().append(true).create(true).open(list);
        return list.and_then(|mut list| writeln!(list, "{what}")).map_err(|why| why.to_string());
    }
    let own = what.to_owned();
    let (says, said) = mpsc::channel();
    // On a thread that does nothing else: what Windows needs to know of a thread before it
    // can ask another program is said there and taken back, and one that hangs is left.
    std::thread::spawn(move || {
        // SAFETY: the thread is a fresh one, and nothing on it has been set up another way.
        let ready = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        let done = if ready.is_ok() {
            // Only the number of an error is kept: the error itself may hold on to something
            // that has to be let go before the thread is done with all this.
            let done = by_desktop(&own).map_err(|err| err.code().0 as u32);
            // SAFETY: it takes back the call above, once, with nothing left it was needed for.
            unsafe { CoUninitialize() };
            done
        } else {
            Err(ready.0 as u32)
        };
        let _ = says.send(done);
    });
    match said.recv_timeout(TAKES_AT_MOST) {
        Ok(Ok(())) => Ok(()),
        // It may still be at it, and would open the page a second time.
        Err(_) => Err("the desktop did not answer in time".into()),
        // What opens it would have the rights of this app, whatever the user has it opened by.
        Ok(Err(why)) if crate::rights::elevated() => Err(format!("not opened ({why:#010x})")),
        Ok(Err(why)) => by_ourselves(&HSTRING::from(what), "")
            .map_err(|then| format!("not opened ({why:#010x}, then {then:#010x})")),
    }
}

/// Starts `program` with `arguments`. It gets the rights of this app, and where it needs those
/// of an administrator and this app has none, Windows asks the user for them.
pub fn start(program: &Path, arguments: &str) -> Result<(), String> {
    const ERROR_ELEVATION_REQUIRED: i32 = 740;
    let mut own = Command::new(program);
    own.raw_arg(arguments).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    match own.spawn() {
        Ok(_) => Ok(()),
        // Only the shell asks the user. It goes by what they have set for programs, which must
        // have no say in what an app with rights starts.
        Err(why) if why.raw_os_error() == Some(ERROR_ELEVATION_REQUIRED) => {
            by_ourselves(&HSTRING::from(program), arguments).map_err(|why| format!("not started ({why:#010x})"))
        }
        Err(why) => Err(why.to_string()),
    }
}

/// The way there is the one Microsoft describes for a program with administrator rights that
/// is to open something without them: the shell keeps a list of its windows, the desktop is
/// one of them, and behind the desktop is an object that opens things as the desktop does.
fn by_desktop(what: &str) -> windows::core::Result<()> {
    // SAFETY: COM has been set up on this thread, and every interface is let go before that is
    // taken back.
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let mut handle = 0;
        let nowhere = VARIANT::default();
        let desktop = windows.FindWindowSW(&nowhere, &nowhere, SWC_DESKTOP, &mut handle, SWFO_NEEDDISPATCH)?;
        let browser: IShellBrowser = desktop.cast::<IServiceProvider>()?.QueryService(&SID_STopLevelBrowser)?;
        let background: IDispatch = browser.QueryActiveShellView()?.GetItemObject(SVGIO_BACKGROUND)?;
        let shell: IShellDispatch2 = background.cast::<IShellFolderViewDual>()?.Application()?.cast()?;
        shell.ShellExecute(&BSTR::from(what), &nowhere, &nowhere, &nowhere, &VARIANT::from(SW_SHOWNORMAL.0))
    }
}

fn by_ourselves(what: &HSTRING, arguments: &str) -> Result<(), u32> {
    let arguments = HSTRING::from(arguments);
    let mut asks = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        // It is done when this comes back, and not on a thread that would end with the app.
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpFile: PCWSTR(what.as_ptr()),
        lpParameters: PCWSTR(arguments.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: the texts end with a zero and outlive the call.
    unsafe { ShellExecuteExW(&mut asks) }.map_err(|why| why.code().0 as u32)
}
