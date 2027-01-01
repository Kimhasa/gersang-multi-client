//! The browser of an account: a WebView2 with a profile of its own, in the window of the
//! homepage. Every account has one, so that all of them stay logged in side by side.
//!
//! It is made with WebView2 itself and not with Tauri, which puts scripts of its own into every
//! page. What is in here is the game's homepage as any browser shows it, and there is no way
//! from it to the app.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::{Url, WebviewWindow};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_KEY_EVENT_KIND, COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL, COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC,
    COREWEBVIEW2_PERMISSION_KIND, COREWEBVIEW2_PERMISSION_KIND_UNKNOWN_PERMISSION, COREWEBVIEW2_PERMISSION_STATE_ALLOW,
    COREWEBVIEW2_PERMISSION_STATE_DENY, COREWEBVIEW2_PROCESS_FAILED_KIND,
    COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED, COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE, COREWEBVIEW2_SCRIPT_DIALOG_KIND,
    COREWEBVIEW2_SCRIPT_DIALOG_KIND_ALERT, COREWEBVIEW2_SCRIPT_DIALOG_KIND_BEFOREUNLOAD,
    COREWEBVIEW2_SCRIPT_DIALOG_KIND_PROMPT, COREWEBVIEW2_WEB_ERROR_STATUS,
    COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED, COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED, ICoreWebView2,
    ICoreWebView2_3, ICoreWebView2_4, ICoreWebView2_13, ICoreWebView2_19, ICoreWebView2Controller,
    ICoreWebView2Deferral, ICoreWebView2Environment, ICoreWebView2Environment10, ICoreWebView2Profile8,
    ICoreWebView2ScriptDialogOpeningEventArgs, ICoreWebView2Settings4,
};
use webview2_com::{
    AcceleratorKeyPressedEventHandler, CreateCoreWebView2ControllerCompletedHandler, DownloadStartingEventHandler,
    ExecuteScriptCompletedHandler, HistoryChangedEventHandler, NavigationCompletedEventHandler,
    NavigationStartingEventHandler, NewWindowRequestedEventHandler, PermissionRequestedEventHandler,
    ProcessFailedEventHandler, ScriptDialogOpeningEventHandler, TrySuspendCompletedHandler, take_pwstr,
};
use windows::Win32::Foundation::{E_POINTER, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetFocus, VIRTUAL_KEY, VK_BROWSER_BACK, VK_BROWSER_FORWARD, VK_BROWSER_HOME, VK_BROWSER_REFRESH,
    VK_BROWSER_STOP, VK_CONTROL, VK_ESCAPE, VK_F5, VK_HOME, VK_LEFT, VK_MENU, VK_R, VK_RIGHT, VK_SHIFT, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GW_CHILD, GetWindow, HWND_TOP, IDOK, MB_ICONINFORMATION,
    MB_ICONQUESTION, MB_OK, MB_OKCANCEL, MessageBoxW, RegisterClassW, SW_HIDE, SWP_NOACTIVATE, SWP_SHOWWINDOW,
    SetWindowPos, ShowWindow, WINDOW_EX_STYLE, WM_SETFOCUS, WNDCLASSW, WS_CHILD, WS_CLIPCHILDREN,
};
use windows::core::{BOOL, Error, HSTRING, Interface, PCWSTR, PWSTR, Result, w};

use crate::app::held;

/// What Edge is started with, for the windows of the app as well: all of them share it. The
/// pages of the homepage name who is logged in, and are not to lie about on the disk. The rest
/// is what wry gives it by itself.
pub const STARTED_WITH: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --disk-cache-size=1";

/// Two that ask for the same page within this are the two clicks of a double one.
const DOUBLE: Duration = Duration::from_secs(1);
/// How long a browser may take to be made. The first of them starts Edge.
const PATIENCE: Duration = Duration::from_secs(30);
/// How long a script may take to answer. One in a page that hangs never does.
const SCRIPT: Duration = Duration::from_secs(8);
/// How long after a page was cut off another one may be asked for in its place.
const FOLLOWS: Duration = Duration::from_millis(500);
/// Where a browser is that is at work and not to be seen, and how large it is there.
const ASIDE: (i32, i32, i32, i32) = (-20_000, 0, 1280, 900);

