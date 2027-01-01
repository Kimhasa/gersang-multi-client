//! Starting the app when the user signs in to Windows. Windows does not start a program that
//! asks for administrator rights from the list of programs it starts at sign-in, so the app is
//! put down as a task of the task scheduler, which gives it the rights without asking.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs, io};

use windows_sys::Win32::Foundation::MAX_PATH;
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

/// Runs the scheduler's program without a window of its own.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Where the programs of Windows are. Windows is asked and not the environment, which any
/// program of the user can change for one with the rights of an administrator.
fn system() -> PathBuf {
    let mut units = [0; MAX_PATH as usize];
    // SAFETY: Windows writes no more than it is told there is room for.
    let length = unsafe { GetSystemDirectoryW(units.as_mut_ptr(), MAX_PATH) } as usize;
    match units.get(..length) {
        Some(name) if length > 0 => OsString::from_wide(name).into(),
        _ => PathBuf::from(r"C:\Windows\System32"),
    }
}

fn scheduler() -> Command {
    let mut command = Command::new(system().join("schtasks.exe"));
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

/// The name of the user as the task scheduler knows them.
fn user() -> Option<String> {
    let name = env::var("USERNAME").ok().filter(|name| !name.is_empty())?;
    Some(match env::var("USERDOMAIN").ok().filter(|domain| !domain.is_empty()) {
        Some(domain) => format!(r"{domain}\{name}"),
        None => name,
    })
}

/// `text` as it stands inside an XML file.
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The task: `program` with `argument`, when `user` signs in, on battery too, for as long as
/// it runs, and never a second one beside it.
fn task(program: &Path, argument: &str, user: &str, with_rights: bool) -> String {
    let (program, argument, user) = (escaped(&program.to_string_lossy()), escaped(argument), escaped(user));
    let level = if with_rights { "HighestAvailable" } else { "LeastPrivilege" };
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>{level}</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>{program}</Command><Arguments>{argument}</Arguments></Exec></Actions>
</Task>
"#
    )
}

/// Has Windows start `program` with `argument` when the user signs in, under the name `name`.
/// The task is written into `scratch` for a moment: a folder in which nobody else can change
/// it, where it is given rights.
pub fn on(name: &str, program: &Path, argument: &str, with_rights: bool, scratch: &Path) -> io::Result<()> {
    let user = user().ok_or_else(|| io::Error::other("the user has no name"))?;
    let file = scratch.join("startup-task.xml");
    let units =
        std::iter::once(0xFEFF).chain(task(program, argument, &user, with_rights).encode_utf16().collect::<Vec<_>>());
    fs::write(&file, units.flat_map(u16::to_le_bytes).collect::<Vec<u8>>())?;
    let done = scheduler().args(["/Create", "/F", "/TN", name, "/XML"]).arg(&file).output();
    let _ = fs::remove_file(&file);
    finished(&done?)
}

/// Takes that back.
pub fn off(name: &str) -> io::Result<()> {
    if !is_on(name) {
        return Ok(());
    }
    finished(&scheduler().args(["/Delete", "/F", "/TN", name]).output()?)
}

/// Whether Windows has such a task.
pub fn is_on(name: &str) -> bool {
    scheduler().args(["/Query", "/TN", name]).output().is_ok_and(|output| output.status.success())
}

fn finished(output: &std::process::Output) -> io::Result<()> {
    if output.status.success() {
        return Ok(());
    }
    Err(io::Error::other(format!("the task scheduler said {}", output.status)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_with_signs_xml_knows_stays_one_path() {
        let text = task(Path::new(r"D:\A & B\<app>.exe"), "--tray", r"PC\user", true);
        assert!(text.contains(r"<Command>D:\A &amp; B\&lt;app&gt;.exe</Command>"));
        assert!(text.contains("<RunLevel>HighestAvailable</RunLevel>"));
    }

    #[test]
    fn the_scheduler_is_where_windows_is() {
        assert!(system().join("schtasks.exe").is_file());
    }

    #[test]
    fn a_task_that_was_never_made_is_off() {
        assert!(!is_on("gersang-multi-client-no-such-task"));
        off("gersang-multi-client-no-such-task").unwrap();
    }
}
