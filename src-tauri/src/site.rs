//! The window of the homepage: a page of our own with a strip of tabs at the top, one for every
//! account, and over the rest of it the browser of the account whose tab is open. The browsers
//! are there without the window being seen as well, for the logins that go on by themselves.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{Emitter, Manager, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use webview2_com::FocusChangedEventHandler;

use crate::app::{App, Shared, held, spawn};
use crate::browser::{self, Browser, Heard, Reply, homepage};
use crate::launch;
use crate::login::{self, End, Note, Place, Seen};
use crate::model::{self, Account, Link, Login, LoginTrouble, Model, Theme};
use crate::window;

const WINDOW: &str = "site";
const SIZE: (f64, f64) = (1200.0, 780.0);
const LEAST: (f64, f64) = (760.0, 440.0);
/// A login that was seen this recently is not looked for again before a page is opened.
const FRESH: Duration = Duration::from_secs(300);
/// The homepage ends a login nobody has used for a while: before that, it is asked for a page.
const KEEP: Duration = Duration::from_secs(480);
/// How often is looked whether that is due.
const LOOK: Duration = Duration::from_secs(20);
/// How high the strip is before its page has said it, in pixels of a screen at 100 %.
const STRIP: f64 = 96.0;
/// How long a page is given to be left.
const LEAVES: Duration = Duration::from_secs(5);
/// How long after a login was cut off it is begun anew.
const RECOVERS: Duration = Duration::from_millis(500);
const NO_ANSWER: End = End::Failed(LoginTrouble::NoAnswer);

/// Whoever makes a browser holds this, and whoever takes all of them down.
static MAKING: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// The same for the window. Who holds both has taken this one second.
static MAKING_WINDOW: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The browser of an account, and what is known of the page in it.
#[derive(Default)]
struct Tab {
    browser: Option<Browser>,
    address: String,
    back: bool,
    loading: bool,
    /// The page that is wanted once the account is logged in, or once the tab is looked at.
    next: Option<String>,
    /// Where what happens in the browser goes while the account logs in by itself.
    notes: Option<Sender<Note>>,
    /// When it was last seen to be logged in.
    seen_in: Option<Instant>,
    /// Somebody is on the way to the page that is wanted.
    visited: bool,
    /// Its login has asked for something only the user knows.
    asks: bool,
    /// Its browser was just made, and nothing that is typed has gone to it yet.
    fresh: bool,
}

impl Tab {
    /// Whether the app does something in it that nothing may come in between of.
    fn at_work(&self) -> bool {
        self.notes.is_some()
    }
}