/// What a browser tells of itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Heard {
    Begins,
    /// A page is there, or could not be had.
    Loaded {
        there: bool,
    },
    /// It shows another address.
    Moved {
        address: String,
        back: bool,
    },
    /// The page has said something in a box of its own.
    Said(String),
    /// The page asks for the official starter, as it does when its button for starting the game
    /// is pressed.
    Starts,
    /// It has stopped by itself, and shows nothing any more.
    Lost,
    /// The user wants the tab after it, or the one `before`.
    Beside {
        before: bool,
    },
}

/// Who answers a box of a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    /// The app does, with OK.
    Yes,
    User,
    /// The user does, once the browser is shown. The page waits until then.
    Later,
}

/// What the addresses begin with that the homepage has the official starter started by.
const STARTER: &str = "gersang";

/// Where the homepage is.
pub fn homepage() -> &'static str {
    static PLACE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    PLACE.get_or_init(|| gmc_desktop::given("GMC_HOMEPAGE").unwrap_or_else(|| "https://www.gersang.co.kr".into()))
}

/// Whether `url` has the name of the homepage, or one of its others.
fn has_our_name(url: &Url) -> bool {
    url.host_str().is_some_and(|host| host == "gersang.co.kr" || host.ends_with(".gersang.co.kr"))
}

/// Whether `url` is a page of the homepage.
pub fn is_ours(url: &Url) -> bool {
    url.scheme() == "https" && has_our_name(url) || url.origin().ascii_serialization() == homepage()
}

/// The page that is meant by an address from before the homepage had https. It has a few of
/// them left itself, and leads from all of them to its first page.
pub fn renewed(url: &Url) -> Option<Url> {
    if url.scheme() != "http" || url.port().is_some() || !has_our_name(url) {
        return None;
    }
    let mut url = url.clone();
    url.set_scheme("https").ok()?;
    Some(url)
}

/// The pages of others that the homepage logs people in with.
fn logs_in(url: &Url) -> bool {
    const HOSTS: [&str; 4] = ["naver.com", "kakao.com", "google.com", "kakaocdn.net"];
    url.scheme() == "https"
        && url
            .host_str()
            .is_some_and(|host| HOSTS.iter().any(|known| host == *known || host.ends_with(&format!(".{known}"))))
}

/// Opens a page in the user's own browser. That may take a moment, and is not waited for. The
/// same page asked for again at once is the second click of a double one.
pub fn outside(url: &Url) {
    static LAST: Mutex<Option<(Url, Instant)>> = Mutex::new(None);
    let last = held(&LAST).replace((url.clone(), Instant::now()));
    if last.is_some_and(|(last, at)| last == *url && at.elapsed() < DOUBLE) {
        return;
    }
    if matches!(url.scheme(), "http" | "https") {
        let url = url.to_string();
        std::thread::spawn(move || {
            if let Err(why) = gmc_desktop::shell::open(&url) {
                crate::log::line(&format!("a page was not opened in the user's browser: {why}"));
            }
        });
    }
}

/// A browser, by its number. What is asked of it is done on the thread of the windows, soon,
/// and in the order it was asked. One that has been closed does nothing any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Browser(u32);

/// What there is of a browser. All of it belongs to the thread of the windows.
#[derive(Clone)]
struct Own {
    /// Our window around it, which gives it its place.
    frame: HWND,
    controller: ICoreWebView2Controller,
    core: ICoreWebView2,
    private: bool,
}

thread_local! {
    static OPEN: RefCell<BTreeMap<u32, Own>> = const { RefCell::new(BTreeMap::new()) };
    /// The boxes that wait until their browsers are shown.
    static KEPT: RefCell<BTreeMap<u32, Asks>> = const { RefCell::new(BTreeMap::new()) };
}

