//! Logging an account in on the game's own homepage, as the user would: the homepage's login
//! page is opened in the browser of the account, the ID and the password are put into its
//! fields and its button is pressed. What the homepage answers decides what comes next.

use std::time::{Duration, Instant};

use crate::model::{Login, LoginTrouble};

/// How long the homepage is waited for.
const PATIENCE: Duration = Duration::from_secs(25);
/// How long is waited for what comes after a page the app does not know, or after words that
/// may have nothing to do with the login.
const UNKNOWN: Duration = Duration::from_secs(10);
/// The homepage wants five seconds between two logins.
const PAUSE: Duration = Duration::from_millis(5500);
/// How many times it is tried again where the homepage has asked to wait.
const TRIES: usize = 3;

/// The pages the way goes over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Main,
    Login,
}

/// What happens in the browser, or is asked by the user, while an account logs in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    /// A page is there, or could not be had.
    Loaded { there: bool },
    /// The page has said something in a box of its own, which was answered with OK.
    Said(String),
    /// The browser has stopped by itself.
    Lost,
    /// The user has typed an OTP.
    Otp(String),
    /// The user wants no more of it.
    Stop,
}

/// What a page is, as far as a login goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    /// The account is logged in.
    In,
    /// The fields for the ID and the password are there.
    Form,
    Otp,
    /// The homepage advises something, as to change the password. The account is logged in by
    /// then.
    Advice,
    /// The homepage wants to know first who this is, by their phone.
    Proof,
    /// A page of the homepage, seen without a login.
    Out,
    /// No page of the homepage, one that says nothing of a login, or none at all.
    Elsewhere,
}

/// The browser of the account.
pub trait Browser {
    /// Whether the ID and the password are known: without them the account can only be found to
    /// be logged in.
    fn by_itself(&self) -> bool;
    /// What was not read of the notes is about the page before, and dropped.
    fn go(&mut self, to: Place);
    /// The next note. `None` once `within` is over.
    fn wait(&mut self, within: Duration) -> Option<Note>;
    fn look(&mut self) -> Seen;
    /// Puts the ID and the password into the login page and presses its button.
    fn fill(&mut self) -> bool;
    /// The same with an OTP.
    fn send(&mut self, otp: &str) -> bool;
    /// Tells how the login stands.
    fn say(&mut self, login: Login);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    In,
    /// It is not logged in, and cannot be without the user.
    Out,
    Failed(LoginTrouble),
    /// The user wanted no more of it.
    Stopped,
}

/// What the homepage has come to after something was asked of it.
enum Answer {
    Page(Seen),
    /// It wants to be asked again a little later.
    Later,
    Said(LoginTrouble),
    None,
    Stopped,
}

/// What the homepage means by `words`. `None` for those the app does not know: they may be
/// for everyone.
fn meant(words: &str) -> Option<Answer> {
    let any = |parts: &[&str]| parts.iter().any(|part| words.contains(part));
    // After some wrong passwords the homepage lets the account in no more for a while, and
    // after many it lets nobody in from this PC.
    let barred = any(&["IP", "로그인", "접속"]) && any(&["차단", "제한"])
        || any(&["연속", "5회"]) && any(&["오류", "실패", "틀"]);
    if barred {
        Some(Answer::Said(LoginTrouble::Barred))
    } else if any(&["재로그인"]) && any(&["초 후", "초후"]) {
        Some(Answer::Later)
    } else if any(&["비밀번호", "패스워드", "암호"]) && any(&["오류", "일치", "잘못", "틀"])
        || any(&["존재하지 않는 아이디"])
    {
        Some(Answer::Said(LoginTrouble::Wrong))
    } else {
        None
    }
}

