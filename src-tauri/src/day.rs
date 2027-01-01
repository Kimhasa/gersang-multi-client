//! Days of the calendar, as the user's PC counts them.

use windows::Win32::System::SystemInformation::GetLocalTime;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Day {
    pub year: i64,
    pub month: u32,
    pub day: u32,
}

impl Day {
    pub fn today() -> Day {
        // SAFETY: the call gives the time and takes nothing.
        let now = unsafe { GetLocalTime() };
        Day { year: now.wYear.into(), month: now.wMonth.into(), day: now.wDay.into() }
    }

    /// The day `text` names, as in "2027-01-08". `None` where it names none.
    pub fn read(text: &str) -> Option<Day> {
        let mut parts = text.split('-');
        let mut next = |length: usize| {
            parts.next().filter(|part| part.len() == length && part.bytes().all(|byte| byte.is_ascii_digit()))
        };
        let day = Day { year: next(4)?.parse().ok()?, month: next(2)?.parse().ok()?, day: next(2)?.parse().ok()? };
        // A day that is not in the calendar, as the 31st of February, comes back as another.
        (parts.next().is_none() && Day::of(day.number()) == day).then_some(day)
    }

    /// The days there have been since the first of 1970. The way there is the one Howard
    /// Hinnant describes in "chrono-Compatible Low-Level Date Algorithms".
    pub fn number(self) -> i64 {
        let year = if self.month <= 2 { self.year - 1 } else { self.year };
        let era = year.div_euclid(400);
        let of_era = year.rem_euclid(400);
        let month = i64::from(self.month);
        let of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + i64::from(self.day) - 1;
        era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
    }

    pub fn of(number: i64) -> Day {
        let number = number + 719_468;
        let era = number.div_euclid(146_097);
        let of_era = number.rem_euclid(146_097);
        let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
        let of_year = of_era - (365 * year + year / 4 - year / 100);
        let month = (5 * of_year + 2) / 153;
        let day = (of_year - (153 * month + 2) / 5 + 1) as u32;
        let month = (if month < 10 { month + 3 } else { month - 9 }) as u32;
        Day { year: year + era * 400 + i64::from(month <= 2), month, day }
    }
}

impl std::fmt::Display for Day {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

/// The time of day, as in "12:31".
pub fn clock() -> String {
    // SAFETY: as above.
    let now = unsafe { GetLocalTime() };
    format!("{:02}:{:02}", now.wHour, now.wMinute)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_are_counted_as_in_the_calendar() {
        assert_eq!(Day { year: 1970, month: 1, day: 1 }.number(), 0);
        assert_eq!(Day { year: 2000, month: 3, day: 1 }.number(), 11_017);
        let last = Day { year: 1999, month: 12, day: 31 }.number();
        assert_eq!([0, 1, 2].map(|days| Day::of(last + days).to_string()), ["1999-12-31", "2000-01-01", "2000-01-02"]);
        for number in (-200_000..400_000).step_by(37) {
            assert_eq!(Day::of(number).number(), number);
        }
        let leap = Day::read("2028-02-29").unwrap();
        assert_eq!(Day::of(leap.number() + 1).to_string(), "2028-03-01");
        assert_eq!(Day::of(leap.number() + 366).to_string(), "2029-03-01");
    }

    #[test]
    fn what_is_no_day_is_none() {
        for text in [
            "",
            "2027-1-1",
            "2027-02-29",
            "2027-13-01",
            "2027-00-10",
            "2027-01-32",
            "2027-01-01-01",
            "가나-01-01",
            "+027-01-01",
        ] {
            assert_eq!(Day::read(text), None, "{text}");
        }
        assert_eq!(Day::read("2999-12-31").unwrap().year, 2999);
    }

    #[test]
    fn today_is_a_day() {
        let today = Day::today();
        assert_eq!(Day::read(&today.to_string()), Some(today));
        assert_eq!(clock().len(), 5);
    }
}