type Hear = dyn Fn(Heard) + Send + Sync;
type Replies = dyn Fn() -> Reply + Send + Sync;

/// Makes the browser of an account in `window`, with nothing in it and not to be seen yet.
/// `profile` is what keeps its login apart from the others, and a `private` one writes nothing
/// to the disk. `replies` says who answers the boxes of its page, and `hear` is told what goes on
/// in it, on the thread of the windows: what takes long goes elsewhere. This waits until the
/// browser is there, and is not for that thread.
pub fn make(
    window: &WebviewWindow,
    profile: &str,
    private: bool,
    replies: impl Fn() -> Reply + Send + Sync + 'static,
    hear: impl Fn(Heard) + Send + Sync + 'static,
) -> std::result::Result<Browser, String> {
    static NUMBER: AtomicU32 = AtomicU32::new(1);
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let owner = Owner(window.hwnd().map_err(|why| why.to_string())?);
    let (done, made) = channel();
    let (profile, failed) = (HSTRING::from(profile), done.clone());
    let (hear, replies): (Arc<Hear>, Arc<Replies>) = (Arc::new(hear), Arc::new(replies));
    window
        .with_webview(move |platform| {
            let ready = move |own: Result<Own>| {
                let own = own.map(|own| OPEN.with_borrow_mut(|open| _ = open.insert(number, own)));
                // Nobody waits any more for one that comes too late.
                if done.send(own).is_err() {
                    Browser(number).close();
                }
            };
            // The other browsers of the app run in the same Edge, which this one joins.
            // SAFETY: this runs on the thread of the windows.
            let begun =
                unsafe { begin(&platform.environment(), number, owner, &profile, private, hear, replies, ready) };
            if let Err(why) = begun {
                let _ = failed.send(Err(why));
            }
        })
        .map_err(|why| why.to_string())?;
    match made.recv_timeout(PATIENCE) {
        Ok(Ok(())) => Ok(Browser(number)),
        Ok(Err(why)) => Err(why.to_string()),
        Err(_) => Err("it was not there in time".into()),
    }
}

/// The window a browser is in, and the boxes of its page belong to.
#[derive(Clone, Copy)]
struct Owner(HWND);
// SAFETY: a handle is a number, and Windows takes it from any thread.
unsafe impl Send for Owner {}

/// Has a browser made. `ready` is told once it is.
///
/// # Safety
/// This and all that follows is for the thread of the windows.
#[allow(clippy::too_many_arguments)]
unsafe fn begin(
    environment: &ICoreWebView2Environment,
    number: u32,
    owner: Owner,
    profile: &HSTRING,
    private: bool,
    hear: Arc<Hear>,
    replies: Arc<Replies>,
    ready: impl FnOnce(Result<Own>) + 'static,
) -> Result<()> {
    unsafe {
        let environment = environment.cast::<ICoreWebView2Environment10>()?;
        let options = environment.CreateCoreWebView2ControllerOptions()?;
        options.SetProfileName(profile)?;
        options.SetIsInPrivateModeEnabled(private)?;
        let frame = frame(owner)?;
        let made = move |result: Result<()>, controller: Option<ICoreWebView2Controller>| {
            let own = result.and_then(|()| {
                let controller = controller.ok_or(Error::from(E_POINTER))?;
                let core = controller.CoreWebView2()?;
                controller.SetIsVisible(false)?;
                take_keys(&controller, hear.clone(), replies.clone())?;
                attach(&core, number, owner, &hear, replies)?;
                Ok(Own { frame, controller, core, private })
            });
            if own.is_err() {
                let _ = DestroyWindow(frame);
            }
            ready(own);
            Ok(())
        };
        let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(made));
        environment.CreateCoreWebView2ControllerWithOptions(frame, &options, &handler)
    }
}

