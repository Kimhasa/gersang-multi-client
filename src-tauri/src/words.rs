//! Why something was not done with the game's files, in the words of the app. The engine says
//! it in a form a program can act on; here it becomes what a card or the band shows, and what
//! stands over it in full.

use gmc_engine::{Broken, InUse, Overlap, Reason, Refusal};
use gmc_game::ServerError;

use crate::model::{CLIENTS, Why};
use crate::view::amount;

/// How many files are named before the rest is only counted.
const NAMED: usize = 10;

pub const HELD: &str = "다른 프로그램에서 파일 사용 중";
const OFFICIAL: &str = "공식 실행기로 패치 필요";

fn slots(slots: &[gmc_engine::Slot]) -> String {
    slots.iter().map(|slot| CLIENTS[slot.index()]).collect::<Vec<_>>().join(", ")
}

/// The first of `files`, one under another, and how many more there are.
pub fn list<'a>(files: impl IntoIterator<Item = &'a str>) -> String {
    let files: Vec<&str> = files.into_iter().collect();
    let mut list = files.iter().take(NAMED).copied().collect::<Vec<_>>().join("\n");
    if files.len() > NAMED {
        list += &format!("\n외 {}개", files.len() - NAMED);
    }
    list
}

/// What is said of files that something has taken away.
pub fn gone(count: usize) -> String {
    format!("파일 {count}개 없음")
}

pub fn gone_list<'a>(files: impl IntoIterator<Item = &'a str>) -> String {
    list(files) + "\n백신 프로그램의 차단 기록 확인 필요"
}

/// A path as Windows writes it.
pub fn path(path: &gmc_game::GamePath) -> String {
    path.to_string().replace('/', "\\")
}

pub fn why(reason: &Reason) -> Why {
    let (short, full) = match reason {
        Reason::Server(why) => return server(why),
        Reason::NotReady => ("서버 패치 준비 중", "서버에 패치 파일이 모두 등록된 후 다시 시도".into()),
        Reason::DamagedPatch { path: file } => ("서버 패치 파일 손상", path(file)),
        Reason::MissingPatches { version } => {
            ("이전 패치 파일 없음", format!("버전 {version} 이후의 패치 파일이 서버에 없음\n{OFFICIAL}"))
        }
        Reason::TooOld { version } => ("오래된 게임 버전", format!("버전 {version}에서 패치 불가\n게임 설치 필요")),
        Reason::NewerThanServer { version, latest } => {
            ("서버보다 높은 게임 버전", format!("게임 버전 {version}\n서버 버전 {latest}"))
        }
        Reason::NoFolder { drive: true } => ("드라이브 없음", String::new()),
        Reason::NoFolder { drive: false } => ("폴더 없음", String::new()),
        Reason::NotAClient { missing } => ("게임 폴더 아님", format!("{} 없음", missing.replace('/', "\\"))),
        Reason::VersionUnreadable => ("게임 버전 확인 불가", String::new()),
        Reason::Refused(why) => return refusal(why),
        Reason::Broken(why) => return broken(why),
        Reason::PathTooLong { path } => ("폴더 경로 길이 초과", path.display().to_string()),
        Reason::CaseSensitive { folder } => ("대소문자 구분 폴더 사용 불가", folder.display().to_string()),
        Reason::LinkInside { path: file } => ("폴더 안에 링크 있음", path(file)),
        Reason::UnknownKind { path: file, .. } => ("알 수 없는 파일 있음", path(file)),
        Reason::InTheWay { path: file } => ("같은 이름의 파일 또는 폴더 있음", path(file)),
        Reason::SameFile { path: file } => ("중복된 파일 있음", path(file)),
        Reason::NotWritable { .. } => ("쓰기 권한 없음", String::new()),
        Reason::FileSystem { name } => ("NTFS 드라이브 필요", format!("현재 드라이브 형식 {name}")),
        Reason::NotEnoughSpace { drive, needed, free } => {
            let full = format!("{} 필요\n{} 여유 공간 {}", amount(*needed), drive.display(), amount(*free));
            return Why::new(format!("여유 공간 {} 부족", amount(needed.saturating_sub(*free))), full);
        }
        Reason::Disk { code, .. } => return disk(*code),
        Reason::InUse(what) => return in_use(what),
        Reason::Held { path: file } => (HELD, path(file)),
        Reason::Busy { .. } => ("다른 작업 진행 중", String::new()),
        Reason::MainFirst => ("본클 패치 후 진행", String::new()),
        Reason::MainMustBeOff => ("본클 종료 필요", String::new()),
        Reason::Leftover { path } => {
            ("이전 패치 파일 삭제 실패", format!("PC 재시작 후 다시 시도\n{}", path.display()))
        }
        Reason::NewerApp => ("앱 업데이트 필요", "더 높은 버전의 앱에서 진행한 작업이 남아 있음".into()),
        Reason::ChangedOutside => {
            ("게임 파일 검사 필요", "중단된 패치 이후 다른 프로그램에서 게임 파일을 변경함".into())
        }
        Reason::NotRestored(inner) => {
            let inner = why(inner);
            let full = if inner.full.is_empty() { inner.short } else { format!("{}\n{}", inner.short, inner.full) };
            ("패치 이전 상태로 복원 실패", full)
        }
        Reason::Incomplete { paths } => {
            let paths: Vec<String> = paths.iter().map(path).collect();
            return Why::new(gone(paths.len()), gone_list(paths.iter().map(String::as_str)));
        }
        Reason::Taken { path: file } => ("게임 파일 삭제됨", gone_list([path(file).as_str()])),
        Reason::Stopped => ("작업 중단", String::new()),
        Reason::Internal(_) => ("앱 오류", "앱 재시작 후 다시 시도".into()),
    };
    Why::new(short, full)
}

