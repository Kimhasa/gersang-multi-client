//! Newer versions of the app itself. The page the app is published on says which version is the
//! newest and where its installer is. It is downloaded when the user says so, and started when
//! they say so again: it puts the new version in the place of this one and starts that.
//!
//! The app runs with administrator rights, and so does what it starts. So the installer has to
//! be signed with the key of this app, for the very version it is offered as, and it waits in
//! the folder of the app: nobody without those rights can put another in its place there.

use std::io::Read;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use std::{collections::HashMap, fs};

use data_encoding::BASE64;
use gmc_desktop::{given, shell, toast};
use minisign_verify::{PublicKey, Signature};
use serde::Deserialize;
use tauri::Manager;

use crate::app::{App, Shared, held, safely, spawn};
use crate::model::{AppUpdate, AppUpdateState, Pc};
use crate::{NAME, log, window};

/// What the page of the app says of its newest version.
const LATEST: &str = "https://github.com/Kimhasa/gersang-multi-client/releases/latest/download/latest.json";
/// Where the installers are. One that is said to be anywhere else is not asked for.
const INSTALLERS: &str = "https://github.com/Kimhasa/gersang-multi-client/releases/download/";
/// What every installer is signed with. The other half of this key is not in this project: whoever
/// has it can put anything on the PCs this app is on.
const KEY: &str = "RWQtxm/aWX7nexQapx3XifLJQA4IsUZBOowHuTYRNTwNnF2utryCCxX7";
/// How soon after the start it is asked, how often after that, and how soon again where there was
/// no answer.
const FIRST: Duration = Duration::from_secs(5);
const EVERY: Duration = Duration::from_secs(6 * 3600);
const AGAIN: Duration = Duration::from_secs(1800);
/// How long an answer and a download may take, and how large the two may be.
const ANSWERS: Duration = Duration::from_secs(15);
const DOWNLOADS: Duration = Duration::from_secs(900);
const LONGEST: u64 = 64 << 10;
const LARGEST: u64 = 200 << 20;
/// The name the installer waits under, in the folder of the app.
const INSTALLER: &str = "update.exe";

/// A version of the app: its three numbers.
type Version = [u32; 3];

#[derive(Clone, Debug, PartialEq, Eq)]
struct Offer {
    version: Version,
    installer: String,
    signature: String,
}

#[derive(Default)]
pub struct Update {
    offer: Mutex<Option<Offer>>,
    /// The user wants the new version started as soon as this one has ended.
    restarts: AtomicBool,
}

fn named(version: Version) -> String {
    version.map(|part| part.to_string()).join(".")
}

/// The version `text` names, and nothing where it is anything but three plain numbers.
fn version(text: &str) -> Option<Version> {
    let mut parts = text.trim_start_matches('v').split('.').map(|part| {
        let plain = !part.is_empty() && part.len() <= 5 && part.bytes().all(|digit| digit.is_ascii_digit());
        plain.then(|| part.parse().ok()).flatten()
    });
    let version = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(version)
}

fn own_version() -> Version {
    version(env!("CARGO_PKG_VERSION")).expect("the version of this project is three numbers")
}

/// What `page` offers to who has the version `own`: a newer one, or nothing.
fn offered(page: &str, own: Version, installers: &str) -> Result<Option<Offer>, String> {
    #[derive(Deserialize)]
    struct Page {
        version: String,
        platforms: HashMap<String, Platform>,
    }
    #[derive(Deserialize)]
    struct Platform {
        url: String,
        signature: String,
    }
    let mut page: Page = serde_json::from_str(page).map_err(|why| why.to_string())?;
    let version = version(&page.version).ok_or("a version that is not three numbers")?;
    if version <= own {
        return Ok(None);
    }
    let Platform { url, signature } = page.platforms.remove("windows-x86_64").ok_or("no installer for Windows")?;
    if !url.starts_with(installers) {
        return Err("an installer from somewhere else".into());
    }
    Ok(Some(Offer { version, installer: url, signature }))
}