/// Makes the window around a browser, hidden.
unsafe fn frame(owner: Owner) -> Result<HWND> {
    unsafe extern "system" fn hears(window: HWND, message: u32, one: WPARAM, two: LPARAM) -> LRESULT {
        unsafe {
            // What is typed is for the page in it.
            if message == WM_SETFOCUS
                && let Ok(page) = GetWindow(window, GW_CHILD)
            {
                let _ = SetFocus(Some(page));
            }
            DefWindowProcW(window, message, one, two)
        }
    }
    let name = w!("GersangMultiClientBrowser");
    unsafe {
        let program = GetModuleHandleW(PCWSTR::null())?.into();
        // It is registered with the first of them. For the others this does nothing.
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(hears),
            hInstance: program,
            lpszClassName: name,
            ..Default::default()
        });
        let style = WS_CHILD | WS_CLIPCHILDREN;
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            name,
            PCWSTR::null(),
            style,
            0,
            0,
            1,
            1,
            Some(owner.0),
            None,
            Some(program),
            None,
        )
    }
}

fn is_down(key: VIRTUAL_KEY) -> bool {
    // SAFETY: this only reads.
    unsafe { GetKeyState(key.0.into()) < 0 }
}

/// Whether `key` leaves the page, or stops or loads it, with what is held down beside it.
fn leaves(key: VIRTUAL_KEY) -> bool {
    match key {
        VK_F5 | VK_ESCAPE | VK_BROWSER_BACK | VK_BROWSER_FORWARD | VK_BROWSER_HOME | VK_BROWSER_REFRESH
        | VK_BROWSER_STOP => true,
        VK_LEFT | VK_RIGHT | VK_HOME => is_down(VK_MENU),
        VK_R => is_down(VK_CONTROL),
        _ => false,
    }
}

/// Has the keys that leave a page do nothing while the app is at something on it. Those that go
/// from tab to tab in every browser go from account to account.
unsafe fn take_keys(controller: &ICoreWebView2Controller, hear: Arc<Hear>, replies: Arc<Replies>) -> Result<()> {
    let handler = AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let (mut key, mut kind) = (0, COREWEBVIEW2_KEY_EVENT_KIND::default());
        unsafe {
            args.VirtualKey(&mut key)?;
            args.KeyEventKind(&mut kind)?;
        }
        let key = VIRTUAL_KEY(key as u16);
        let turns = key == VK_TAB && is_down(VK_CONTROL);
        if turns && kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN {
            hear(Heard::Beside { before: is_down(VK_SHIFT) });
        }
        if turns || leaves(key) && replies() == Reply::Yes {
            unsafe { args.SetHandled(true)? };
        }
        Ok(())
    }));
    unsafe { controller.add_AcceleratorKeyPressed(&handler, &mut 0) }
}