fn server(why: &ServerError) -> Why {
    let (short, full) = match why {
        ServerError::NoAnswer(_) => ("서버 응답 없음", "인터넷 연결 상태 확인 후 다시 시도"),
        ServerError::Certificate(_) => ("서버 보안 인증서 오류", "PC 날짜와 시간 확인 후 다시 시도"),
        ServerError::NotThere => ("서버에 패치 파일 없음", ""),
        ServerError::Changed => ("서버 패치 파일 변경", "다운로드 중 서버의 패치 파일이 변경됨\n다시 시도 필요"),
        ServerError::Odd(_) => ("서버 응답 오류", "패치 서버가 아닌 곳에서 응답함\n인터넷 연결 상태 확인 후 다시 시도"),
        ServerError::UnknownForm { .. } => ("지원하지 않는 패치 형식", OFFICIAL),
        ServerError::Stopped => ("작업 중단", ""),
    };
    Why::new(short, full)
}

/// What an error of the file system comes to, by the number Windows has for it.
fn disk(code: i32) -> Why {
    let short = match code {
        // Access denied: for a file of the game that is most often one held by a guard.
        5 => "파일 접근 거부",
        // Sharing and lock violations.
        32 | 33 => HELD,
        // The disk is full.
        39 | 112 => "여유 공간 부족",
        // Bad data, a bad sector, a damaged file, an error of the device.
        23 | 27 | 1117 | 1392 | 1393 => "드라이브 오류",
        // The device is not ready, is gone or was unplugged.
        3 | 21 | 55 | 1167 => "드라이브 연결 확인 필요",
        // A protection against viruses has taken the file.
        225 | 226 => "백신 프로그램에서 파일 차단",
        _ => "파일 작업 실패",
    };
    Why::new(short, if code == 0 { String::new() } else { format!("Windows 오류 코드 {code}") })
}

fn in_use(what: &InUse) -> Why {
    if !what.clients.is_empty() {
        return Why::just(format!("{} 종료 필요", slots(&what.clients)));
    }
    let others: Vec<String> = what.others.iter().map(|folder| folder.display().to_string()).collect();
    Why::new("실행 중인 게임 종료 필요", list(others.iter().map(String::as_str)))
}

/// Why a folder the user picked is not used.
pub fn refusal(why: &Refusal) -> Why {
    let (short, full) = match why {
        Refusal::NotAPath => ("사용할 수 없는 경로", String::new()),
        Refusal::BadName { part } => ("사용할 수 없는 폴더 이름", part.clone()),
        Refusal::DriveRoot => ("드라이브 최상위 폴더 사용 불가", String::new()),
        Refusal::NoDrive => ("드라이브 없음", String::new()),
        Refusal::NoParent => ("상위 폴더 없음", String::new()),
        Refusal::TooLong => ("폴더 경로 길이 초과", String::new()),
        Refusal::Network => ("네트워크 드라이브 사용 불가", String::new()),
        Refusal::Synced => ("클라우드 동기화 폴더 사용 불가", String::new()),
        Refusal::OtherClient { slot, how } => return Why::just(overlap(slot.index(), *how)),
        Refusal::Link => ("링크 폴더 사용 불가", String::new()),
    };
    Why::new(short, full)
}