/// Whether `installer` was signed with `key`, as the one of the version that is offered: an old
/// one that is offered as a new one has a good signature as well.
fn check(installer: &[u8], offer: &Offer, key: &str) -> Result<(), String> {
    let key = PublicKey::from_base64(key).map_err(|why| why.to_string())?;
    let signature = BASE64.decode(offer.signature.trim().as_bytes()).map_err(|why| why.to_string())?;
    let signature = String::from_utf8(signature).map_err(|why| why.to_string())?;
    let signature = Signature::decode(&signature).map_err(|why| why.to_string())?;
    key.verify(installer, &signature, false).map_err(|why| why.to_string())?;
    let signed = signature.trusted_comment().split('\t').find_map(|part| part.strip_prefix("version:"));
    if signed.and_then(version) != Some(offer.version) {
        return Err("it is signed as another version".into());
    }
    Ok(())
}

fn key() -> String {
    given("GMC_UPDATE_KEY").unwrap_or_else(|| KEY.into())
}

fn agent(most: Duration) -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    let tls = TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier);
    ureq::Agent::config_builder().timeout_global(Some(most)).tls_config(tls.build()).build().into()
}

fn ask() -> Result<Option<Offer>, String> {
    let (page, installers) = match given("GMC_UPDATE") {
        Some(place) => (format!("{place}/latest.json"), format!("{place}/")),
        None => (LATEST.into(), INSTALLERS.into()),
    };
    let mut answer = match agent(ANSWERS).get(&page).call() {
        Ok(answer) => answer,
        // Nothing has been published yet.
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        Err(why) => return Err(why.to_string()),
    };
    let page = answer.body_mut().with_config().limit(LONGEST).read_to_string().map_err(|why| why.to_string())?;
    offered(&page, own_version(), &installers)
}

/// The file the installer waits in.
fn place(app: &App) -> Option<PathBuf> {
    let folder = match given("GMC_UPDATE") {
        Some(_) => app.store(|store| store.folder().to_owned()),
        None => std::env::current_exe().ok()?.parent()?.to_owned(),
    };
    Some(folder.join(INSTALLER))
}

/// Asks for a newer version now and then, for as long as the app runs.
pub fn watch(app: &Shared) {
    // What is being worked on is newer than anything that is published.
    if cfg!(debug_assertions) && given("GMC_UPDATE").is_none() {
        return;
    }
    let app = app.clone();
    spawn("update", move || {
        std::thread::sleep(FIRST);
        // The installer this version came with. It has started the app as the last thing it did.
        if let Some(used) = place(&app) {
            let _ = fs::remove_file(used);
        }
        let mut said = None;
        loop {
            let answer = safely(ask).unwrap_or_else(|| Err("a mistake".into()));
            let answered = answer.is_ok();
            match answer {
                Ok(offer) => {
                    let news = take(&app, offer);
                    if news.is_some() && news != said {
                        said = news;
                        tell(&app, &said.map(named).unwrap_or_default());
                    }
                }
                Err(why) => log::line(&format!("a newer version could not be asked for: {why}")),
            }
            std::thread::sleep(if answered { EVERY } else { AGAIN });
        }
    });
}

/// Takes over what is offered now, and gives the version if the user is to be told of it. What
/// is being downloaded or has been stays as it is.
fn take(app: &App, offer: Option<Offer>) -> Option<Version> {
    app.change(|model| {
        let state = model.update.as_ref().map(|update| update.state);
        if matches!(state, Some(AppUpdateState::Downloads(_) | AppUpdateState::Ready)) {
            return None;
        }
        let version = offer.as_ref().map(|offer| offer.version);
        let name = version.map(named);
        if model.update.as_ref().map(|update| &update.version) != name.as_ref() {
            model.update = name.map(|version| AppUpdate { version, state: AppUpdateState::Offered });
        }
        *held(&app.update.offer) = offer;
        version
    })
}

/// Tells the user of the newer version while the window is away. While it is there, the mark on
/// it says the same.
fn tell(app: &Shared, version: &str) {
    if !app.look(|model| model.pc == Some(Pc::Home) && model.settings().notify) {
        return;
    }
    let own = app.handle.get_webview_window(window::MAIN);
    let away = own.is_none_or(|own| !own.is_visible().unwrap_or(true) || own.is_minimized().unwrap_or(false));
    if !away {
        return;
    }
    let id = &app.handle.config().identifier;
    let icon = app.store(|store| store.folder().join(crate::store::ICON));
    let done = fs::write(&icon, include_bytes!("../icons/128x128.png"))
        .and_then(|()| toast::introduce(id, NAME, &icon))
        .map_err(|why| why.to_string());
    let handle = app.handle.clone();
    let shown = done.and_then(|()| {
        toast::show(id, "앱 업데이트", &format!("새 버전 {version} 설치 가능"), move || {
            window::bring_back(&handle)
        })
        .map_err(|why| why.to_string())
    });
    if let Err(why) = shown {
        log::line(&format!("no word of the newer version: {why}"));
    }
}