/// Waits for a page that is one of `wanted`, or for words that say how the login stands, by
/// what `meant` makes of them.
fn answer(browser: &mut impl Browser, wanted: &[Seen], meant: impl Fn(&str) -> Option<Answer>) -> Answer {
    let mut until = Instant::now() + PATIENCE;
    let mut said = false;
    loop {
        let Some(note) = browser.wait(until.saturating_duration_since(Instant::now())) else {
            return if said { Answer::Said(LoginTrouble::Refused) } else { Answer::None };
        };
        match note {
            Note::Loaded { there: true } => {
                let seen = browser.look();
                if wanted.contains(&seen) {
                    return Answer::Page(seen);
                }
                // It may go on by itself, as from a page that only says "one moment".
                until = until.min(Instant::now() + UNKNOWN);
            }
            Note::Loaded { there: false } | Note::Lost => return Answer::None,
            Note::Said(words) => {
                if let Some(answer) = meant(&words) {
                    return answer;
                }
                // The page that comes after them says how the login stands.
                said = true;
                until = until.min(Instant::now() + UNKNOWN);
            }
            Note::Stop => return Answer::Stopped,
            // It was typed for a page that is not there any more.
            Note::Otp(_) => {}
        }
    }
}

/// The pages the homepage may lead to once a login was sent.
const AFTER: [Seen; 5] = [Seen::In, Seen::Otp, Seen::Advice, Seen::Proof, Seen::Form];

/// Logs the account in, or finds that it is. Where the homepage wants an OTP it is waited for
/// without an end: the user may have to look for it.
pub fn log_in(browser: &mut impl Browser) -> End {
    browser.go(Place::Main);
    // The first page now and then has a word for everyone, which says nothing of a login.
    match answer(browser, &[Seen::In, Seen::Out, Seen::Form], |_| None) {
        Answer::Page(Seen::In) => return End::In,
        Answer::Page(_) | Answer::Said(_) | Answer::Later => {}
        Answer::Stopped => return End::Stopped,
        Answer::None => return End::Failed(LoginTrouble::NoAnswer),
    }
    if !browser.by_itself() {
        return End::Out;
    }
    browser.say(Login::Pending);
    for _ in 0..TRIES {
        browser.go(Place::Login);
        match answer(browser, &[Seen::In, Seen::Form, Seen::Proof, Seen::Out], meant) {
            Answer::Page(Seen::In) => return End::In,
            Answer::Page(Seen::Proof) => return End::Failed(LoginTrouble::Proof),
            // Somebody has gone to another page in it. Nothing was sent yet.
            Answer::Page(Seen::Out) => continue,
            Answer::Page(_) => {}
            Answer::Stopped => return End::Stopped,
            Answer::None => return End::Failed(LoginTrouble::NoAnswer),
            Answer::Later => return End::Failed(LoginTrouble::Refused),
            Answer::Said(why) => return End::Failed(why),
        }
        if !browser.fill() {
            return End::Failed(LoginTrouble::Refused);
        }
        match answer(browser, &AFTER, meant) {
            Answer::Page(Seen::In) => return End::In,
            Answer::Page(Seen::Otp) => return with_otp(browser),
            Answer::Page(Seen::Advice) => return past_advice(browser),
            Answer::Page(Seen::Proof) => return End::Failed(LoginTrouble::Proof),
            // Back at the same page: it did not work, for a reason the app does not know.
            Answer::Page(_) => return End::Failed(LoginTrouble::Refused),
            Answer::Later => {
                if !rest(browser) {
                    return End::Stopped;
                }
            }
            Answer::Said(why) => return End::Failed(why),
            Answer::None => return End::Failed(LoginTrouble::NoAnswer),
            Answer::Stopped => return End::Stopped,
        }
    }
    End::Failed(LoginTrouble::Refused)
}

/// Waits as long as the homepage wants to be left alone. `false` if the user wants no more.
fn rest(browser: &mut impl Browser) -> bool {
    let until = Instant::now() + PAUSE;
    while let Some(note) = browser.wait(until.saturating_duration_since(Instant::now())) {
        match note {
            Note::Stop => return false,
            // What is done next finds that out as well.
            Note::Lost => break,
            _ => {}
        }
    }
    true
}

fn past_advice(browser: &mut impl Browser) -> End {
    browser.go(Place::Main);
    match answer(browser, &[Seen::In, Seen::Out, Seen::Form], |_| None) {
        Answer::Page(Seen::In) => End::In,
        Answer::Stopped => End::Stopped,
        Answer::None => End::Failed(LoginTrouble::NoAnswer),
        _ => End::Failed(LoginTrouble::Refused),
    }
}