pub fn overlap(slot: usize, how: Overlap) -> String {
    let name = CLIENTS[slot];
    match how {
        Overlap::Same => format!("{name} 폴더"),
        Overlap::Inside => format!("{name} 폴더 내부"),
        Overlap::Around => format!("{name} 폴더 포함"),
    }
}

/// What is wrong with a client's folder.
pub fn broken(why: &Broken) -> Why {
    let (short, full) = match why {
        Broken::Unfinished => ("생성 중단된 폴더", String::new()),
        Broken::HalfDeleted => ("삭제 중단된 폴더", String::new()),
        Broken::CutOff => ("중단된 패치 정리 필요", String::new()),
        Broken::ChangedOutside => {
            ("게임 파일 검사 필요", "중단된 패치 이후 다른 프로그램에서 게임 파일을 변경함".into())
        }
        Broken::NewerApp => ("앱 업데이트 필요", "더 높은 버전의 앱에서 진행한 작업이 남아 있음".into()),
        Broken::Unreadable { code } => ("폴더 읽기 실패", format!("Windows 오류 코드 {code}")),
        Broken::LinkInside { path: folder } => ("본클 폴더 안에 링크 있음", path(folder)),
        Broken::LinkLost { path: folder } => ("본클 폴더 연결 끊김", path(folder)),
        Broken::LinkedWhole { path: folder } => {
            ("클라 전용 폴더 없음", format!("{} 폴더가 본클 폴더로 연결됨", path(folder)))
        }
        Broken::MainGone => ("본클 폴더 없음", String::new()),
        Broken::Mixed { path: folder } => ("본클 폴더 연결 일부 누락", path(folder)),
        Broken::VersionUnreadable => ("게임 버전 확인 불가", String::new()),
        Broken::Missing { what } => ("게임 파일 없음", what.replace('/', "\\")),
        Broken::OldLayout => ("이전 방식의 클라 폴더", "폴더 삭제 후 클라 생성 필요".into()),
        Broken::NotOurs => ("알 수 없는 작업 폴더 있음", String::new()),
    };
    Why::new(short, full)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gmc_engine::Slot;
    use std::path::PathBuf;

    #[test]
    fn a_client_in_the_way_is_named() {
        let words = why(&Reason::InUse(InUse { clients: vec![Slot::Main, Slot::Third], ..InUse::default() }));
        assert_eq!(words, Why::just("본클, 3클 종료 필요"));
        let words = why(&Reason::InUse(InUse { unknown: true, ..InUse::default() }));
        assert_eq!(words.short, "실행 중인 게임 종료 필요");
    }

    #[test]
    fn what_is_missing_on_a_drive_is_said_in_its_own_size() {
        let reason = Reason::NotEnoughSpace { drive: PathBuf::from(r"D:\"), needed: 5 << 30, free: 3 << 30 };
        assert_eq!(why(&reason), Why::new("여유 공간 2.0 GB 부족", "5.0 GB 필요\nD:\\ 여유 공간 3.0 GB"));
    }

    #[test]
    fn what_kept_a_folder_from_being_put_back_is_said_too() {
        let inner = Reason::Disk { code: 32, what: "x".into() };
        let words = why(&Reason::NotRestored(Box::new(inner)));
        assert_eq!(words.full, "다른 프로그램에서 파일 사용 중\nWindows 오류 코드 32");
    }

    #[test]
    fn a_file_that_was_taken_is_named_with_where_to_look() {
        let file = gmc_game::GamePath::new("Online/a.dll").unwrap();
        let words = why(&Reason::Taken { path: file });
        assert_eq!(words, Why::new("게임 파일 삭제됨", "Online\\a.dll\n백신 프로그램의 차단 기록 확인 필요"));
    }

    #[test]
    fn a_long_list_is_cut_and_counted() {
        let files: Vec<String> = (0..12).map(|n| format!("a{n}")).collect();
        let words = list(files.iter().map(String::as_str));
        assert_eq!(words.lines().count(), 11);
        assert!(words.ends_with("외 2개"));
        assert_eq!(list(["a", "b"]), "a\nb");
    }
}