/// The one button there is for it: downloads the newer version, and once it is there, ends the
/// app for it.
pub fn press(app: &Shared) {
    let ready = app.change(|model| {
        let update = model.update.as_mut()?;
        let ready = match update.state {
            AppUpdateState::Offered | AppUpdateState::Failed => false,
            AppUpdateState::Ready => true,
            AppUpdateState::Downloads(_) => return None,
        };
        if !ready {
            update.state = AppUpdateState::Downloads(0);
        }
        Some(ready)
    });
    let Some(ready) = ready else { return };
    let app = app.clone();
    spawn("update", move || {
        let done = safely(|| if ready { still_there(&app) } else { download(&app) });
        match done.unwrap_or_else(|| Err("a mistake".into())) {
            Ok(()) if ready => {
                app.update.restarts.store(true, Ordering::SeqCst);
                crate::end(&app);
            }
            Ok(()) => state(&app, AppUpdateState::Ready),
            Err(why) => {
                log::line(&format!("the newer version was not made ready: {why}"));
                state(&app, AppUpdateState::Failed);
            }
        }
    });
}

/// The app must not end for an installer that has been taken away since, as by a virus scanner.
fn still_there(app: &App) -> Result<(), String> {
    let offer = held(&app.update.offer).clone().ok_or("nothing is offered")?;
    let installer = fs::read(place(app).ok_or("the app has no folder")?).map_err(|why| why.to_string())?;
    check(&installer, &offer, &key())
}

fn state(app: &App, state: AppUpdateState) {
    app.change(|model| {
        if let Some(update) = &mut model.update {
            update.state = state;
        }
    });
}

fn download(app: &App) -> Result<(), String> {
    let offer = held(&app.update.offer).clone().ok_or("nothing is offered")?;
    let mut answer = agent(DOWNLOADS).get(&offer.installer).call().map_err(|why| why.to_string())?;
    let size = answer.body().content_length().unwrap_or(0);
    let mut body = answer.body_mut().with_config().limit(LARGEST).reader();
    let mut installer = Vec::with_capacity(size.min(LARGEST) as usize);
    let mut part = vec![0; 64 << 10];
    let mut told = 0;
    loop {
        let length = body.read(&mut part).map_err(|why| why.to_string())?;
        if length == 0 {
            break;
        }
        installer.extend_from_slice(&part[..length]);
        let percent = (installer.len() as u64 * 100).checked_div(size).unwrap_or(0).min(99) as u8;
        if percent != told {
            told = percent;
            state(app, AppUpdateState::Downloads(percent));
        }
    }
    check(&installer, &offer, &key())?;
    let place = place(app).ok_or("the app has no folder")?;
    fs::write(place, installer).map_err(|why| why.to_string())
}

