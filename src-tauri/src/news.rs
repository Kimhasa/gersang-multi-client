//! The notices and the events of the game's homepage. Its pages are read as anyone's browser
//! gets them, with nothing of the user in the request.

use std::time::Duration;

use serde::Serialize;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use crate::app::{Shared, safely, spawn};
use crate::browser::homepage;
use crate::day::Day;

const HOMEPAGE: &str = "https://www.gersang.co.kr";
pub const NOTICES: &str = "https://www.gersang.co.kr/news/notice.gs?GSbid=1001";
pub const EVENTS: &str = "https://www.gersang.co.kr/news/event.gs";
/// How many of each the window has room for.
const SHOWN: usize = 5;
/// An event that ends later than this has no end worth saying.
const FAR_AWAY: i64 = 3650;
/// How often the news are looked at, and how soon after the homepage did not answer.
const LOOK: Duration = Duration::from_secs(1800);
const LOOK_AGAIN: Duration = Duration::from_secs(60);
/// The list of the notices is the longest of the pages, with 170 KB.
const LONGEST: u64 = 2 << 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    #[default]
    Asking,
    Ready,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: u32,
    /// "12.29" of a notice, "~ 1.7" of an event.
    pub date: String,
    pub title: String,
    pub url: String,
    /// "오늘 종료", "3일 남음". Empty where nothing is to be said.
    pub due: String,
    pub due_tone: &'static str,
    /// Whether it was put up today.
    pub fresh: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct News {
    pub notices: Vec<Item>,
    pub events: Vec<Item>,
    pub state: State,
}

/// Looks at the news now and again every half an hour.
pub fn start(app: &Shared) {
    let app = app.clone();
    spawn("news", move || {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(15)))
            .tls_config(
                TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build(),
            )
            .build()
            .into();
        let page = |list: &str| -> Result<String, ureq::Error> {
            let address = list.replacen(HOMEPAGE, homepage(), 1);
            agent.get(&address).call()?.body_mut().with_config().limit(LONGEST).lossy_utf8(true).read_to_string()
        };
        loop {
            let today = Day::today();
            let news = safely(|| {
                let (list, on) = (page(NOTICES)?, page(EVENTS)?);
                Ok::<_, ureq::Error>((notices(&list, today), events(&on, today)))
            });
            if let Some(Err(why)) = &news {
                crate::log::line(&format!("the news could not be read: {why}"));
            }
            let answered = matches!(news, Some(Ok(_)));
            app.change(|model| match news {
                Some(Ok((notices, events))) => model.news = News { notices, events, state: State::Ready },
                // What was there is still right enough.
                _ if model.news.state == State::Ready => {}
                _ => model.news.state = State::Failed,
            });
            std::thread::sleep(if answered { LOOK } else { LOOK_AGAIN });
        }
    });
}

/// The parts of `text` that begin with `mark`, each up to the next one.
fn parts<'a>(text: &'a str, mark: &str) -> Vec<&'a str> {
    let starts: Vec<usize> = text.match_indices(mark).map(|(at, _)| at).collect();
    starts
        .iter()
        .enumerate()
        .map(|(number, start)| &text[*start..starts.get(number + 1).copied().unwrap_or(text.len())])
        .collect()
}

fn between<'a>(text: &'a str, before: &str, after: &str) -> Option<&'a str> {
    let rest = &text[text.find(before)? + before.len()..];
    Some(&rest[..rest.find(after)?])
}

/// `page` without what is commented out: the page has old examples in there.
fn uncommented(page: &str) -> String {
    let mut left = String::with_capacity(page.len());
    let mut rest = page;
    while let Some(start) = rest.find("<!--") {
        left.push_str(&rest[..start]);
        let Some(end) = rest[start..].find("-->") else { return left };
        rest = &rest[start + end + 3..];
    }
    left + rest
}