/// Has the browser do as the app wants, and everything that happens in it told to `hear`.
unsafe fn attach(
    core: &ICoreWebView2,
    number: u32,
    owner: Owner,
    hear: &Arc<Hear>,
    replies: Arc<Replies>,
) -> Result<()> {
    let mut token = 0;
    unsafe {
        let settings = core.Settings()?;
        // The boxes of a page are shown by the app: while an account logs in by itself nobody
        // is there to press OK.
        settings.SetAreDefaultScriptDialogsEnabled(false)?;
        settings.SetAreDevToolsEnabled(cfg!(debug_assertions))?;
        settings.SetIsStatusBarEnabled(false)?;
        // The page has nothing to say to the app, nor the app to it.
        settings.SetIsWebMessageEnabled(false)?;
        settings.SetAreHostObjectsAllowed(false)?;
        // The passwords are kept by the app, where they are sealed.
        if let Ok(settings) = settings.cast::<ICoreWebView2Settings4>() {
            settings.SetIsGeneralAutofillEnabled(false)?;
            settings.SetIsPasswordAutosaveEnabled(false)?;
        }

        let told = hear.clone();
        core.add_ScriptDialogOpening(
            &ScriptDialogOpeningEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let words = text(|words| args.Message(words))?;
                told(Heard::Said(words.clone()));
                let reply = replies();
                if reply == Reply::Yes {
                    return args.Accept();
                }
                if let Some(asks) = Asks::of(args, words, owner)? {
                    if reply == Reply::User {
                        asks.show();
                    } else {
                        KEPT.with_borrow_mut(|kept| kept.insert(number, asks));
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;
        // The page that was asked for last.
        let last = Arc::new(AtomicU64::new(0));
        let (told, begun) = (hear.clone(), last.clone());
        core.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |core, args| {
                let (Some(core), Some(args)) = (core, args) else { return Ok(()) };
                let url = text(|url| args.Uri(url))?.parse::<Url>();
                if let Some(url) = url.as_ref().ok().and_then(renewed) {
                    args.SetCancel(true)?;
                    return core.Navigate(&HSTRING::from(url.as_str()));
                }
                match url {
                    Ok(url) if url.scheme() == STARTER => {
                        args.SetCancel(true)?;
                        told(Heard::Starts);
                    }
                    Ok(url) if url.scheme() != "about" && !is_ours(&url) && !logs_in(&url) => {
                        args.SetCancel(true)?;
                        outside(&url);
                    }
                    _ => {
                        let mut page = 0;
                        args.NavigationId(&mut page)?;
                        begun.store(page, Ordering::Relaxed);
                        told(Heard::Begins);
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;
        let told = hear.clone();
        core.add_FrameNavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                if text(|url| args.Uri(url))?.parse::<Url>().is_ok_and(|url| url.scheme() == STARTER) {
                    args.SetCancel(true)?;
                    told(Heard::Starts);
                }
                Ok(())
            })),
            &mut token,
        )?;
        let told = hear.clone();
        core.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |core, args| {
                let (Some(core), Some(args)) = (core, args) else { return Ok(()) };
                let mut there = BOOL::default();
                args.IsSuccess(&mut there)?;
                let mut status = COREWEBVIEW2_WEB_ERROR_STATUS::default();
                args.WebErrorStatus(&mut status)?;
                // Another page was asked for before this one was there: that one is told of. Where
                // the page or the user did that, it is not known yet.
                match status {
                    _ if there.as_bool() => {}
                    COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED => return Ok(()),
                    COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED => {
                        let (told, last, mut page) = (told.clone(), last.clone(), 0);
                        args.NavigationId(&mut page)?;
                        std::thread::spawn(move || {
                            std::thread::sleep(FOLLOWS);
                            crate::on_main_thread(move || {
                                let open = OPEN.with_borrow(|open| open.contains_key(&number));
                                if open && last.load(Ordering::Relaxed) == page {
                                    told(Heard::Loaded { there: false });
                                }
                            });
                        });
                        return Ok(());
                    }
                    _ => {}
                }
                told(moved(&core)?);
                told(Heard::Loaded { there: there.as_bool() });
                Ok(())
            })),
            &mut token,
        )?;
        let told = hear.clone();
        core.add_HistoryChanged(
            &HistoryChangedEventHandler::create(Box::new(move |core, _| {
                if let Some(core) = core {
                    told(moved(&core)?);
                }
                Ok(())
            })),
            &mut token,
        )?;
        let told = hear.clone();
        core.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                args.ProcessFailedKind(&mut kind)?;
                // The others are started again by the browser itself.
                if [
                    COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
                    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
                    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE,
                ]
                .contains(&kind)
                {
                    told(Heard::Lost);
                }
                Ok(())
            })),
            &mut token,
        )?;
        let told = hear.clone();
        core.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(move |core, args| {
                let (Some(core), Some(args)) = (core, args) else { return Ok(()) };
                let Ok(url) = text(|url| args.Uri(url))?.parse::<Url>() else { return args.SetHandled(true) };
                let url = renewed(&url).unwrap_or(url);
                if url.scheme() == STARTER {
                    told(Heard::Starts);
                    return args.SetHandled(true);
                }
                // A login of another site speaks to the page that opened it, and has to be
                // opened by the browser itself for that.
                if url.scheme() == "about" || logs_in(&url) {
                    return Ok(());
                }
                if !is_ours(&url) {
                    outside(&url);
                    return args.SetHandled(true);
                }
                // A small window beside the page is one. A page of its own opens right here.
                let mut sized = BOOL::default();
                args.WindowFeatures()?.HasSize(&mut sized)?;
                if !sized.as_bool() {
                    args.SetHandled(true)?;
                    core.Navigate(&HSTRING::from(url.as_str()))?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        core.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
                args.PermissionKind(&mut kind)?;
                // The homepage reaches the official starter on this PC to hand a login over. The
                // browser asks for that under no name of its own.
                let ours = text(|url| args.Uri(url))?.parse().is_ok_and(|url| is_ours(&url));
                let hands_over = ours && kind == COREWEBVIEW2_PERMISSION_KIND_UNKNOWN_PERMISSION;
                args.SetState(if hands_over {
                    COREWEBVIEW2_PERMISSION_STATE_ALLOW
                } else {
                    COREWEBVIEW2_PERMISSION_STATE_DENY
                })
            })),
            &mut token,
        )?;
        core.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
            &DownloadStartingEventHandler::create(Box::new(|_, args| {
                let Some(args) = args else { return Ok(()) };
                args.SetCancel(true)?;
                let operation = args.DownloadOperation()?;
                if let Ok(url) = text(|url| operation.Uri(url))?.parse() {
                    outside(&url);
                }
                Ok(())
            })),
            &mut token,
        )
    }
}