/// Starts the installer of the newer version if the user has asked for it, as the last thing the
/// app does: `/P` shows how far it is and asks nothing, `/R` starts the app again.
pub fn finish(app: &App) -> bool {
    if !app.update.restarts.load(Ordering::SeqCst) {
        return false;
    }
    let started = place(app).ok_or_else(|| "the app has no folder".into());
    match started.and_then(|installer| shell::start(&installer, "/P /UPDATE /R")) {
        Ok(()) => true,
        Err(why) => {
            log::line(&format!("the newer version was not installed: {why}"));
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Made with `tauri signer`, by a key that was thrown away.
    const TEST_KEY: &str = "RWTwWlK566b2aUe5BuTijEYZXooD50/5ZNuhKssqgPwhVsCt/RAe8JxQ";
    const SIGNED: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVUd1dsSzU2NmIyYWVDTzFoMlVCS2lTOEVlNWo5SFhENlptYlFCUjVJZHNxQ1kzZHFhbEs0aisyMURpdXpaeVNyaFIxcG1ibEJlREVNV0RlcnQ2MjZzOGdqMC9XRGxMa0FRPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk4NzM3Mjc3CWZpbGU6aW5zdGFsbGVyLmV4ZQl2ZXJzaW9uOjAuMi4wCkM0YzJHZE1EcTNaVWxGd1hhVTIyQk0rUzhEOWxHanBHMGdOYWVVZ0krd1AwZ0VobkgrbW11NElGaHB2TXdwalZMZ3RJYWpVczAwT1FFZzNJcFJFaUNRPT0K";
    const SIGNED_FOR_NO_VERSION: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVUd1dsSzU2NmIyYWFIMkFNSUV5b0NnTWNvdFdoVGdBVEJ3N3paWWtKWHdtOFVmaXRTV09MZHJQQ2tWTWRQbEt4TDlEZmJkWFN1MWozUjVRNm5taDVrQVh4ZUo2TGVLOGdvPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk4NzM3Mjc3CWZpbGU6b2xkZXIuZXhlCkFqQjNTbCtzV3RRaUJBdkpGanVTQml4bThMc3ZkVXEwR3Q0WFRrN0xOZlJ0V1VVT0Z0VmtudW0vTlhyZUEwMk1NRjdKdGllR3NqelJHVjIvdDdqWEJRPT0K";
    const PLACE: &str = "https://example.com/download/";

    fn page(version: &str, url: &str) -> String {
        format!(r#"{{"version":"{version}","platforms":{{"windows-x86_64":{{"url":"{url}","signature":"S"}}}}}}"#)
    }

    #[test]
    fn a_version_is_three_numbers() {
        assert_eq!(version("0.2.0"), Some([0, 2, 0]));
        assert_eq!(version("v1.20.300"), Some([1, 20, 300]));
        for text in ["", "1.2", "1.2.3.4", "1.2.x", "1.2.3-beta", "1..3", "1.2.+3", "1.2.123456", " 1.2.3"] {
            assert_eq!(version(text), None, "{text}");
        }
        assert!(version("0.10.0") > version("0.9.9"));
    }

    #[test]
    fn only_a_newer_version_is_offered() {
        let url = format!("{PLACE}v0.2.0/setup.exe");
        let ask = |own| offered(&page("0.2.0", &url), own, PLACE).unwrap();
        assert_eq!(ask([0, 1, 9]), Some(Offer { version: [0, 2, 0], installer: url.clone(), signature: "S".into() }));
        assert_eq!(ask([0, 2, 0]), None);
        assert_eq!(ask([0, 2, 1]), None);
    }

    #[test]
    fn a_page_that_is_something_else_offers_nothing() {
        let own = [0, 1, 0];
        for page in [
            String::new(),
            "<html>".into(),
            "{}".into(),
            page("new", PLACE),
            page("0.2.0", "https://example.org/download/setup.exe"),
            page("0.2.0", PLACE).replace("windows-x86_64", "darwin-aarch64"),
        ] {
            assert!(offered(&page, own, PLACE).is_err(), "{page}");
        }
    }

    #[test]
    fn the_key_of_this_app_is_one() {
        assert!(PublicKey::from_base64(KEY).is_ok());
    }

    #[test]
    fn an_installer_is_the_one_that_was_signed_for_the_version_offered() {
        let offer = |version, signature: &str| Offer { version, installer: PLACE.into(), signature: signature.into() };
        let right = offer([0, 2, 0], SIGNED);
        assert_eq!(check(b"an installer", &right, TEST_KEY), Ok(()));
        assert!(check(b"an Installer", &right, TEST_KEY).is_err(), "it was changed");
        assert!(check(b"", &right, TEST_KEY).is_err());
        assert!(check(b"an installer", &offer([0, 3, 0], SIGNED), TEST_KEY).is_err(), "it is an older one");
        assert!(check(b"an installer", &offer([0, 2, 0], SIGNED_FOR_NO_VERSION), TEST_KEY).is_err());
        assert!(check(b"an installer", &offer([0, 2, 0], "bm90aGluZw=="), TEST_KEY).is_err());
        assert!(check(b"an installer", &offer([0, 2, 0], "?"), TEST_KEY).is_err());
        let other = "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3";
        assert!(check(b"an installer", &right, other).is_err(), "it is somebody else's key");
    }
}