/// What a piece of HTML says: without its tags, with its letters as they are meant.
fn words(html: &str) -> String {
    let mut text = String::new();
    let mut inside = false;
    for letter in html.chars() {
        match letter {
            '<' => inside = true,
            '>' if inside => inside = false,
            _ if !inside => text.push(letter),
            _ => {}
        }
    }
    text = unescaped(&text);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn unescaped(text: &str) -> String {
    let mut left = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        left.push_str(&rest[..start]);
        rest = &rest[start..];
        let known = rest[1..].find(';').filter(|end| *end < 10).and_then(|end| {
            let name = &rest[1..=end];
            let letter = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => ' ',
                _ => {
                    let number = name.strip_prefix('#')?;
                    let code = match number.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => number.parse().ok()?,
                    };
                    char::from_u32(code)?
                }
            };
            Some((letter, end + 2))
        });
        let (letter, length) = known.unwrap_or(('&', 1));
        left.push(letter);
        rest = &rest[length..];
    }
    left + rest
}

/// The notices of the list, the newest first. The ones the homepage keeps at the top are put
/// where their day puts them.
pub fn notices(page: &str, today: Day) -> Vec<Item> {
    let page = uncommented(page);
    let mut found: Vec<(Day, Item)> = parts(&page, "<div class=\"tr\" data-uid=\"")
        .into_iter()
        .filter_map(|row| {
            let id = between(row, "data-uid=\"", "\"")?.parse().ok()?;
            let title = words(between(row, "box-subject\">", "</div>")?);
            let day = Day::read(words(between(row, "box-date\">", "</div>")?).get(..10)?)?;
            let item = Item {
                id,
                date: format!("{}.{}", day.month, day.day),
                url: format!("{NOTICES}&page=1&main={id}"),
                due: String::new(),
                due_tone: "warn",
                fresh: day == today,
                title,
            };
            (!item.title.is_empty()).then_some((day, item))
        })
        .collect();
    // Two of the same day stay as the homepage has them.
    found.sort_by_key(|(day, _)| std::cmp::Reverse(day.number()));
    found.dedup_by_key(|(_, item)| item.id);
    found.into_iter().take(SHOWN).map(|(_, item)| item).collect()
}

/// The events that are on, those that end first at the top.
pub fn events(page: &str, today: Day) -> Vec<Item> {
    let page = uncommented(page);
    let mut found: Vec<(i64, Item)> = parts(&page, "<div class=\"list-box\">")
        .into_iter()
        .zip(1..)
        .filter_map(|(row, id)| {
            let subject = between(row, "class=\"subject\">", "</div>")?;
            let (begins, ends) = between(row, "class=\"date\">", "</div>")?.split_once('~')?;
            let (begins, ends) = (Day::read(begins.trim())?, Day::read(ends.trim())?);
            let left = ends.number() - today.number();
            if left < 0 || begins.number() > today.number() {
                return None;
            }
            let (due, due_tone) = match left {
                0 => ("오늘 종료".into(), "bad"),
                1..=3 => (format!("{left}일 남음"), "warn"),
                _ => (String::new(), "warn"),
            };
            let item = Item {
                id,
                date: if left > FAR_AWAY { "상시".into() } else { format!("~ {}.{}", ends.month, ends.day) },
                title: words(subject),
                url: address(between(subject, "href=\"", "\"").unwrap_or(EVENTS)),
                due,
                due_tone,
                fresh: begins == today,
            };
            (!item.title.is_empty()).then_some((left, item))
        })
        .collect();
    found.sort_by_key(|(left, _)| *left);
    found.into_iter().take(SHOWN).map(|(_, item)| item).collect()
}