fn with_otp(browser: &mut impl Browser) -> End {
    let mut wrong = false;
    loop {
        browser.say(Login::Otp { wrong });
        let otp = loop {
            // The page may be taken further by the user, in its own window.
            match browser.wait(Duration::from_secs(3600)) {
                Some(Note::Otp(otp)) => break otp,
                Some(Note::Stop) => return End::Stopped,
                Some(Note::Lost) => return End::Failed(LoginTrouble::NoAnswer),
                Some(Note::Loaded { .. }) => match browser.look() {
                    Seen::In => return End::In,
                    Seen::Advice => return past_advice(browser),
                    Seen::Proof => return End::Failed(LoginTrouble::Proof),
                    // The homepage has given up on it, as after too long a time.
                    Seen::Form | Seen::Out => return End::Failed(LoginTrouble::Refused),
                    Seen::Otp | Seen::Elsewhere => {}
                },
                Some(Note::Said(_)) | None => {}
            }
        };
        browser.say(Login::Pending);
        if !browser.send(&otp) {
            return End::Failed(LoginTrouble::Refused);
        }
        // Whatever the homepage says at this point is about the OTP.
        match answer(browser, &AFTER, |_| Some(Answer::Said(LoginTrouble::Refused))) {
            Answer::Page(Seen::In) => return End::In,
            Answer::Page(Seen::Advice) => return past_advice(browser),
            Answer::Page(Seen::Proof) => return End::Failed(LoginTrouble::Proof),
            Answer::Page(Seen::Otp) | Answer::Said(_) | Answer::Later => wrong = true,
            Answer::Page(_) => return End::Failed(LoginTrouble::Refused),
            Answer::None => return End::Failed(LoginTrouble::NoAnswer),
            Answer::Stopped => return End::Stopped,
        }
    }
}

/// The script that tells what a page is, and the words it tells it with.
pub fn look_script(origin: &str) -> String {
    format!(
        r##"(() => {{
  if (location.origin !== {origin}) return "elsewhere";
  const has = (what) => document.querySelector(what) !== null;
  const page = location.pathname.toLowerCase();
  if (has("#GSotpNo")) return "otp";
  if (page === "/member/logincertup.gs") return "proof";
  if (page === "/member/pw_reset.gs" || page === "/member/convert.gs") return "advice";
  if (has('a[href*="logoutProc.gs" i]')) return "in";
  if (has("#GSuserID") && has("#GSuserPW") && has("#btn_Login")) return "form";
  return has('a[href*="/member/login.gs" i]') ? "out" : "elsewhere";
}})()"##,
        origin = quoted(origin)
    )
}

/// The script that tells whether the account still is logged in, by a page it asks for on the
/// side: what is open in the browser stays as it is.
pub fn keep_script(origin: &str) -> String {
    format!(
        r##"(() => {{
  if (location.origin !== {origin}) return "elsewhere";
  try {{
    const asked = new XMLHttpRequest();
    asked.open("GET", "/main/index.gs", false);
    asked.send();
    if (asked.status !== 200) return "elsewhere";
    if (/logoutProc\.gs/i.test(asked.responseText)) return "in";
    return /\/member\/login\.gs/i.test(asked.responseText) ? "out" : "elsewhere";
  }} catch {{
    return "elsewhere";
  }}
}})()"##,
        origin = quoted(origin)
    )
}

pub fn seen(answer: &str) -> Seen {
    match answer.trim_matches('"') {
        "in" => Seen::In,
        "form" => Seen::Form,
        "otp" => Seen::Otp,
        "advice" => Seen::Advice,
        "proof" => Seen::Proof,
        "out" => Seen::Out,
        _ => Seen::Elsewhere,
    }
}