/// A text of the browser, which `read` has it write down.
pub fn text(read: impl FnOnce(*mut PWSTR) -> Result<()>) -> Result<String> {
    let mut text = PWSTR::null();
    read(&mut text)?;
    Ok(take_pwstr(text))
}

/// Where the browser is, and whether there is a page to go back to.
unsafe fn moved(core: &ICoreWebView2) -> Result<Heard> {
    unsafe {
        let mut back = BOOL::default();
        core.CanGoBack(&mut back)?;
        Ok(Heard::Moved { address: text(|address| core.Source(address))?, back: back.as_bool() })
    }
}

/// Says something to the user in a box of Windows over the window `owner`, and goes on.
pub fn say(owner: Option<HWND>, words: &str) {
    let (owner, words) = (owner.map(Owner), HSTRING::from(words));
    std::thread::spawn(move || {
        let owner = { owner }.map(|owner| owner.0);
        // SAFETY: the texts end with a zero and outlive the call.
        unsafe { MessageBoxW(owner, &words, &HSTRING::from(crate::NAME), MB_OK | MB_ICONINFORMATION) };
    });
}

/// A box of a page that waits for the user. The page goes on once this is answered, or dropped.
struct Asks {
    args: ICoreWebView2ScriptDialogOpeningEventArgs,
    waits: ICoreWebView2Deferral,
    kind: COREWEBVIEW2_SCRIPT_DIALOG_KIND,
    words: String,
    owner: Owner,
}
// SAFETY: it is carried to the thread that shows it and back, and only asked something there.
unsafe impl Send for Asks {}

impl Asks {
    /// `None` for one that is not shown.
    fn of(args: ICoreWebView2ScriptDialogOpeningEventArgs, words: String, owner: Owner) -> Result<Option<Asks>> {
        let mut kind = COREWEBVIEW2_SCRIPT_DIALOG_KIND::default();
        // SAFETY: this is the thread the box comes from.
        unsafe {
            args.Kind(&mut kind)?;
            // Nothing of the homepage asks for a text this way. It is told that none was given.
            if kind == COREWEBVIEW2_SCRIPT_DIALOG_KIND_PROMPT {
                return Ok(None);
            }
            let waits = args.GetDeferral()?;
            Ok(Some(Asks { args, waits, kind, words, owner }))
        }
    }