#[derive(Default)]
pub struct Site {
    /// Whether the user has the window open.
    shown: bool,
    /// It was opened for a login only, and closes once that is done.
    brief: bool,
    /// The account whose tab is open. 0 is the tab there is without any account.
    open: u32,
    /// The height of the strip, once its page has said it.
    strip: Option<i32>,
    tabs: BTreeMap<u32, Tab>,
    told: Option<SiteView>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SiteView {
    revision: u64,
    theme: Theme,
    tabs: Vec<SiteTab>,
    open: u32,
    links: Vec<Link>,
    can_back: bool,
    loading: bool,
    same: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct SiteTab {
    id: u32,
    name: String,
    note: String,
    state: &'static str,
}

/// The page of the homepage at `path`.
fn page(path: &str) -> String {
    format!("{}{path}", homepage())
}

fn main_page() -> String {
    page("/main/index.gs")
}

/// The login page, which goes on to `next` once the login is done.
fn login_page(next: &str) -> String {
    let next = next.split_once("://").map_or(next, |(_, rest)| rest);
    let mut url: Url = page("/member/login.gs").parse().expect("an address");
    url.query_pairs_mut().append_pair("returnUrl", next);
    url.into()
}

fn at(address: &str, path: &str) -> bool {
    address.strip_prefix(homepage()).is_some_and(|rest| rest.starts_with(path))
}

/// Whether what is on the page has to do with who looks at it. The notices are the same for
/// everybody.
fn wants_login(address: &str) -> bool {
    address.parse().is_ok_and(|url| browser::is_ours(&url)) && !at(address, "/news/notice.gs")
}

/// What the page at `address` is called.
fn called(model: &Model, address: &str) -> String {
    let same = |other: &str| other.trim_end_matches('/') == address.trim_end_matches('/');
    if let Some(link) = model.links.iter().find(|link| same(&link.url)) {
        return link.name.clone();
    }
    if let Some(item) = model.news.events.iter().chain(&model.news.notices).find(|item| same(&item.url)) {
        return item.title.clone();
    }
    let known = [
        ("/member/login", "로그인"),
        ("/member/otp", "OTP 입력"),
        ("/news/notice", "공지사항"),
        ("/news/", "소식"),
        ("/event/", "이벤트"),
        ("/shop/", "상점"),
        ("/mypage/", "마이페이지"),
        ("/customer/", "고객센터"),
        ("/community/", "커뮤니티"),
    ];
    known.iter().find(|(path, _)| at(address, path)).map_or("거상 홈페이지", |(_, name)| name).into()
}

impl Site {
    fn tab(&mut self, id: u32) -> &mut Tab {
        self.tabs.entry(id).or_default()
    }

    /// Who answers the boxes of the page of an account: nobody has to while it logs in by itself,
    /// unless the user is at that page to type an OTP.
    fn reply(&self, model: &Model, id: u32) -> Reply {
        let otp = model.account(id).is_some_and(|account| matches!(account.login, Login::Otp { .. }));
        let seen = self.shown && self.open == id;
        if self.tabs.get(&id).is_some_and(Tab::at_work) && !(otp && seen) {
            Reply::Yes
        } else if seen {
            Reply::User
        } else {
            Reply::Later
        }
    }

    fn view(&self, model: &Model) -> SiteView {
        let main = main_page();
        let showing = |id: u32| {
            let tab = self.tabs.get(&id);
            tab.and_then(|tab| tab.next.as_deref().or(Some(tab.address.as_str()).filter(|address| !address.is_empty())))
                .unwrap_or(&main)
        };
        let mut tabs: Vec<SiteTab> = model
            .accounts
            .iter()
            .map(|account| {
                let (state, note) = match account.login {
                    Login::Pending => ("pending", "로그인 중".into()),
                    Login::Otp { .. } => ("waiting", "OTP 입력 필요".into()),
                    Login::Out | Login::Failed(_) if wants_login(showing(account.id)) => {
                        ("waiting", "로그인 필요".into())
                    }
                    _ => ("page", called(model, showing(account.id))),
                };
                SiteTab { id: account.id, name: account.name.clone(), note, state }
            })
            .collect();
        if tabs.is_empty() {
            tabs.push(SiteTab {
                id: 0,
                name: "등록된 계정 없음".into(),
                note: called(model, showing(0)),
                state: "page",
            });
        }
        let open = self.tabs.get(&self.open);
        let taken = self.reply(model, self.open) == Reply::Yes;
        SiteView {
            revision: self.told.as_ref().map_or(0, |told| told.revision),
            theme: model.settings.theme,
            open: self.open,
            links: model.links.clone(),
            can_back: !taken && open.is_some_and(|tab| tab.back),
            loading: taken || open.is_some_and(|tab| tab.loading),
            same: tabs.iter().all(|tab| showing(tab.id) == showing(self.open)),
            tabs,
        }
    }

    /// The account whose tab is to be open: the one that is, while there is one.
    fn settle(&mut self, model: &Model) {
        if model.account(self.open).is_none() {
            self.open = model.accounts.first().map_or(0, |account| account.id);
        }
    }

    /// Goes on to the tab after the open one, or to the one `before` it.
    fn turn(&mut self, model: &Model, before: bool) {
        let all = &model.accounts;
        if let Some(open) = all.iter().position(|account| account.id == self.open) {
            let step = if before { all.len() - 1 } else { 1 };
            self.open = all[(open + step) % all.len()].id;
            self.brief = false;
        }
    }
}

/// Tells the strip what is so now, if that is something new.
pub fn tell(app: &App) {
    let view = app.look(|model| {
        let mut site = held(&app.site);
        site.settle(model);
        let view = site.view(model);
        if site.told.as_ref() == Some(&view) || !site.shown {
            return None;
        }
        let view = SiteView { revision: view.revision + 1, ..view };
        site.told = Some(view.clone());
        Some(view)
    });
    if let Some(view) = view {
        let _ = app.handle.emit_to(WINDOW, "site", view);
    }
}

/// What the strip is to show, for when it has just been opened.
pub fn view(app: &App) -> SiteView {
    app.look(|model| {
        let mut site = held(&app.site);
        site.settle(model);
        let view = site.view(model);
        site.told = Some(view.clone());
        view
    })
}

/// The window, made if there is none yet. It is not to be seen before it is asked for.
fn own_window(app: &Shared) -> tauri::Result<WebviewWindow> {
    let _one_at_a_time = held(&MAKING_WINDOW);
    if let Some(window) = app.handle.get_webview_window(WINDOW) {
        return Ok(window);
    }
    let _in_time = window::in_time(app);
    let window = WebviewWindowBuilder::new(&app.handle, WINDOW, WebviewUrl::App("site.html".into()))
        .title("거상 홈페이지")
        .data_directory(app.store(|store| store.folder().to_owned()))
        .additional_browser_args(browser::STARTED_WITH)
        .browser_accelerator_keys(false)
        .inner_size(SIZE.0, SIZE.1)
        .min_inner_size(LEAST.0, LEAST.1)
        .center()
        .visible(false)
        .build()?;
    // Its page says how large it has become, and the main window sees to a browser that ends.
    window::look_after(app, &window, || {}, || {});
    window::grow(&window, SIZE);
    // What is typed is for the page, also after a click on the strip.
    let own = app.clone();
    let _ = window.with_webview(move |platform| {
        let handler = FocusChangedEventHandler::create(Box::new(move |_, _| {
            let app = own.clone();
            spawn("focus", move || focus(&app));
            Ok(())
        }));
        // SAFETY: this runs on the thread of the windows.
        let _ = unsafe { platform.controller().add_GotFocus(&handler, &mut 0) };
    });
    let own = app.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => place_open(&own),
        WindowEvent::Moved(_) => {
            if let Some(browser) = open_browser(&own) {
                browser.moved();
            }
        }
        WindowEvent::CloseRequested { api, .. } => {
            // The browsers in it keep the logins: it is only put out of sight.
            api.prevent_close();
            close(&own);
        }
        _ => {}
    });
    Ok(window)
}

/// The browser the user looks at.
fn open_browser(app: &App) -> Option<Browser> {
    let site = held(&app.site);
    site.tabs.get(&site.open).filter(|_| site.shown)?.browser
}

/// Puts the open browser under the strip.
fn place_open(app: &Shared) {
    let app = app.clone();
    // The window is asked on its own thread, where nothing has to be waited for.
    crate::on_main_thread(move || {
        let (Some(window), Some(browser)) = (app.handle.get_webview_window(WINDOW), open_browser(&app)) else { return };
        let (Ok(scale), Ok(size)) = (window.scale_factor(), window.inner_size()) else { return };
        let strip = held(&app.site).strip.unwrap_or((STRIP * scale).round() as i32);
        let (width, height) = (size.width as i32, size.height as i32 - strip);
        // It has no size while it is on the taskbar.
        if width > 0 && height > 0 {
            browser.wake();
            browser.show((0, strip, width, height));
            // It was not there yet when the window was opened.
            if take_fresh(&app) && window::is_in_front(&window) {
                browser.focus();
            }
        }
    });
}

