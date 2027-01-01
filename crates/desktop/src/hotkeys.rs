//! Hotkeys that work wherever the user is. Windows itself watches for them and tells the app:
//! there is no hook and no driver, and a key that is not one of them is never seen here.

use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, channel};

use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, UnregisterHotKey,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_APP, WM_HOTKEY,
};

/// Keys that are pressed together: some of Ctrl, Alt, Shift and Win, and one other key, or
/// one of those four alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Combo {
    ctrl: bool,
    alt: bool,
    shift: bool,
    win: bool,
    /// The number Windows has for the key.
    key: u16,
}

/// The keys a hotkey can end with, by the names the app shows and keeps them by. The letters,
/// the digits and the F keys are not in here: see [`key_named`].
const NAMED: [(&str, u16); 42] = [
    ("Space", 0x20),
    ("Enter", 0x0D),
    ("Pause", 0x13),
    ("Page Up", 0x21),
    ("Page Down", 0x22),
    ("End", 0x23),
    ("Home", 0x24),
    ("Left", 0x25),
    ("Up", 0x26),
    ("Right", 0x27),
    ("Down", 0x28),
    ("Insert", 0x2D),
    ("Delete", 0x2E),
    ("Num 0", 0x60),
    ("Num 1", 0x61),
    ("Num 2", 0x62),
    ("Num 3", 0x63),
    ("Num 4", 0x64),
    ("Num 5", 0x65),
    ("Num 6", 0x66),
    ("Num 7", 0x67),
    ("Num 8", 0x68),
    ("Num 9", 0x69),
    ("Num *", 0x6A),
    ("Num +", 0x6B),
    ("Num -", 0x6D),
    ("Num .", 0x6E),
    ("Num /", 0x6F),
    ("Scroll Lock", 0x91),
    (";", 0xBA),
    ("=", 0xBB),
    (",", 0xBC),
    ("-", 0xBD),
    (".", 0xBE),
    ("/", 0xBF),
    ("`", 0xC0),
    ("[", 0xDB),
    ("\\", 0xDC),
    ("]", 0xDD),
    ("'", 0xDE),
    ("Print Screen", 0x2C),
    ("Num Lock", 0x90),
];

/// The four keys that go with another one, and what each is by itself.
const WITH: [(&str, u16); 4] = [("Ctrl", 0x11), ("Alt", 0x12), ("Shift", 0x10), ("Win", 0x5B)];

fn key_named(name: &str) -> Option<u16> {
    let mut letters = name.chars();
    if let (Some(letter), None) = (letters.next(), letters.next())
        && (letter.is_ascii_uppercase() || letter.is_ascii_digit())
    {
        return Some(letter as u16);
    }
    if let Some(number) = name.strip_prefix('F').and_then(|number| number.parse::<u16>().ok()) {
        return (1..=24).contains(&number).then(|| 0x6F + number);
    }
    NAMED.iter().find(|(named, _)| *named == name).map(|(_, key)| *key)
}

impl Combo {
    /// The keys `text` names, as in `Ctrl + 1` or `F11`. `None` for what names none.
    pub fn named(text: &str) -> Option<Combo> {
        let mut combo = Combo { ctrl: false, alt: false, shift: false, win: false, key: 0 };
        let mut parts = text.split(" + ").peekable();
        while let Some(part) = parts.next() {
            let with = WITH.iter().find(|(name, _)| *name == part);
            match (with, parts.peek()) {
                (Some((_, key)), None) => {
                    // One of the four with nothing after it is a hotkey by itself, and only so.
                    let alone = !(combo.ctrl || combo.alt || combo.shift || combo.win);
                    return alone.then_some(Combo { key: *key, ..combo });
                }
                (Some((name, _)), Some(_)) => match *name {
                    "Ctrl" => combo.ctrl = true,
                    "Alt" => combo.alt = true,
                    "Shift" => combo.shift = true,
                    _ => combo.win = true,
                },
                (None, Some(_)) => return None,
                (None, None) => combo.key = key_named(part)?,
            }
        }
        (combo.key != 0).then_some(combo)
    }

