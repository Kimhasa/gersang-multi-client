//! A word to the user in the corner of the screen, for when the window is away.

use std::path::Path;
use std::sync::Mutex;

use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::core::{HSTRING, IInspectable};
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

/// Windows forgets what a click does once nobody holds the notification any more.
static LAST: Mutex<Option<ToastNotification>> = Mutex::new(None);

/// Tells Windows what the notifications of `id` are headed with. Without that it shows none of
/// a program that is on no start menu.
pub fn introduce(id: &str, name: &str, icon: &Path) -> std::io::Result<()> {
    let (place, _) =
        RegKey::predef(HKEY_CURRENT_USER).create_subkey(format!(r"Software\Classes\AppUserModelId\{id}"))?;
    place.set_value("DisplayName", &name)?;
    place.set_value("IconUri", &icon.to_string_lossy().as_ref())
}

/// `text` as it stands inside an XML file.
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn layout(title: &str, text: &str) -> String {
    let (title, text) = (escaped(title), escaped(text));
    format!(
        r#"<toast><visual><binding template="ToastGeneric"><text>{title}</text><text>{text}</text></binding></visual></toast>"#
    )
}

/// Shows a notification in the name of `id`, in place of the one before. `clicked` is called on
/// a thread of Windows. Nobody learns whether it was seen: the user may have turned them off.
pub fn show(id: &str, title: &str, text: &str, clicked: impl Fn() + Send + 'static) -> windows::core::Result<()> {
    let content = XmlDocument::new()?;
    content.LoadXml(&HSTRING::from(layout(title, text)))?;
    let toast = ToastNotification::CreateToastNotification(&content)?;
    toast.SetTag(&HSTRING::from("last"))?;
    toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, _| {
        clicked();
        Ok(())
    }))?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(id))?.Show(&toast)?;
    *LAST.lock().unwrap_or_else(|broken| broken.into_inner()) = Some(toast);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_can_read_what_a_notification_is_made_of() {
        let content = XmlDocument::new().unwrap();
        content.LoadXml(&HSTRING::from(layout("A & B <\"C\">", "새 버전 0.2.0"))).unwrap();
        let texts = content.GetElementsByTagName(&HSTRING::from("text")).unwrap();
        let text = |at| texts.Item(at).unwrap().InnerText().unwrap().to_string();
        assert_eq!((text(0), text(1)), ("A & B <\"C\">".into(), "새 버전 0.2.0".into()));
    }
}