/// The address a link of the homepage leads to. One that leads to no page leads to the list.
fn address(link: &str) -> String {
    let link = unescaped(link.trim());
    if link.starts_with("https://") || link.starts_with("http://") {
        link
    } else if link.starts_with('/') && !link.starts_with("//") {
        format!("{HOMEPAGE}{link}")
    } else {
        EVENTS.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TODAY: Day = Day { year: 2027, month: 1, day: 1 };

    fn event(title: &str, link: &str, date: &str) -> String {
        format!(
            r#"<div class="list-box"><div class="inner"><div class="thumnail"><a href="/elsewhere"><img></a></div>
            <div class="txt-box"><div class="label">진행중</div>
            <div class="subject"><a href="{link}" target="_target"><p class="ellipsis">{title}</p></a></div>
            <div class="txt">설명</div><div class="date">{date}</div></div></div></div>"#
        )
    }

    fn notice(id: u32, title: &str, date: &str) -> String {
        format!(
            r#"<div class="tr" data-uid="{id}"><div class="td box-no">1</div><div class="td box-category">[공지] </div>
            <div class="td box-subject"><p class="ellipsis">{title}</p></div><div class="td box-date">{date}</div></div>
            <div class="box-contents"><p>본문 <b>2026-01-01</b></p></div>"#
        )
    }

    #[test]
    fn the_newest_notices_come_first() {
        let head = r#"<div class="tr"><div class="th box-no">No.</div><div class="th box-subject">제목</div></div>"#;
        let page = [
            head.to_string(),
            notice(3, "&#40;수정&#41; &lt;지정IP&gt; 안내", "2025-11-12"),
            notice(12, "새해  인사", "2027-01-01"),
            notice(11, "점검 &amp; 안내", "2026-12-30"),
            format!("<!-- {} -->", notice(99, "예시", "2027-01-01")),
            notice(10, "", "2026-12-30"),
            notice(9, "날짜 없음", "언젠가"),
        ]
        .concat();
        let notices = notices(&page, TODAY);
        let seen: Vec<_> =
            notices.iter().map(|item| (item.id, item.date.as_str(), item.title.as_str(), item.fresh)).collect();
        assert_eq!(
            seen,
            [
                (12, "1.1", "새해 인사", true),
                (11, "12.30", "점검 & 안내", false),
                (3, "11.12", "(수정) <지정IP> 안내", false)
            ]
        );
        assert_eq!(notices[0].url, "https://www.gersang.co.kr/news/notice.gs?GSbid=1001&page=1&main=12");
    }

    #[test]
    fn events_are_those_that_are_on_and_end_first() {
        let page = [
            event("카카오톡", "/event/kakao/main.gs", "2025-03-19 ~ 2999-12-31"),
            event("가네샤", "https://www.gersang.co.kr/event/R&amp;D/main_1.gs", "2026-12-15 ~ 2027-02-16"),
            event("끝난 것", "/event/old/", "2026-12-16 ~ 2026-12-31"),
            event("아직", "/event/new/", "2027-01-02 ~ 2027-01-09"),
            event("새해 인사", "javascript:void(0);", "2027-01-01 ~ 2027-01-01"),
            event("경험치", "/event/exp/", "2026-12-31 ~ 2027-01-03"),
            format!("<!-- {} -->", event("한가위", "/", "2026-12-31 ~ 2027-01-03")),
        ]
        .concat();
        let events = events(&page, TODAY);
        let seen: Vec<_> = events
            .iter()
            .map(|item| (item.title.as_str(), item.date.as_str(), item.due.as_str(), item.due_tone))
            .collect();
        assert_eq!(
            seen,
            [
                ("새해 인사", "~ 1.1", "오늘 종료", "bad"),
                ("경험치", "~ 1.3", "2일 남음", "warn"),
                ("가네샤", "~ 2.16", "", "warn"),
                ("카카오톡", "상시", "", "warn"),
            ]
        );
        assert_eq!(events[0].url, EVENTS, "a link that is a script leads nowhere");
        assert_eq!(events[2].url, "https://www.gersang.co.kr/event/R&D/main_1.gs");
        assert!(events[0].fresh && !events[1].fresh);
    }

    #[test]
    fn a_page_that_is_something_else_has_no_news() {
        for page in
            ["", "<html>점검 중입니다</html>", "<!-- never closed", "<div class=\"list-box\">", "&#99999999; & &bad;"]
        {
            assert_eq!(notices(page, TODAY), []);
            assert_eq!(events(page, TODAY), []);
        }
        assert_eq!(words("a &bad; &#99999999; &#x41; & b"), "a &bad; &#99999999; A & b");
    }
}