/// Whether the open browser is one that was just made. It is so once.
fn take_fresh(app: &App) -> bool {
    let mut site = held(&app.site);
    let open = site.open;
    std::mem::take(&mut site.tab(open).fresh)
}

/// Takes in how many pixels high the strip is.
pub fn fit(app: &Shared, height: i32) {
    held(&app.site).strip = Some(height).filter(|height| *height > 0);
    place_open(app);
}

/// The browser of an account, made if there is none yet.
fn browser_of(app: &Shared, id: u32) -> Option<Browser> {
    let _one_at_a_time = held(&MAKING);
    if let Some(browser) = held(&app.site).tabs.get(&id).and_then(|tab| tab.browser) {
        return Some(browser);
    }
    let profile_of = |model: &Model| model.account(id).map(|account| account.profile);
    // Without an account there is nobody whose login could be kept.
    let (profile, private) = app.look(|model| (profile_of(model), model.cafe() || profile_of(model).is_none()));
    if id != 0 && profile.is_none() {
        return None;
    }
    // Tauri lists and removes the profiles by this name.
    let name: String = profile.unwrap_or_default().iter().map(|byte| format!("{byte:02x}")).collect();
    let (asked, told) = (app.clone(), app.clone());
    let made = own_window(app).map_err(|why| why.to_string()).and_then(|window| {
        browser::make(&window, &name, private, move || reply(&asked, id), move |heard| hear(&told, id, heard))
    });
    match made {
        Ok(browser) => {
            // The account may be gone by now, or be another one's.
            let wanted = app.look(|model| {
                let wanted = profile_of(model) == profile;
                if wanted {
                    let mut site = held(&app.site);
                    let tab = site.tab(id);
                    (tab.browser, tab.fresh) = (Some(browser), true);
                }
                wanted
            });
            if !wanted {
                browser.close();
            }
            wanted.then_some(browser)
        }
        Err(why) => {
            crate::log::line(&format!("no browser for an account: {why}"));
            None
        }
    }
}

fn reply(app: &App, id: u32) -> Reply {
    app.look(|model| held(&app.site).reply(model, id))
}

/// Takes in what a browser tells. This is on the thread of the windows.
fn hear(app: &Shared, id: u32, heard: Heard) {
    if heard == Heard::Starts {
        // Where the app is at it, it has the starter running already.
        if !held(&app.site).tab(id).at_work() {
            let app = app.clone();
            spawn("start", move || launch::from_page(&app, id));
        }
        return;
    }
    if let Heard::Beside { before } = heard {
        app.look(|model| held(&app.site).turn(model, before));
        let app = app.clone();
        return spawn("site", move || follow(&app));
    }
    let (notes, browser) = {
        let mut site = held(&app.site);
        let tab = site.tab(id);
        match &heard {
            Heard::Begins => tab.loading = true,
            Heard::Loaded { .. } | Heard::Lost => tab.loading = false,
            Heard::Moved { address, back } => {
                // A browser that was just made has gone nowhere yet.
                if address != "about:blank" {
                    tab.address = address.clone();
                }
                tab.back = *back;
            }
            Heard::Said(_) | Heard::Starts | Heard::Beside { .. } => {}
        }
        (tab.notes.clone(), tab.browser)
    };
    let note = match &heard {
        Heard::Loaded { there } => Some(Note::Loaded { there: *there }),
        Heard::Said(words) => Some(Note::Said(words.clone())),
        Heard::Lost => Some(Note::Lost),
        _ => None,
    };
    match (notes, note) {
        (Some(notes), Some(note)) => {
            let _ = notes.send(note);
        }
        // The user goes about in it: what the page says of the login is so.
        (None, Some(Note::Loaded { there: true })) if id != 0 => {
            if let Some(browser) = browser {
                let app = app.clone();
                browser.run(&login::look_script(homepage()), move |answer| noticed(&app, id, login::seen(&answer)));
            }
        }
        (None, Some(Note::Lost)) => {
            if let Some(browser) = browser {
                browser.reload();
            }
        }
        _ => {}
    }
    tell(app);
}

/// Takes in how the login stands on a page the user has gone to.
fn noticed(app: &Shared, id: u32, seen: Seen) {
    let login = match seen {
        Seen::In => Login::In,
        Seen::Out | Seen::Form => Login::Out,
        // The user is on the way: the strip says so by the page.
        Seen::Otp | Seen::Advice | Seen::Proof | Seen::Elsewhere => return,
    };
    let before = app.look(|model| model.account(id).map(|account| account.login));
    let Some(before) = before else { return };
    if login == Login::In {
        let (next, brief, browser) = {
            let mut site = held(&app.site);
            let brief = site.brief;
            let tab = site.tab(id);
            tab.seen_in = Some(Instant::now());
            // What the app has begun in it meanwhile comes first.
            let next = if tab.at_work() { None } else { tab.next.take() };
            (next, brief, tab.browser)
        };
        if before != Login::In {
            app.change(|model| model.set_login(id, Login::In));
            if brief {
                close(app);
            }
        }
        if let (Some(next), Some(browser)) = (next, browser) {
            browser.go(&next);
        }
    } else if before == Login::In {
        // The homepage has ended the login, or the user has.
        app.change(|model| model.set_login(id, Login::Out));
    }
}