/// The script that fills in the login page. It does so on the homepage only: the browser may
/// have gone on to another page since it was looked at.
pub fn fill_script(origin: &str, user: &str, password: &str) -> zeroize::Zeroizing<String> {
    let password = zeroize::Zeroizing::new(quoted(password));
    zeroize::Zeroizing::new(format!(
        r##"((user, password) => {{
  if (location.origin !== {origin}) return false;
  const [id, secret, button] = ["#GSuserID", "#GSuserPW", "#btn_Login"].map((what) => document.querySelector(what));
  if (!id || !secret || !button) return false;
  id.value = user;
  secret.value = password;
  button.click();
  return true;
}})({user}, {password})"##,
        origin = quoted(origin),
        user = quoted(user),
        password = *password,
    ))
}

pub fn otp_script(origin: &str, otp: &str) -> String {
    format!(
        r##"((otp) => {{
  if (location.origin !== {origin}) return false;
  const field = document.querySelector("#GSotpNo");
  if (!field) return false;
  field.value = otp;
  const button = document.querySelector("#btn_Send");
  if (button) button.click();
  else field.form.submit();
  return true;
}})({otp})"##,
        origin = quoted(origin),
        otp = quoted(otp)
    )
}

/// `text` as a script writes it.
fn quoted(text: &str) -> String {
    serde_json::to_string(text).expect("a text can always be written")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// A homepage that does what it is told to, for a browser without a window.
    #[derive(Default)]
    struct Homepage {
        /// What is there after each page is asked for, and after each thing that is sent.
        pages: VecDeque<(Option<&'static str>, Option<Seen>)>,
        page: Option<Seen>,
        notes: VecDeque<Note>,
        /// What the user does while an OTP is waited for.
        user: VecDeque<Note>,
        did: Vec<String>,
        waited: Duration,
        /// The ID and the password are not known.
        unknown: bool,
    }

    impl Homepage {
        fn answers(pages: &[(Option<&'static str>, Option<Seen>)]) -> Homepage {
            Homepage { pages: pages.iter().copied().collect(), ..Homepage::default() }
        }

        fn next(&mut self) {
            let (said, page) = self.pages.pop_front().unwrap_or_default();
            if let Some(said) = said {
                self.notes.push_back(Note::Said(said.into()));
            }
            if page.is_some() {
                self.page = page;
                self.notes.push_back(Note::Loaded { there: true });
            }
        }

        fn run(mut self) -> (End, Vec<String>, Duration) {
            let end = log_in(&mut self);
            (end, self.did, self.waited)
        }
    }

    impl Browser for Homepage {
        fn by_itself(&self) -> bool {
            !self.unknown
        }

        fn go(&mut self, to: Place) {
            self.did.push(format!("{to:?}"));
            self.notes.clear();
            self.next();
        }

        fn wait(&mut self, within: Duration) -> Option<Note> {
            let otp = self.did.last().is_some_and(|did| did.starts_with("Otp"));
            let note = self.notes.pop_front().or_else(|| if otp { self.user.pop_front() } else { None });
            if note.is_none() {
                assert!(within < Duration::from_secs(3600), "it would wait for the user for good");
                self.waited += within;
                // The clock of the test does not go on by itself.
                std::thread::sleep(Duration::from_micros(10));
            }
            note
        }

        fn look(&mut self) -> Seen {
            self.page.unwrap()
        }

        fn fill(&mut self) -> bool {
            self.did.push("fill".into());
            self.next();
            true
        }

        fn send(&mut self, otp: &str) -> bool {
            self.did.push(otp.into());
            self.next();
            true
        }

        fn say(&mut self, login: Login) {
            self.did.push(format!("{login:?}"));
        }
    }

    const NO: Option<&str> = None;

    #[test]
    fn an_account_that_is_logged_in_is_left_as_it_is() {
        let (end, did, _) = Homepage::answers(&[(NO, Some(Seen::In))]).run();
        assert_eq!(end, End::In);
        assert_eq!(did, ["Main"]);
    }

    #[test]
    fn an_account_without_a_password_is_only_looked_at() {
        for (page, expected) in [(Seen::In, End::In), (Seen::Out, End::Out)] {
            let homepage = Homepage { unknown: true, ..Homepage::answers(&[(NO, Some(page))]) };
            let (end, did, _) = homepage.run();
            assert_eq!((end, did.join(" ")), (expected, "Main".to_string()));
        }
    }

    #[test]
    fn a_login_goes_over_the_login_page() {
        let (end, did, _) =
            Homepage::answers(&[(NO, Some(Seen::Out)), (NO, Some(Seen::Form)), (NO, Some(Seen::In))]).run();
        assert_eq!(end, End::In);
        assert_eq!(did, ["Main", "Pending", "Login", "fill"]);
    }

    #[test]
    fn another_page_in_place_of_the_login_page_is_left_again() {
        let (out, form) = ((NO, Some(Seen::Out)), (NO, Some(Seen::Form)));
        let (end, did, waited) = Homepage::answers(&[out, out, out, form, (NO, Some(Seen::In))]).run();
        assert_eq!(end, End::In);
        assert_eq!(did, ["Main", "Pending", "Login", "Login", "Login", "fill"]);
        assert_eq!(waited, Duration::ZERO);
        // It does not go on for good either, and nothing is sent.
        let (end, did, _) = Homepage::answers(&[out; 9]).run();
        assert_eq!(end, End::Failed(LoginTrouble::Refused));
        assert_eq!(did.len(), 2 + TRIES);
    }

    /// What a login comes to where the homepage says `words` to it, and shows `page` after them.
    fn told(words: &'static str, page: Seen) -> (End, usize) {
        let (end, did, _) =
            Homepage::answers(&[(NO, Some(Seen::Form)), (NO, Some(Seen::Form)), (Some(words), Some(page))]).run();
        (end, did.iter().filter(|did| *did == "fill").count())
    }

    #[test]
    fn a_wrong_password_is_not_tried_twice() {
        for words in [
            "아이디 또는 비밀번호 오류입니다.",
            "아이디 혹은 비밀번호 오류입니다. (3회)",
            "아이디 또는 패스워드 오류",
            "잘못된 암호입니다.",
        ] {
            assert_eq!(told(words, Seen::Form), (End::Failed(LoginTrouble::Wrong), 1), "{words}");
        }
    }

    #[test]
    fn whoever_is_shut_out_does_not_knock_again() {
        for words in [
            "비밀번호를 연속 5회 이상 틀리셨습니다. 10분 후에 재로그인 가능합니다.",
            "비밀번호 5회 오류로 로그인이 제한됩니다.",
            "고객님의 IP가 차단되었습니다.",
        ] {
            assert_eq!(told(words, Seen::Form), (End::Failed(LoginTrouble::Barred), 1), "{words}");
        }
        // A word on what the browser keeps from showing is not about the login.
        assert_eq!(told("팝업 차단을 해제해 주세요.", Seen::In).0, End::In);
    }

    #[test]
    fn the_page_after_words_nobody_knows_says_how_the_login_stands() {
        let words = "설 연휴 고객센터 운영 안내";
        assert_eq!(told(words, Seen::In).0, End::In);
        assert_eq!(told(words, Seen::Form), (End::Failed(LoginTrouble::Refused), 1));
        assert_eq!(told(words, Seen::Proof), (End::Failed(LoginTrouble::Proof), 1));
        let (end, ..) = Homepage::answers(&[
            (NO, Some(Seen::Out)),
            (NO, Some(Seen::Form)),
            (Some("비밀번호를 변경한 지 90일이 지났습니다."), Some(Seen::Advice)),
            (Some(words), Some(Seen::In)),
        ])
        .run();
        assert_eq!(end, End::In);
    }

    #[test]
    fn the_homepage_is_given_the_seconds_it_wants() {
        let later = (Some("5초 후에 재로그인 가능합니다."), Some(Seen::Form));
        let form = (NO, Some(Seen::Form));
        let (end, did, waited) = Homepage::answers(&[form, form, later, form, (NO, Some(Seen::In))]).run();
        assert_eq!(end, End::In);
        assert_eq!(did.iter().filter(|did| *did == "fill").count(), 2);
        assert!(waited > Duration::from_secs(5), "{waited:?}");
        // It does not go on for good either.
        let (end, did, _) = Homepage::answers(&[form, form, later, form, later, form, later, form, later]).run();
        assert_eq!(end, End::Failed(LoginTrouble::Refused));
        assert_eq!(did.iter().filter(|did| *did == "fill").count(), TRIES);
    }

    #[test]
    fn what_the_homepage_says_to_everyone_is_passed_over() {
        let (end, ..) =
            Homepage::answers(&[(Some("점검 안내"), Some(Seen::Out)), (NO, Some(Seen::Form)), (NO, Some(Seen::In))])
                .run();
        assert_eq!(end, End::In);
    }

    #[test]
    fn the_advice_to_change_the_password_does_not_stop_a_login() {
        let (end, did, _) = Homepage::answers(&[
            (NO, Some(Seen::Out)),
            (NO, Some(Seen::Form)),
            (NO, Some(Seen::Advice)),
            (NO, Some(Seen::In)),
        ])
        .run();
        assert_eq!(end, End::In);
        assert_eq!(did, ["Main", "Pending", "Login", "fill", "Main"]);
    }

    #[test]
    fn an_otp_is_asked_for_until_it_is_right() {
        let mut homepage = Homepage::answers(&[
            (NO, Some(Seen::Out)),
            (NO, Some(Seen::Form)),
            (NO, Some(Seen::Otp)),
            (Some("OTP번호가 일치하지 않습니다"), Some(Seen::Otp)),
            (NO, Some(Seen::In)),
        ]);
        homepage.user = [Note::Otp("11111111".into()), Note::Otp("22222222".into())].into();
        let (end, did, _) = homepage.run();
        assert_eq!(end, End::In);
        assert_eq!(
            did[4..],
            ["Otp { wrong: false }", "Pending", "11111111", "Otp { wrong: true }", "Pending", "22222222"]
        );
    }

    #[test]
    fn an_otp_can_be_typed_into_the_homepage_itself() {
        let mut homepage = Homepage::answers(&[(NO, Some(Seen::Out)), (NO, Some(Seen::Form)), (NO, Some(Seen::Otp))]);
        homepage.user =
            [Note::Said("OTP번호가 일치하지 않습니다".into()), Note::Loaded { there: true }, Note::Stop].into();
        assert_eq!(homepage.run().0, End::Stopped, "the page still asks for it");
    }

    #[test]
    fn a_homepage_that_does_not_answer_is_not_waited_for_for_good() {
        let out = (NO, Some(Seen::Out));
        let form = (NO, Some(Seen::Form));
        for pages in [&[] as &[_], &[out], &[out, form]] {
            assert_eq!(Homepage::answers(pages).run().0, End::Failed(LoginTrouble::NoAnswer));
        }
        let mut homepage = Homepage::default();
        homepage.pages.push_back((NO, None));
        homepage.notes.push_back(Note::Lost);
        assert_eq!(homepage.run().0, End::Failed(LoginTrouble::NoAnswer));
    }

    #[test]
    fn back_at_the_login_page_without_a_word_is_no_login() {
        let form = (NO, Some(Seen::Form));
        let (end, did, _) = Homepage::answers(&[(NO, Some(Seen::Out)), form, form]).run();
        assert_eq!(end, End::Failed(LoginTrouble::Refused));
        assert_eq!(did.iter().filter(|did| *did == "fill").count(), 1);
    }

    #[test]
    fn a_script_says_what_it_is_told_and_does_nothing_with_it() {
        let nasty = "a\"); alert(1); (\"\\\u{2028}</script>`${x}`";
        let script = fill_script("https://www.gersang.co.kr", "id", nasty);
        assert!(script.contains(r#"a\"); alert(1); (\"\\"#));
        assert!(!script.contains("a\"); alert"));
        assert!(otp_script("https://www.gersang.co.kr", "1\" + 1").contains(r#""1\" + 1""#));
        assert_eq!(seen("\"in\""), Seen::In);
        assert_eq!(seen("null"), Seen::Elsewhere);
    }
}