    /// Shows it as a box of Windows. The window goes on meanwhile.
    fn show(self) {
        // A page that is left has no say in how that is asked: every browser has words of its
        // own for it.
        let leaves = self.kind == COREWEBVIEW2_SCRIPT_DIALOG_KIND_BEFOREUNLOAD;
        let leave = "작성 중인 내용이 저장되지 않습니다.\n페이지를 이동하시겠습니까?";
        let words = HSTRING::from(if leaves { leave } else { self.words.as_str() });
        let choice = if self.kind == COREWEBVIEW2_SCRIPT_DIALOG_KIND_ALERT {
            MB_OK | MB_ICONINFORMATION
        } else {
            MB_OKCANCEL | MB_ICONQUESTION
        };
        std::thread::spawn(move || {
            let asks = self;
            // SAFETY: the texts end with a zero and outlive the call.
            let answer = unsafe { MessageBoxW(Some(asks.owner.0), &words, w!("거상 홈페이지"), choice) };
            crate::on_main_thread(move || asks.answer(answer == IDOK));
        });
    }

    fn answer(self, yes: bool) {
        if yes {
            // SAFETY: this is the thread the box came from.
            let _ = unsafe { self.args.Accept() };
        }
    }
}

impl Drop for Asks {
    fn drop(&mut self) {
        // SAFETY: as above.
        let _ = unsafe { self.waits.Complete() };
    }
}

impl Own {
    fn place(&self, (left, top, width, height): (i32, i32, i32, i32)) -> Result<()> {
        // SAFETY: this is the thread of the windows.
        unsafe {
            self.controller.SetBounds(RECT { left: 0, top: 0, right: width, bottom: height })?;
            SetWindowPos(self.frame, Some(HWND_TOP), left, top, width, height, SWP_NOACTIVATE | SWP_SHOWWINDOW)?;
            self.controller.SetIsVisible(true)
        }
    }
}

impl Browser {
    /// Has `work` done with what there is of the browser, on the thread of the windows.
    fn with(self, work: impl FnOnce(Own) -> Result<()> + Send + 'static) {
        crate::on_main_thread(move || {
            // Nothing is held on to meanwhile: what is asked of a browser may call back.
            if let Some(own) = OPEN.with_borrow(|open| open.get(&self.0).cloned()) {
                let _ = work(own);
            }
        });
    }

    pub fn go(self, address: &str) {
        let address = HSTRING::from(address);
        self.with(move |own| {
            // A page that waits for an answer cannot be left.
            drop(self.kept());
            unsafe { own.core.Navigate(&address) }
        });
    }

    /// The box of its page that waits until it is shown.
    fn kept(self) -> Option<Asks> {
        KEPT.with_borrow_mut(|kept| kept.remove(&self.0))
    }

    pub fn back(self) {
        self.with(|own| unsafe { own.core.GoBack() });
    }

    pub fn reload(self) {
        self.with(|own| unsafe { own.core.Reload() });
    }

    /// Runs `script` in the page that is open. `then` gets what it comes to, as JSON.
    pub fn run(self, script: &str, then: impl FnOnce(String) + Send + 'static) {
        let script = HSTRING::from(script);
        self.with(move |own| {
            let handler = ExecuteScriptCompletedHandler::create(Box::new(move |_, answer| {
                then(answer);
                Ok(())
            }));
            unsafe { own.core.ExecuteScript(&script, &handler) }
        });
    }

    /// Runs `script` and waits for what it comes to. `None` where it comes to nothing in time.
    /// This is not for the thread of the windows.
    pub fn ask(self, script: &str) -> Option<String> {
        let (says, said) = channel();
        self.run(script, move |answer| _ = says.send(answer));
        said.recv_timeout(SCRIPT).ok()
    }

    /// Shows the browser at a place of its window: `(left, top, width, height)` in pixels.
    pub fn show(self, place: (i32, i32, i32, i32)) {
        self.with(move |own| {
            own.place(place)?;
            if let Some(asks) = self.kept() {
                asks.show();
            }
            Ok(())
        });
    }