/// Something the app does in the browser of an account. Nobody goes anywhere in it meanwhile,
/// and what happens there is told here.
pub struct Turn {
    app: Shared,
    id: u32,
    browser: Browser,
    notes: Receiver<Note>,
    /// Something was begun on the page that goes on by itself.
    leaves: Cell<bool>,
}

impl Turn {
    /// `None` while another one is at it, and `Some(None)` where there is no browser to be had.
    fn begin(app: &Shared, id: u32) -> Option<Option<Turn>> {
        let (tell, notes) = channel();
        {
            let mut site = held(&app.site);
            let tab = site.tab(id);
            if tab.at_work() {
                return None;
            }
            tab.notes = Some(tell);
        }
        let Some(browser) = browser_of(app, id) else {
            held(&app.site).tab(id).notes = None;
            return Some(None);
        };
        browser.wake();
        place(app);
        self::tell(app);
        Some(Some(Turn { app: app.clone(), id, browser, notes, leaves: Cell::new(false) }))
    }

    /// Runs a script on the page that is open.
    pub fn run(&self, script: &str) -> Option<String> {
        self.browser.ask(script)
    }

    /// Runs a script that begins something which goes on by itself. It ends with this turn: the
    /// page is left then.
    pub fn set_going(&self, script: &str) -> Option<String> {
        self.leaves.set(true);
        self.run(script)
    }

    /// What the page has said in a box of its own since this was asked last.
    pub fn said(&self) -> Option<String> {
        self.notes.try_iter().filter_map(|note| if let Note::Said(words) = note { Some(words) } else { None }).last()
    }

    /// Logs the account in, or finds that it is.
    fn log_in(&self) -> End {
        let (app, id) = (&self.app, self.id);
        let known = app.change(|model| {
            let account = model.account(id)?;
            let known = (account.user.clone(), account.password.clone());
            // One that is said to be logged in most often still is, and is not said to be
            // anything else before that is known.
            if account.login != Login::In && account.by_itself() {
                model.set_login(id, Login::Pending);
            }
            Some(known)
        });
        let Some((user, password)) = known else { return End::Stopped };
        let mut browser = Automatic { turn: self, user, password, said: String::new() };
        let end = login::log_in(&mut browser);
        let found_out = app.change(|model| {
            let Some(account) = model.account_mut(id) else { return false };
            let silent = matches!(end, End::Stopped | End::Failed(LoginTrouble::NoAnswer));
            if account.login == Login::In && silent {
                // Nobody has said that it is not logged in any more.
                return false;
            }
            // One that was changed meanwhile is not the one that was wrong.
            let same = account.password == browser.password;
            account.said = browser.said;
            model.set_login(
                id,
                match end {
                    End::In => Login::In,
                    End::Failed(why) if same => Login::Failed(why),
                    _ => Login::Out,
                },
            );
            true
        });
        if found_out && let Some(tab) = held(&app.site).tabs.get_mut(&id) {
            tab.seen_in = (end == End::In).then(Instant::now);
        }
        end
    }

    /// Whether its browser was let go of meanwhile, as where Edge has ended under it.
    fn is_cut_off(&self) -> bool {
        held(&self.app.site).tabs.get(&self.id).and_then(|tab| tab.browser) != Some(self.browser)
    }

    /// Leaves the page, and ends what goes on in it. A browser that hangs is let go of: the
    /// page would go on with it for good.
    fn leave(&self) {
        if self.is_cut_off() {
            return;
        }
        self.browser.go("about:blank");
        if self.comes(|| self.run("location.href").as_deref() == Some(r#""about:blank""#)) {
            self.browser.go(&main_page());
            self.comes(|| true);
            return;
        }
        crate::log::line("a page could not be left, and was closed");
        if let Some(tab) = held(&self.app.site).tabs.get_mut(&self.id) {
            (tab.browser, tab.seen_in) = (None, None);
        }
        self.browser.close();
        self.app.change(|model| model.set_login(self.id, Login::Out));
    }

    /// Waits for a page that is as `wanted`. Whether there was one.
    fn comes(&self, wanted: impl Fn() -> bool) -> bool {
        let until = Instant::now() + LEAVES;
        loop {
            match self.notes.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(Note::Loaded { .. }) if wanted() => return true,
                Ok(Note::Lost) | Err(_) => return false,
                Ok(_) => {}
            }
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        if self.leaves.get() {
            self.leave();
        }
        // The account may be gone by now, and its tab with it.
        if let Some(tab) = held(&self.app.site).tabs.get_mut(&self.id) {
            tab.notes = None;
        }
        place(&self.app);
        tell(&self.app);
    }
}

/// An account that logs in by itself, in its own browser.
struct Automatic<'a> {
    turn: &'a Turn,
    user: String,
    password: Option<Vec<u8>>,
    /// What the page that was asked for last has said in a box of its own.
    said: String,
}