    /// Whether it is one of Ctrl, Alt, Shift and Win alone. Windows takes no such hotkey: it
    /// can only be held, see [`Combo::held`].
    pub fn alone(self) -> bool {
        WITH.iter().any(|(_, key)| *key == self.key)
    }

    /// Whether it is a key people write with, or write with together with Shift. As a hotkey
    /// it would be gone from every other program.
    pub fn writes(self) -> bool {
        let (space, enter, moves, delete) = (0x20, 0x0D, 0x23..=0x28, 0x2E);
        let letter = matches!(self.key, 0x30..=0x39 | 0x41..=0x5A | 0xBA..=0xC0 | 0xDB..=0xDE);
        let writes = letter || [space, enter, delete].contains(&self.key) || moves.contains(&self.key);
        writes && !(self.ctrl || self.alt || self.win)
    }

    /// Whether the keys are down at this moment, wherever the user is.
    pub fn held(self) -> bool {
        // SAFETY: the call takes a number and gives one.
        let down = |key: u16| unsafe { GetAsyncKeyState(i32::from(key)) } < 0;
        let win = || down(0x5B) || down(0x5C);
        let own = if self.key == 0x5B { win() } else { down(self.key) };
        own && (!self.ctrl || down(0x11))
            && (!self.alt || down(0x12))
            && (!self.shift || down(0x10))
            && (!self.win || win())
    }

    fn with(self) -> u32 {
        let part = |on: bool, flag: u32| if on { flag } else { 0 };
        part(self.ctrl, MOD_CONTROL)
            | part(self.alt, MOD_ALT)
            | part(self.shift, MOD_SHIFT)
            | part(self.win, MOD_WIN)
            | MOD_NOREPEAT
    }
}

/// What the thread of the hotkeys is told.
enum Order {
    /// These are the hotkeys from now on, each with the number it is told of by. Answered
    /// with the numbers of those another program already has.
    Set(Vec<(i32, Combo)>, Sender<Vec<i32>>),
    Stop,
}

/// The hotkeys of the app, on a thread of their own.
pub struct Hotkeys {
    orders: Mutex<Sender<Order>>,
    thread: u32,
}

/// A message without a meaning of its own: there is an order to read.
const LOOK: u32 = WM_APP + 1;

impl Hotkeys {
    /// Starts listening, with no hotkey yet. `pressed` is called with the number of a hotkey
    /// whenever it is pressed, on the thread of the hotkeys: what takes long goes elsewhere.
    pub fn start(pressed: impl Fn(i32) + Send + 'static) -> Hotkeys {
        let (orders, inbox) = channel();
        let (ready, started) = channel();
        std::thread::Builder::new()
            .name("hotkeys".into())
            .spawn(move || {
                let mut message = MSG::default();
                // A thread has a queue for messages only once it has asked for one.
                // SAFETY: both calls are about this thread alone.
                let id = unsafe {
                    PeekMessageW(&mut message, std::ptr::null_mut(), WM_APP, WM_APP, PM_NOREMOVE);
                    GetCurrentThreadId()
                };
                let _ = ready.send(id);
                listen(&inbox, &pressed);
            })
            .expect("a thread for the hotkeys");
        Hotkeys { orders: Mutex::new(orders), thread: started.recv().unwrap_or_default() }
    }

    /// Makes `hotkeys` the hotkeys of the app in place of those it had. Gives back the
    /// numbers of those that could not be had: another program has them. This waits for the
    /// thread of the hotkeys, and is not for that one itself.
    pub fn set(&self, hotkeys: Vec<(i32, Combo)>) -> Vec<i32> {
        let (answer, taken) = channel();
        self.tell(Order::Set(hotkeys, answer));
        taken.recv().unwrap_or_default()
    }