    /// Puts it beside its window, where nobody sees it. That is for one that is at work: it is
    /// not hidden, as the scripts of a page that is have to wait.
    pub fn aside(self) {
        self.with(|own| own.place(ASIDE));
    }

    pub fn hide(self) {
        self.with(|own| unsafe {
            let _ = ShowWindow(own.frame, SW_HIDE);
            own.controller.SetIsVisible(false)
        });
    }

    /// Has what is typed go to it.
    pub fn focus(self) {
        self.with(|own| unsafe { own.controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) });
    }

    /// Its window has moved. What it opens over the page, such as a list, is placed by that.
    pub fn moved(self) {
        self.with(|own| unsafe { own.controller.NotifyParentWindowPositionChanged() });
    }

    /// Lets one that is hidden rest: it keeps its page and its login, and needs next to nothing
    /// for it. One that is too old for that is left running.
    pub fn rest(self) {
        self.with(|own| unsafe {
            if let Ok(core) = own.core.cast::<ICoreWebView2_19>() {
                core.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW)?;
            }
            let handler = TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(())));
            own.core.cast::<ICoreWebView2_3>()?.TrySuspend(&handler)
        });
    }

    /// Wakes it up again. A script that is run in one that rests would never come back.
    pub fn wake(self) {
        self.with(|own| unsafe {
            if let Ok(core) = own.core.cast::<ICoreWebView2_3>() {
                let _ = core.Resume();
            }
            own.core
                .cast::<ICoreWebView2_19>()?
                .SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL)
        });
    }

    pub fn close(self) {
        crate::on_main_thread(move || {
            drop(self.kept());
            let own = OPEN.with_borrow_mut(|open| open.remove(&self.0));
            if let Some(own) = own {
                // SAFETY: it was taken out of the list: nobody asks anything of it any more.
                unsafe {
                    // A private profile has nothing of its user in it, but it has a folder. Edge
                    // takes that away when it ends.
                    if own.private {
                        let _ = own
                            .core
                            .cast::<ICoreWebView2_13>()
                            .and_then(|core| core.Profile()?.cast::<ICoreWebView2Profile8>()?.Delete());
                    }
                    let _ = own.controller.Close();
                    let _ = DestroyWindow(own.frame);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_the_homepage_only_by_its_own_name() {
        let ours = |url: &str| is_ours(&url.parse().unwrap());
        assert!(ours("https://www.gersang.co.kr/main/index.gs") && ours("https://cash.gersang.co.kr/a?b"));
        for other in [
            "http://www.gersang.co.kr/",
            "https://gersang.co.kr.evil.com/",
            "https://evilgersang.co.kr/",
            "https://www.gersang.co.kr@evil.com/",
            "https://evil.com/?https://www.gersang.co.kr/",
        ] {
            assert!(!ours(other), "{other}");
        }
    }

    #[test]
    fn an_old_address_of_the_homepage_is_asked_for_as_it_is_today() {
        let today = |url: &str| renewed(&url.parse().unwrap()).map(String::from);
        let page = "https://www.gersang.co.kr/news/event.gs?a=1&b=%20#c";
        assert_eq!(today(&page.replace("https", "http")).as_deref(), Some(page));
        for other in [page, "http://gersang.co.kr.evil.com/", "http://www.gersang.co.kr:8080/", "http://a.com/"] {
            assert_eq!(today(other), None, "{other}");
        }
    }

    #[test]
    fn a_login_of_another_site_stays_in_the_window() {
        let known = |url: &str| logs_in(&url.parse().unwrap());
        assert!(known("https://kauth.kakao.com/oauth/authorize?x") && known("https://nid.naver.com/a"));
        assert!(known("https://accounts.google.com/o/oauth2"));
        assert!(!known("http://nid.naver.com/a") && !known("https://notnaver.com/"));
        assert!(!known("https://www.playwithzone.com/product/pcroomrequest?c=gs"));
    }
}