impl login::Browser for Automatic<'_> {
    fn by_itself(&self) -> bool {
        !self.user.is_empty() && self.password.is_some()
    }

    fn go(&mut self, to: Place) {
        // What the user wants is wanted whatever page is open.
        let stop = self.turn.notes.try_iter().any(|note| note == Note::Stop);
        if stop {
            note(&self.turn.app, self.turn.id, Note::Stop);
        }
        self.said.clear();
        self.turn.browser.go(&match to {
            Place::Main => main_page(),
            Place::Login => login_page(&main_page()),
        });
    }

    fn wait(&mut self, within: Duration) -> Option<Note> {
        // Without a browser there is only what was said before.
        let lost = self.turn.is_cut_off().then_some(Note::Lost);
        let within = if lost.is_some() { Duration::ZERO } else { within };
        let note = self.turn.notes.recv_timeout(within).ok().or(lost);
        if let Some(Note::Said(words)) = &note {
            self.said.clone_from(words);
        }
        note
    }

    fn look(&mut self) -> Seen {
        self.turn.run(&login::look_script(homepage())).map_or(Seen::Elsewhere, |answer| login::seen(&answer))
    }

    fn fill(&mut self) -> bool {
        let Some(Ok(password)) = self.password.as_deref().map(gmc_desktop::secret::open) else { return false };
        let Ok(password) = std::str::from_utf8(&password) else { return false };
        let script = login::fill_script(homepage(), &self.user, password);
        self.turn.run(&script).as_deref() == Some("true")
    }

    fn send(&mut self, otp: &str) -> bool {
        self.turn.run(&login::otp_script(homepage(), otp)).as_deref() == Some("true")
    }

    fn say(&mut self, login: Login) {
        if matches!(login, Login::Otp { .. })
            && let Some(tab) = held(&self.turn.app.site).tabs.get_mut(&self.turn.id)
        {
            tab.asks = true;
        }
        self.turn.app.change(|model| model.set_login(self.turn.id, login));
    }
}

/// Leaves the page in the tab of an account for the first one, with all that goes on in it.
/// `false` where the app is at work there.
pub fn start_over(app: &Shared, id: u32) -> bool {
    let Some(Some(turn)) = Turn::begin(app, id) else { return false };
    turn.leaves.set(true);
    true
}

/// Says something to the user in a box over the window, and goes on.
pub fn say(app: &App, words: &str) {
    let owner = app.handle.get_webview_window(WINDOW).and_then(|window| window.hwnd().ok());
    browser::say(owner, words);
}