    fn tell(&self, order: Order) {
        let _ = self.orders.lock().map(|orders| orders.send(order));
        // SAFETY: the message carries nothing. A thread that is gone does not get it.
        unsafe { PostThreadMessageW(self.thread, LOOK, 0, 0) };
    }
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        self.tell(Order::Stop);
    }
}

fn listen(inbox: &Receiver<Order>, pressed: &dyn Fn(i32)) {
    let mut had: Vec<i32> = Vec::new();
    let free = |had: &mut Vec<i32>| {
        for number in had.drain(..) {
            // SAFETY: the hotkey is one this thread registered.
            unsafe { UnregisterHotKey(std::ptr::null_mut(), number) };
        }
    };
    let mut message = MSG::default();
    // SAFETY: Windows writes the one message, and the call comes back with the next one.
    while unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) } > 0 {
        if message.message == WM_HOTKEY {
            pressed(message.wParam as i32);
        }
        while let Ok(order) = inbox.try_recv() {
            free(&mut had);
            let Order::Set(hotkeys, answer) = order else { return };
            let mut taken = Vec::new();
            for (number, combo) in hotkeys {
                // SAFETY: the hotkey is told to this thread, which has a queue.
                let got = !combo.alone()
                    && unsafe { RegisterHotKey(std::ptr::null_mut(), number, combo.with(), u32::from(combo.key)) != 0 };
                if got { had.push(number) } else { taken.push(number) }
            }
            let _ = answer.send(taken);
        }
    }
    free(&mut had);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combos_are_read_as_the_app_writes_them() {
        let read = |text| Combo::named(text).unwrap_or_else(|| panic!("{text} names keys"));
        assert_eq!(read("F11").key, 0x7A);
        assert_eq!(read("F24").key, 0x87);
        assert_eq!(read("Ctrl + 1"), Combo { ctrl: true, alt: false, shift: false, win: false, key: 0x31 });
        assert_eq!(
            read("Ctrl + Alt + Shift + F12"),
            Combo { ctrl: true, alt: true, shift: true, win: false, key: 0x7B }
        );
        assert_eq!(read("Shift + Num +").key, 0x6B);
        assert_eq!(read("Alt + `").key, 0xC0);
        assert!(read("Alt").alone() && !read("Alt + A").alone());
    }

    #[test]
    fn keys_people_write_with_are_known() {
        let writes = |text| Combo::named(text).unwrap().writes();
        for text in ["A", "1", "Shift + A", "Space", "Enter", "`", "'", "Left", "Home", "Delete", "Shift + ["] {
            assert!(writes(text), "{text}");
        }
        for text in
            ["F1", "Ctrl + A", "Alt + 1", "Win + Space", "Num 1", "Page Up", "Pause", "Insert", "Shift + F1", "Alt"]
        {
            assert!(!writes(text), "{text}");
        }
    }

    #[test]
    fn what_names_no_keys_is_none() {
        for text in ["", "Ctrl + ", "Ctrl + Alt", "A + B", "F25", "F0", "a", "가", "Ctrl +1", "Meta + 1"] {
            assert_eq!(Combo::named(text), None, "{text}");
        }
    }

    #[test]
    fn a_hotkey_is_had_once_and_given_back() {
        // A combination nobody uses, so that the test takes nothing from the user.
        let odd = || vec![(7, Combo::named("Ctrl + Alt + Shift + F23").unwrap())];
        let first = Hotkeys::start(|_| {});
        assert_eq!(first.set(odd()), Vec::<i32>::new());
        let second = Hotkeys::start(|_| {});
        assert_eq!(second.set(odd()), vec![7], "another one has it");
        assert_eq!(first.set(Vec::new()), Vec::<i32>::new());
        assert_eq!(second.set(odd()), Vec::<i32>::new(), "it was given back");
    }

    #[test]
    fn a_key_of_the_four_alone_is_not_taken() {
        let hotkeys = Hotkeys::start(|_| {});
        assert_eq!(hotkeys.set(vec![(1, Combo::named("Alt").unwrap())]), vec![1]);
    }
}