/// Waits until nobody is at work in the tab of an account.
fn wait_for(app: &App, id: u32) {
    while held(&app.site).tabs.get(&id).is_some_and(Tab::at_work) {
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Logs an account in by itself, or finds that it is. Where that is going on already, it is
/// waited for. One whose password is not kept is only looked at. Not for the thread of the
/// windows: it takes as long as the homepage does.
pub fn log_in(app: &Shared, id: u32) -> End {
    let mut once_more = true;
    loop {
        match Turn::begin(app, id) {
            Some(Some(turn)) => {
                let end = turn.log_in();
                if end != NO_ANSWER || !turn.is_cut_off() {
                    return end;
                }
            }
            Some(None) => {}
            None => {
                wait_for(app, id);
                return match app.look(|model| model.account(id).map(|account| account.login)) {
                    Some(Login::In) => End::In,
                    Some(Login::Failed(why)) => End::Failed(why),
                    _ => End::Stopped,
                };
            }
        }
        // It says nothing of the homepage that Edge has ended under it.
        if !std::mem::take(&mut once_more) {
            return NO_ANSWER;
        }
        std::thread::sleep(RECOVERS);
    }
}

/// The same for what is done on the first page of the homepage afterwards: the page is kept
/// for that. `wanted` says whether it still is.
pub fn on_main_page(app: &Shared, id: u32, wanted: impl Fn() -> bool) -> Result<Turn, End> {
    let mut once_more = true;
    loop {
        let begun = Turn::begin(app, id);
        // Nobody was there to be told before this.
        if !wanted() {
            return Err(End::Stopped);
        }
        match begun {
            Some(Some(turn)) => match turn.log_in() {
                End::In => return Ok(turn),
                NO_ANSWER if turn.is_cut_off() => {}
                end => return Err(end),
            },
            Some(None) => {}
            None => {
                wait_for(app, id);
                // It was just tried. A wrong password is not tried again on top of that.
                match app.look(|model| model.account(id).map(|account| account.login)) {
                    Some(Login::Failed(why)) => return Err(End::Failed(why)),
                    _ => continue,
                }
            }
        }
        if !std::mem::take(&mut once_more) {
            return Err(NO_ANSWER);
        }
        std::thread::sleep(RECOVERS);
    }
}

/// Keeps the logins there are: the homepage ends one that is not used, and the user would
/// have to look for an OTP again.
pub fn keep(app: &Shared) {
    let app = app.clone();
    let given = gmc_desktop::given("GMC_KEEP").and_then(|seconds| seconds.parse().ok()).map(Duration::from_secs);
    let (keep, every) = given.map_or((KEEP, LOOK), |keep| (keep, keep / 4));
    spawn("keep", move || {
        loop {
            std::thread::sleep(every);
            let due: Vec<(u32, Browser)> = {
                let site = held(&app.site);
                let due = |tab: &Tab| !tab.at_work() && tab.seen_in.is_some_and(|seen| seen.elapsed() > keep);
                site.tabs.iter().filter(|(_, tab)| due(tab)).filter_map(|(id, tab)| Some((*id, tab.browser?))).collect()
            };
            for (id, browser) in due {
                browser.wake();
                let answer = browser.ask(&login::keep_script(homepage()));
                let seen = answer.map_or(Seen::Elsewhere, |answer| login::seen(&answer));
                if let Some(tab) = held(&app.site).tabs.get_mut(&id) {
                    // One that could not be asked is asked again after the same time.
                    tab.seen_in = (seen != Seen::Out).then(Instant::now);
                }
                if seen == Seen::Out {
                    app.change(|model| {
                        if model.account(id).is_some_and(|account| account.login == Login::In) {
                            model.set_login(id, Login::Out);
                        }
                    });
                }
                place(&app);
            }
        }
    });
}

/// Says something to the login of an account that is under way.
pub fn note(app: &App, id: u32, note: Note) {
    if let Some(notes) = held(&app.site).tabs.get(&id).and_then(|tab| tab.notes.as_ref()) {
        let _ = notes.send(note);
    }
}

/// Goes to `address` in the tab of an account: after its login, where the page wants one.
fn visit(app: &Shared, id: u32, address: &str) {
    let first = {
        let mut site = held(&app.site);
        let tab = site.tab(id);
        tab.next = Some(address.into());
        // Whoever is on the way there already goes here as well.
        !std::mem::replace(&mut tab.visited, true)
    };
    tell(app);
    if !first {
        return;
    }
    loop {
        wait_for(app, id);
        let went = step(app, id);
        let mut site = held(&app.site);
        let tab = site.tab(id);
        // Another page may have been asked for meanwhile.
        if !went || tab.next.is_none() {
            tab.visited = false;
            break;
        }
    }
    place(app);
}

/// Goes to the page that is wanted in the tab of an account. `false` where the user has to log
/// in first, and it is opened after that, or where there is no browser to be had.
fn step(app: &Shared, id: u32) -> bool {
    let (login, by_itself) = app.look(|model| {
        model.account(id).map_or((Login::Out, false), |account| (account.login, account.logs_in_by_itself()))
    });
    let (next, fresh) = {
        let mut site = held(&app.site);
        let tab = site.tab(id);
        (tab.next.clone(), login == Login::In && tab.seen_in.is_some_and(|seen| seen.elapsed() < FRESH))
    };
    let Some(next) = next else { return true };
    if id != 0 && wants_login(&next) && !fresh {
        let logged_in = if by_itself { log_in(app, id) == End::In } else { login == Login::In };
        if !logged_in {
            show_login(app, id);
            return false;
        }
    }
    if browser_of(app, id).is_none() {
        return false;
    }
    let mut site = held(&app.site);
    let tab = site.tab(id);
    // Where the app has begun something else in it meanwhile, this comes after that. It is asked
    // for before anybody else can begin.
    if !tab.at_work()
        && let Some(browser) = tab.browser
        && let Some(next) = tab.next.take()
    {
        browser.wake();
        browser.go(&next);
    }
    true
}

/// Shows the login page in the tab of an account. The page that was wanted comes after it.
fn show_login(app: &Shared, id: u32) {
    if browser_of(app, id).is_none() {
        return;
    }
    let mut site = held(&app.site);
    let tab = site.tab(id);
    if !tab.at_work()
        && let Some(browser) = tab.browser
    {
        browser.wake();
        browser.go(&login_page(&tab.next.clone().unwrap_or_else(main_page)));
    }
}

/// Shows the open browser, and puts the others out of sight. Those nobody will look at soon
/// rest.
fn place(app: &Shared) {
    let (seen, others): (bool, Vec<(Browser, bool)>) = {
        let site = held(&app.site);
        let others = site.tabs.iter().filter(|(id, _)| !site.shown || **id != site.open);
        (site.shown, others.filter_map(|(_, tab)| Some((tab.browser?, tab.at_work()))).collect())
    };
    place_open(app);
    for (browser, at_work) in others {
        if at_work {
            browser.aside();
        } else {
            browser.hide();
            if !seen {
                browser.rest();
            }
        }
    }
}

/// Has what is typed go to the open browser.
fn focus(app: &App) {
    if let Some(browser) = open_browser(app) {
        browser.focus();
    }
}

/// What a page of the app asks the window to be opened at.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
pub struct At {
    account: Option<u32>,
    link: Option<u32>,
    news: Option<String>,
}

/// Opens the window: at the tab of an account, or at a page in the tab of every account.
pub fn open(app: &Shared, at: At) {
    let link = at.link.and_then(|id| app.look(|model| model.link(id).map(|link| link.url.clone())));
    let news = at.news.map(|url| model::address(&url));
    let news = news.filter(|url| url.parse().is_ok_and(|url| browser::is_ours(&url)));
    let address = link.or(news);
    if let Some(url) = address.as_ref().and_then(|address| address.parse().ok()).filter(|url| !browser::is_ours(url)) {
        // A page of somebody else has nothing to do with the accounts.
        return browser::outside(&url);
    }
    match (address, at.account) {
        (Some(address), account) => {
            show(app, account, false);
            visit_all(app, &address);
        }
        (None, account) => {
            show(app, account, false);
            open_tab(app);
        }
    }
}

/// Opens the window for the login of an account and nothing else.
pub fn open_login(app: &Shared, id: u32) {
    let was = held(&app.site).shown;
    show(app, Some(id), !was);
    wait_for(app, id);
    show_login(app, id);
    place(app);
}

fn show(app: &Shared, account: Option<u32>, brief: bool) {
    let Ok(window) = own_window(app) else { return };
    app.look(|model| {
        let mut site = held(&app.site);
        site.shown = true;
        site.brief = brief;
        if let Some(account) = account {
            site.open = account;
        }
        site.settle(model);
    });
    settle_theme(app);
    place(app);
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
    focus(app);
    tell(app);
}

/// Has the frame of the window as light or as dark as what is in it.
pub fn settle_theme(app: &App) {
    let Some(window) = app.handle.get_webview_window(WINDOW) else { return };
    let _ = window.set_theme(match app.look(|model| model.settings.theme) {
        Theme::Light => Some(tauri::Theme::Light),
        Theme::Dark => Some(tauri::Theme::Dark),
        Theme::System => None,
    });
}

/// Opens what the open tab is there for, if it does not show that yet.
fn open_tab(app: &Shared) {
    let (id, wanted) = {
        let mut site = held(&app.site);
        let id = site.open;
        let tab = site.tab(id);
        let wanted = match &tab.next {
            // At the login page it is the user's turn.
            Some(_) if at(&tab.address, "/member/") => None,
            Some(next) => Some(next.clone()),
            None => (tab.address.is_empty() && !tab.loading && !tab.at_work()).then(main_page),
        };
        (id, wanted)
    };
    if let Some(address) = wanted {
        visit(app, id, &address);
    }
}

/// Opens a page in the tab of every account, one after another, the open one first. A page
/// that is the same for all is opened there only, and in another tab once it is looked at.
fn visit_all(app: &Shared, address: &str) {
    let mut ids: Vec<u32> = app.look(|model| model.accounts.iter().map(|account| account.id).collect());
    if ids.is_empty() {
        ids.push(0);
    }
    let open = {
        let mut site = held(&app.site);
        for id in &ids {
            site.tab(*id).next = Some(address.into());
        }
        site.open
    };
    if !wants_login(address) {
        return visit(app, open, address);
    }
    ids.retain(|id| *id != open);
    ids.insert(0, open);
    for id in ids {
        let wanted = {
            let site = held(&app.site);
            site.shown && site.tabs.get(&id).is_some_and(|tab| tab.next.as_deref() == Some(address))
        };
        if !wanted {
            continue;
        }
        let (done, over) = channel::<()>();
        let (own, address) = (app.clone(), address.to_string());
        spawn("visit", move || {
            visit(&own, id, &address);
            drop(done);
        });
        // One that waits for its user does not keep the others waiting.
        let waits =
            || app.look(|model| model.account(id).is_some_and(|account| matches!(account.login, Login::Otp { .. })));
        while over.recv_timeout(Duration::from_millis(100)) == Err(RecvTimeoutError::Timeout) && !waits() {}
    }
}

pub fn choose(app: &Shared, id: u32) {
    if app.look(|model| model.account(id).is_none()) {
        return;
    }
    {
        let mut site = held(&app.site);
        site.open = id;
        site.brief = false;
    }
    follow(app);
}

/// Shows the tab that is the open one by now.
fn follow(app: &Shared) {
    place(app);
    focus(app);
    tell(app);
    open_tab(app);
}

/// The browser that is open, for the buttons of the strip.
fn current(app: &App) -> Option<(Browser, String)> {
    let mut site = held(&app.site);
    site.brief = false;
    let tab = site.tabs.get(&site.open)?;
    Some((tab.browser?, tab.address.clone()))
}

/// The same, for what takes its page away: not while the app is at something on it.
fn free(app: &App) -> Option<Browser> {
    let (browser, _) = current(app)?;
    let open = held(&app.site).open;
    (reply(app, open) != Reply::Yes).then_some(browser)
}

pub fn back(app: &App) {
    if let Some(browser) = free(app) {
        browser.back();
    }
}

pub fn reload(app: &App) {
    if let Some(browser) = free(app) {
        browser.reload();
    }
}

pub fn external(app: &App) {
    if let Some(url) = current(app).and_then(|(_, address)| address.parse().ok()) {
        browser::outside(&url);
    }
}

pub fn visit_link(app: &Shared, id: u32) {
    open(app, At { link: Some(id), ..At::default() });
}

/// Opens the page of the open tab in all the others.
pub fn visit_everywhere(app: &Shared) {
    if let Some((_, address)) = current(app)
        && !address.is_empty()
    {
        visit_all(app, &address);
    }
}

/// Puts the window out of sight. The browsers that a client may need soon stay, and so do
/// those of accounts that could not log in again without the user. The others are let go.
pub fn close(app: &Shared) {
    if let Some(window) = app.handle.get_webview_window(WINDOW) {
        let _ = window.hide();
    }
    let goes: Vec<(u32, Browser)> = app.look(|model| {
        let mut site = held(&app.site);
        site.shown = false;
        site.brief = false;
        for tab in site.tabs.values_mut() {
            tab.next = None;
        }
        let stays = |id: u32, tab: &Tab| {
            let alone = model.account(id).is_some_and(Account::by_itself) && !tab.asks;
            tab.at_work() || model.slot_of(id).is_some() || id != 0 && !alone
        };
        let gone: Vec<u32> = site.tabs.iter().filter(|(id, tab)| !stays(**id, tab)).map(|(id, _)| *id).collect();
        gone.into_iter().filter_map(|id| Some((id, site.tabs.remove(&id)?.browser?))).collect()
    });
    for (_, browser) in &goes {
        browser.close();
    }
    if !goes.is_empty() {
        app.change(|model| {
            for (id, _) in &goes {
                model.set_login(*id, Login::Out);
            }
        });
    }
    place(app);
}

/// Takes the window down after Edge has ended under it, and with it every login there was. The
/// pages that were open come back once their tabs are looked at. This tells which account the
/// user was at, where they were at one.
pub fn let_go(app: &App) -> Option<u32> {
    let _nobody_makes_one = (held(&MAKING), held(&MAKING_WINDOW));
    let window = app.handle.get_webview_window(WINDOW);
    let in_front = window.is_some_and(|window| window::is_in_front(&window));
    let (was_at, browsers) = {
        let mut site = held(&app.site);
        let shown = std::mem::take(&mut site.shown);
        (site.brief, site.strip) = (false, None);
        let mut browsers = Vec::new();
        for tab in site.tabs.values_mut() {
            browsers.extend(tab.browser.take());
            if let Some(notes) = &tab.notes {
                let _ = notes.send(Note::Lost);
            }
            let address = std::mem::take(&mut tab.address);
            if shown && tab.next.is_none() && !address.is_empty() && !at(&address, "/member/") {
                tab.next = Some(address);
            }
            (tab.back, tab.loading, tab.asks, tab.seen_in) = (false, false, false, None);
        }
        ((shown && in_front).then_some(site.open), browsers)
    };
    browsers.into_iter().for_each(Browser::close);
    app.change(|model| {
        let accounts = model.accounts.iter().filter(|account| account.login == Login::In);
        for id in accounts.map(|account| account.id).collect::<Vec<_>>() {
            model.set_login(id, Login::Out);
        }
    });
    window::take_down(app, WINDOW);
    was_at
}

/// Opens the window at the tab of an account.
pub fn open_at(app: &Shared, id: u32) {
    open(app, At { account: Some(id), ..At::default() });
}

/// The browser lets go of a profile a moment after its last window is gone: that is waited for
/// this often, this long each.
const RELEASED: (u32, Duration) = (15, Duration::from_millis(300));

/// Lets go of the browser of an account that is no more, or that is to be logged out. Its
/// profile goes too, with all that the homepage has left in it.
pub fn forget(app: &Shared, id: u32, profile: [u8; 16]) {
    note(app, id, Note::Stop);
    let tab = held(&app.site).tabs.remove(&id);
    if let Some(browser) = tab.and_then(|tab| tab.browser) {
        browser.close();
    }
    let app = app.clone();
    spawn("forget", move || {
        for _ in 0..RELEASED.0 {
            std::thread::sleep(RELEASED.1);
            if tauri::async_runtime::block_on(app.handle.remove_profile(profile)).is_ok() {
                return;
            }
        }
        crate::log::line("a browser profile is still in use, and goes at the next start");
    });
}

/// Lets go of every browser, and of all that the homepage has left in them.
pub fn wipe(app: &App) {
    let tabs = std::mem::take(&mut held(&app.site).tabs);
    for browser in tabs.into_values().filter_map(|tab| tab.browser) {
        browser.close();
    }
    // A profile that is still in use after that goes at the next start.
    for _ in 0..RELEASED.0 {
        if remove_but(app, &[]) {
            break;
        }
        std::thread::sleep(RELEASED.1);
    }
}

/// Removes the profiles that belong to no account: what was left when one could not be
/// removed, or when a run for a guest was cut off.
pub fn clean(app: &App) {
    let known: Vec<[u8; 16]> = app.look(|model| model.accounts.iter().map(|account| account.profile).collect());
    remove_but(app, &known);
}

/// Whether they are all gone.
fn remove_but(app: &App, known: &[[u8; 16]]) -> bool {
    let there = tauri::async_runtime::block_on(app.handle.fetch_profile_identifiers()).unwrap_or_default();
    let others = there.into_iter().filter(|profile| !known.contains(profile));
    // Each is tried, also where one before it is still in use.
    others.filter(|other| tauri::async_runtime::block_on(app.handle.remove_profile(*other)).is_err()).count() == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::news;

    #[test]
    fn the_login_page_knows_where_to_go_on_to() {
        assert_eq!(
            login_page("https://www.gersang.co.kr/news/event.gs?a=1&b=2"),
            "https://www.gersang.co.kr/member/login.gs?returnUrl=www.gersang.co.kr%2Fnews%2Fevent.gs%3Fa%3D1%26b%3D2"
        );
    }

    #[test]
    fn one_goes_round_the_tabs() {
        let mut model = Model::default();
        let ids = ["본캐", "부캐1", "부캐2"].map(|name| model.add_account(name, "id", [0; 16], None).unwrap());
        let mut site = Site { open: ids[1], ..Site::default() };
        let mut turn = |before| {
            site.turn(&model, before);
            site.open
        };
        assert_eq!([turn(false), turn(false), turn(true), turn(true)], [ids[2], ids[0], ids[2], ids[1]]);
        // The tab there is without any account is the only one.
        let mut alone = Site::default();
        alone.turn(&Model::default(), false);
        assert_eq!(alone.open, 0);
    }

    #[test]
    fn a_page_has_the_name_the_user_gave_it() {
        let model = Model::default();
        assert_eq!(called(&model, "https://www.gersang.co.kr/news/event.gs"), "이벤트");
        assert_eq!(called(&model, "https://www.gersang.co.kr/event/2026/a/main.gs"), "이벤트");
        assert_eq!(called(&model, "https://www.gersang.co.kr/mypage/quie.gs"), "마이페이지");
        assert_eq!(called(&model, "https://www.gersang.co.kr/info/item.gs"), "거상 홈페이지");
        assert!(
            wants_login("https://www.gersang.co.kr/event/a") && wants_login("https://www.gersang.co.kr/main/index.gs")
        );
        assert!(!wants_login("https://www.gersang.co.kr/news/notice.gs?GSbid=1001") && !wants_login("https://a.b/"));
    }

    #[test]
    fn the_strip_says_how_every_account_stands() {
        let mut model = Model::default();
        for name in ["본캐", "부캐1", "창고"] {
            model.add_account(name, "id", [0; 16], None);
        }
        let ids: Vec<u32> = model.accounts.iter().map(|account| account.id).collect();
        model.accounts[0].login = Login::In;
        model.accounts[1].login = Login::Otp { wrong: false };
        let mut site = Site::default();
        site.settle(&model);
        site.tab(ids[0]).address = "https://www.gersang.co.kr/news/event.gs".into();
        let view = site.view(&model);
        let notes: Vec<_> = view.tabs.iter().map(|tab| (tab.note.as_str(), tab.state)).collect();
        assert_eq!(notes, [("이벤트", "page"), ("OTP 입력 필요", "waiting"), ("로그인 필요", "waiting")]);
        assert_eq!((view.open, view.same), (ids[0], false));
        // A page that is the same for everybody can be read without a login.
        for id in &ids {
            site.tab(*id).next = Some(news::NOTICES.into());
        }
        let view = site.view(&model);
        assert_eq!((view.tabs[2].note.as_str(), view.same), ("공지사항", true));
        assert_eq!(Site::default().view(&Model::default()).tabs[0].name, "등록된 계정 없음");
    }
}
