//! Days and times in what somebody types: in the title of a new event ("Lunch with Sam fri 12:30-13:15") and under "Go to a
//! date". English, as the interface is. Names of people are never read as anything.
//!
//! What could be something else stays words: "Release 2.4", "24/7", "Chapter 3-4", "Sun cream". It is shown in words before
//! anything is saved, so what was read wrongly is seen.

use my_mail_model::{Day, Weekday};
use my_mail_search::DateOrder;

use super::days::{DAY_MINUTES, WorkWeek, week_number};
use crate::times::{parse_time, plus_months};

const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

const WEEKDAYS: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

/// Three letters are enough for a weekday; these longer ones are written too.
const SHORT_WEEKDAYS: [(&str, usize); 3] = [("tues", 1), ("thur", 3), ("thurs", 3)];

/// Weekdays in three letters that are other words as well.
const OTHER_WORDS: [&str; 3] = ["wed", "sat", "sun"];

/// What the title of a new event says about its time.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Quick {
    /// The title without it. When nothing would be left, all that was typed.
    pub title: String,
    /// The day.
    pub day: Option<Day>,
    /// When it starts, in minutes since midnight.
    pub from: Option<u16>,
    /// When it ends; on the next day when that is not after the start.
    pub until: Option<u16>,
}

impl std::fmt::Debug for Quick {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Quick")
            .field("day", &self.day)
            .field("from", &self.from)
            .field("until", &self.until)
            .finish_non_exhaustive()
    }
}

/// A word in lower case, without the comma or the bracket at its end.
fn plain(word: &str) -> String {
    word.trim_matches([',', ';', '(', ')']).to_lowercase()
}

fn number<T: std::str::FromStr>(text: &str, digits: std::ops::RangeInclusive<usize>) -> Option<T> {
    let is_plain = digits.contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit());
    is_plain.then(|| text.parse().ok()).flatten()
}

fn weekday(word: &str) -> Option<Weekday> {
    let word = word.strip_suffix('.').unwrap_or(word);
    let full = WEEKDAYS
        .iter()
        .position(|name| *name == word || (word.len() == 3 && name.starts_with(word)));
    let place = full.or_else(|| {
        let short = SHORT_WEEKDAYS.iter().find(|(name, _)| *name == word);
        short.map(|(_, place)| *place)
    })?;
    Weekday::ALL.get(place).copied()
}

fn month(word: &str) -> Option<u8> {
    let word = word.strip_suffix('.').unwrap_or(word);
    let place = MONTHS.iter().position(|name| {
        *name == word
            || (word.len() == 3 && name.starts_with(word))
            || (word == "sept" && *name == "september")
    })?;
    u8::try_from(place + 1).ok()
}

/// "15", "15th", "15.".
fn date(word: &str) -> Option<u8> {
    let digits = ["st", "nd", "rd", "th", "."]
        .iter()
        .find_map(|end| word.strip_suffix(end))
        .unwrap_or(word);
    number(digits, 1..=2)
}

/// The next day with this date, from today on.
fn coming(month: u8, date: u8, today: Day) -> Option<Day> {
    let (year, ..) = today.date();
    // 29 February can be eight years ahead.
    (0..=8)
        .filter_map(|ahead| Day::new(year + ahead, month, date))
        .find(|day| *day >= today)
}

/// "22/12", "22/12/2026", "22.12.", "22.12.2026", "2026-12-22". A date that only one order can mean is read as that one.
fn numeric(word: &str, today: Day, order: DateOrder) -> Option<Day> {
    let split = |by: char| -> Vec<&str> { word.split(by).collect() };
    if let [year, month, date] = split('-')[..] {
        return Day::new(
            number(year, 4..=4)?,
            number(month, 2..=2)?,
            number(date, 2..=2)?,
        );
    }
    let of = |date: &str, month: &str, year: Option<&str>| {
        let (date, month) = (number(date, 1..=2)?, number(month, 1..=2)?);
        match year {
            None => coming(month, date, today),
            Some(year) => {
                let short = number::<u16>(year, 2..=2).map(|year| 2_000 + year);
                Day::new(short.or_else(|| number(year, 4..=4))?, month, date)
            }
        }
    };
    match split('.')[..] {
        // Without its second dot it is a number: "2.4".
        [date, month, ""] => return of(date, month, None),
        [date, month, year] => return of(date, month, Some(year)),
        _ => {}
    }
    let (one, other, year) = match split('/')[..] {
        ["24", "7"] => return None,
        [one, other] => (one, other, None),
        [one, other, year] => (one, other, Some(year)),
        _ => return None,
    };
    let (first, second) = match order {
        DateOrder::DayFirst => (of(one, other, year), of(other, one, year)),
        DateOrder::MonthFirst => (of(other, one, year), of(one, other, year)),
    };
    first.or(second)
}

/// Reads a day at the beginning of some words: the day, and how many of them say it.
fn day_at(words: &[String], today: Day, order: DateOrder) -> Option<(Day, usize)> {
    let word = |index: usize| words.get(index).map_or("", String::as_str);
    let next = |weekday: Weekday| {
        let ahead = (weekday as i32 - i32::from(today.weekday())).rem_euclid(7);
        today.plus(ahead)
    };
    match word(0) {
        "today" => return Some((today, 1)),
        "tomorrow" => return Some((today.plus(1), 1)),
        "this" => return weekday(word(1)).map(|day| (next(day), 2)),
        // That of the week after this one.
        "next" => {
            let day = weekday(word(1))?;
            let monday = today.plus(7 - i32::from(today.weekday()));
            return Some((monday.plus(day as i32), 2));
        }
        "in" => {
            let count: i32 = number(word(1), 1..=3)?;
            return match word(2) {
                "day" | "days" => Some((today.plus(count), 3)),
                "week" | "weeks" => Some((today.plus(count * 7), 3)),
                "month" | "months" => Some((plus_months(today, count), 3)),
                _ => None,
            };
        }
        _ => {}
    }
    let dated = |month: u8, date: u8| {
        // A number after it can be its year, or the hour: "15 dec 12:30" and "15 dec 2026".
        match number::<u16>(word(2), 4..=4).filter(|year| (1_900..=2_200).contains(year)) {
            Some(year) => Some((Day::new(year, month, date)?, 3)),
            None => Some((coming(month, date, today)?, 2)),
        }
    };
    if let (Some(date), Some(month)) = (date(word(0)), month(word(1))) {
        return dated(month, date);
    }
    if let (Some(month), Some(date)) = (month(word(0)), date(word(1))) {
        return dated(month, date);
    }
    if let Some(day) = weekday(word(0)) {
        // "Fri 18 December" is one day, and the date says which.
        if let Some((dated, count)) = day_at_date(&words[1..], today, order) {
            return Some((dated, count + 1));
        }
        return Some((next(day), 1));
    }
    numeric(word(0), today, order).map(|day| (day, 1))
}

/// As [`day_at`], for a day that is said by its date.
fn day_at_date(words: &[String], today: Day, order: DateOrder) -> Option<(Day, usize)> {
    let first = words.first()?;
    let is_date =
        first.starts_with(|letter: char| letter.is_ascii_digit()) || month(first).is_some();
    is_date.then(|| day_at(words, today, order)).flatten()
}

/// How sure it is that some words are a time.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Said {
    /// As it is: "12:30", "3pm".
    Plainly,
    /// After "at" or "from", or beside a day: "at 9", "fri 9-10".
    Beside,
}

/// A time of day in minutes, and whether it says which half of the day it is.
fn time(text: &str, said: Said) -> Option<(u16, bool)> {
    let has_half = ["am", "pm"].iter().any(|half| text.ends_with(half));
    let is_plain = has_half || text.contains(':');
    if !is_plain && (said == Said::Plainly || text.len() > 5) {
        return None;
    }
    let (hour, minute) = parse_time(text)?;
    Some((u16::from(hour) * 60 + u16::from(minute), has_half))
}

/// Two times that belong together: "3-4pm" is in the afternoon as a whole, "11-1pm" is not.
fn span(from: &str, until: &str, said: Said) -> Option<(u16, u16)> {
    // One that is plainly a time makes the other one too.
    let said = if time(from, Said::Plainly)
        .or(time(until, Said::Plainly))
        .is_some()
    {
        Said::Beside
    } else {
        said
    };
    let ((mut start, own), (end, other)) = (time(from, said)?, time(until, said)?);
    let noon = DAY_MINUTES / 2;
    if other && !own && start <= noon && end > noon && start % noon + noon < end {
        start = start % noon + noon;
    }
    (start != end).then_some((start, end))
}

type Times = (u16, Option<u16>);

/// Reads a time at the beginning of some words, and how many of them say it.
fn time_at(words: &[String], beside: bool) -> Option<(Times, usize)> {
    let word = |index: usize| words.get(index).map_or("", String::as_str);
    let (said, skip) = match word(0) {
        "at" | "from" => (Said::Beside, 1),
        _ if beside => (Said::Beside, 0),
        _ => (Said::Plainly, 0),
    };
    // "3 pm" is one time in two words.
    let joined = |index: usize| match word(index + 1) {
        half @ ("am" | "pm") => (format!("{}{half}", word(index)), 2),
        _ => (word(index).to_owned(), 1),
    };
    let (first, count) = joined(skip);
    let after = skip + count;
    if let Some((from, until)) = first.split_once(['-', '–', '—'])
        && let Some((start, end)) = span(from, until, said)
    {
        return Some(((start, Some(end)), after));
    }
    if matches!(word(after), "-" | "–" | "—" | "to" | "until" | "till") {
        let (last, more) = joined(after + 1);
        if let Some((start, end)) = span(&first, &last, said) {
            return Some(((start, Some(end)), after + 1 + more));
        }
    }
    let (start, _) = time(&first, said)?;
    Some(((start, None), after))
}

/// Reads the first day and the first time in the title of a new event. `today` is where the user is.
#[must_use]
pub fn read_title(text: &str, today: Day, order: DateOrder) -> Quick {
    let words: Vec<&str> = text.split_whitespace().collect();
    let plain: Vec<String> = words.iter().map(|word| plain(word)).collect();
    let mut is_used = vec![false; words.len()];
    let mut take = |from: usize, count: usize| {
        for used in is_used.iter_mut().skip(from).take(count) {
            *used = true;
        }
    };
    let day = (0..words.len()).find_map(|at| {
        let (day, count) = day_at(&plain[at..], today, order)?;
        // "Sun cream" and "The sat nav": these are days at the end of the title, or with more beside them that says when.
        let is_short = count == 1 && OTHER_WORDS.contains(&plain[at].as_str());
        let is_word = is_short
            && at + 1 < words.len()
            && time_at(&plain[at + 1..], true).is_none()
            && !(at > 0 && (plain[at - 1] == "on" || time_before(&plain, at)));
        (!is_word).then_some((day, at, count))
    });
    let mut quick = Quick::default();
    let mut day_words = 0..0;
    if let Some((found, mut at, mut count)) = day {
        if at > 0 && plain[at - 1] == "on" {
            at -= 1;
            count += 1;
        }
        take(at, count);
        quick.day = Some(found);
        day_words = at..at + count;
    }
    let time = (0..words.len())
        .filter(|at| !day_words.contains(at))
        .find_map(|at| {
            // What is said of the time doesn't go over the day.
            let end = if at < day_words.start {
                day_words.start
            } else {
                words.len()
            };
            let is_beside = !day_words.is_empty() && at == day_words.end;
            let (times, count) = time_at(&plain[at..end], is_beside)?;
            Some((times, at, count))
        });
    if let Some(((from, until), at, count)) = time {
        take(at, count);
        (quick.from, quick.until) = (Some(from), until);
    }
    let rest: Vec<&str> = words
        .iter()
        .zip(&is_used)
        .filter(|(_, used)| !**used)
        .map(|(word, _)| *word)
        .collect();
    let title = rest.join(" ");
    let title = title.trim_end_matches([',', ';', ' ']);
    quick.title = if title.is_empty() {
        words.join(" ")
    } else {
        title.to_owned()
    };
    quick
}

/// Whether the word before `at` ends a time.
fn time_before(plain: &[String], at: usize) -> bool {
    let is_time =
        |from: usize| time_at(&plain[from..at], false).is_some_and(|(_, count)| from + count == at);
    (at.saturating_sub(4)..at).any(is_time)
}

/// The day somebody means under "Go to a date": "4 jan", "tomorrow", "week 2", "march 2027". A week is its first day, a month
/// its first. `None` for what says no day.
#[must_use]
pub fn day_named(text: &str, today: Day, order: DateOrder, week: &WorkWeek) -> Option<Day> {
    let words: Vec<String> = text.split_whitespace().map(plain).collect();
    let words = match words.first().map(String::as_str) {
        Some("on" | "the") => &words[1..],
        _ => &words[..],
    };
    let texts: Vec<&str> = words.iter().map(String::as_str).collect();
    let (year, this_month, _) = today.date();
    let year_of = |text: &str| number::<u16>(text, 4..=4);
    match texts[..] {
        [] => return None,
        ["yesterday"] => return Some(today.plus(-1)),
        ["this", "week"] => return Some(week.start_of_week(today)),
        ["next", "week"] => return Some(week.start_of_week(today).plus(7)),
        ["last", "week"] => return Some(week.start_of_week(today).plus(-7)),
        ["next", "month"] => return Some(first_of(plus_months(today, 1))),
        ["last", "month"] => return Some(first_of(plus_months(today, -1))),
        ["week", count] => {
            let count: u8 = number(count, 1..=2)?;
            // This one, or the next that is called so.
            return (0..=106)
                .map(|ahead| week.start_of_week(today).plus(ahead * 7))
                .find(|first| week_number(*first, week.starts) == count);
        }
        ["week", count, year] => {
            let (count, year): (u8, u16) = (number(count, 1..=2)?, year_of(year)?);
            let from = week.start_of_week(Day::new(year, 1, 4)?).plus(-7);
            // The first weeks of a year and its last ones can have the same number.
            let first = (0..3)
                .map(|ahead| from.plus(ahead * 7))
                .find(|first| week_number(*first, week.starts) == 1)?;
            let found = first.plus((i32::from(count) - 1) * 7);
            return (week_number(found, week.starts) == count).then_some(found);
        }
        [name] => {
            if let Some(month) = month(name) {
                return Day::new(year + u16::from(month < this_month), month, 1);
            }
        }
        [name, said] => {
            if let (Some(month), Some(year)) = (month(name), year_of(said)) {
                return Day::new(year, month, 1);
            }
        }
        _ => {}
    }
    let (day, count) = day_at(words, today, order)?;
    (count == words.len()).then_some(day)
}

fn first_of(day: Day) -> Day {
    day.plus(1 - i32::from(day.date().2))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::super::days::tests::day;
    use super::*;

    /// Tuesday 15 December 2026.
    fn today() -> Day {
        day(2026, 12, 15)
    }

    fn read(text: &str) -> String {
        let quick = read_title(text, today(), DateOrder::DayFirst);
        let clock = |minutes: Option<u16>| {
            minutes.map_or("-".to_owned(), |at| {
                format!("{:02}:{:02}", at / 60, at % 60)
            })
        };
        let day = quick.day.map_or("-".to_owned(), |day| day.to_string());
        format!(
            "{} | {day} | {} {}",
            quick.title,
            clock(quick.from),
            clock(quick.until)
        )
    }

    #[test]
    fn a_title_says_when() {
        for (text, expected) in [
            (
                "Lunch with Sam fri 12:30-13:15",
                "Lunch with Sam | 2026-12-18 | 12:30 13:15",
            ),
            (
                "fri 12:30 Lunch with Sam",
                "Lunch with Sam | 2026-12-18 | 12:30 -",
            ),
            ("Lunch fri with Sam", "Lunch with Sam | 2026-12-18 | - -"),
            ("Lunch on sat with Sam", "Lunch with Sam | 2026-12-19 | - -"),
            ("Lunch with Sam sat", "Lunch with Sam | 2026-12-19 | - -"),
            (
                "Lunch 12:30 sat with Sam",
                "Lunch with Sam | 2026-12-19 | 12:30 -",
            ),
            (
                "Lunch 12:30 fri with Sam",
                "Lunch with Sam | 2026-12-18 | 12:30 -",
            ),
            ("Dentist tomorrow at 9", "Dentist | 2026-12-16 | 09:00 -"),
            ("Dentist at 9 tomorrow", "Dentist | 2026-12-16 | 09:00 -"),
            (
                "Dentist on 4 jan, 9-10",
                "Dentist | 2027-01-04 | 09:00 10:00",
            ),
            ("Call Ann 3-4pm", "Call Ann | - | 15:00 16:00"),
            ("Call Ann 11-1pm", "Call Ann | - | 11:00 13:00"),
            ("Call Ann from 3 to 4 pm", "Call Ann | - | 15:00 16:00"),
            ("Call Ann 3 pm", "Call Ann | - | 15:00 -"),
            ("Night train 22:00 – 6:30", "Night train | - | 22:00 06:30"),
            ("Offsite 15 dec 2027", "Offsite | 2027-12-15 | - -"),
            (
                "Offsite Fri 18 December 14:00",
                "Offsite | 2026-12-18 | 14:00 -",
            ),
            ("Offsite December 14th", "Offsite | 2027-12-14 | - -"),
            ("Review next tuesday", "Review | 2026-12-22 | - -"),
            ("Review this friday", "Review | 2026-12-18 | - -"),
            ("Review tuesday 9:15", "Review | 2026-12-15 | 09:15 -"),
            ("Review in 2 weeks", "Review | 2026-12-29 | - -"),
            ("Review in 1 month", "Review | 2027-01-15 | - -"),
            ("Tax 31/1", "Tax | 2027-01-31 | - -"),
            ("Tax 31.1. 8:00", "Tax | 2027-01-31 | 08:00 -"),
            ("Tax 31.01.27", "Tax | 2027-01-31 | - -"),
            ("Tax 2027-01-31", "Tax | 2027-01-31 | - -"),
            // All of it says when: it is the title too.
            ("tomorrow 9:00", "tomorrow 9:00 | 2026-12-16 | 09:00 -"),
        ] {
            assert_eq!(read(text), expected, "{text}");
        }
    }

    #[test]
    fn words_stay_words() {
        for text in [
            "Release week 2.4",
            "Support 24/7",
            "Read chapter 3-4",
            "Sun cream for Ann",
            "Update the sat nav",
            "May the fourth",
            "Q1 planning",
            "Room 12",
            "Run 5 k in march",
            "Lunch with April",
            "Ratio 16:99",
            "In 3 parts",
            "Meet Ann at the station",
            "31/2",
            "Meeting at 25",
            "from here to there",
            "",
        ] {
            let quick = read_title(text, today(), DateOrder::DayFirst);
            let words = Quick {
                title: text.to_owned(),
                ..Quick::default()
            };
            assert_eq!(quick, words, "{text}");
        }
    }

    #[test]
    fn numbers_are_read_in_the_users_order() {
        let read = |text, order| read_title(text, today(), order).day;
        assert_eq!(read("Tax 5/6", DateOrder::DayFirst), Some(day(2027, 6, 5)));
        assert_eq!(
            read("Tax 5/6", DateOrder::MonthFirst),
            Some(day(2027, 5, 6))
        );
        assert_eq!(
            read("Tax 22/12", DateOrder::MonthFirst),
            Some(day(2026, 12, 22))
        );
        assert_eq!(
            read("Tax 29/2", DateOrder::DayFirst),
            Some(day(2028, 2, 29))
        );
    }

    #[test]
    fn a_date_can_be_gone_to() {
        let monday = WorkWeek::default();
        let go = |text| day_named(text, today(), DateOrder::DayFirst, &monday);
        for (text, expected) in [
            ("4 jan", day(2027, 1, 4)),
            ("tomorrow", day(2026, 12, 16)),
            ("Yesterday", day(2026, 12, 14)),
            ("week 2", day(2027, 1, 11)),
            ("week 51", day(2026, 12, 14)),
            ("week 53 2026", day(2026, 12, 28)),
            ("week 1 2026", day(2025, 12, 29)),
            ("next week", day(2026, 12, 21)),
            ("last week", day(2026, 12, 7)),
            ("this week", day(2026, 12, 14)),
            ("next month", day(2027, 1, 1)),
            ("last month", day(2026, 11, 1)),
            ("march", day(2027, 3, 1)),
            ("December", day(2026, 12, 1)),
            ("march 2030", day(2030, 3, 1)),
            ("on friday", day(2026, 12, 18)),
            ("22.12.2025", day(2025, 12, 22)),
        ] {
            assert_eq!(go(text), Some(expected), "{text}");
        }
        for text in [
            "",
            "xyz",
            "week",
            "week 0",
            "week 54",
            "week 53 2027",
            "4 jan maybe",
            "31 feb",
            "15",
        ] {
            assert_eq!(go(text), None, "{text}");
        }
        let sunday = WorkWeek {
            starts: Weekday::Sunday,
            ..monday
        };
        assert_eq!(
            day_named("week 2", today(), DateOrder::DayFirst, &sunday),
            Some(day(2027, 1, 3))
        );
    }

    proptest! {
        #[test]
        fn anything_can_be_typed(text in "\\PC{0,60}") {
            let quick = read_title(&text, today(), DateOrder::DayFirst);
            prop_assert!(quick.from.is_none_or(|at| at < DAY_MINUTES));
            prop_assert!(quick.until.is_none_or(|at| at < DAY_MINUTES && quick.from.is_some()));
            prop_assert_eq!(quick.title.is_empty(), text.split_whitespace().next().is_none());
            let _ = day_named(&text, today(), DateOrder::MonthFirst, &WorkWeek::default());
        }

        #[test]
        fn words_like_dates_never_break(words in proptest::collection::vec(
            proptest::sample::select(&[
                "fri", "at", "from", "to", "9", "9-10", "-", "3pm", "pm", "dec", "15", "2026", "in", "2", "weeks",
                "next", "on", "12:30", "week", "31.1.", "é", "Ann",
            ][..]),
            0..8,
        )) {
            let text = words.join(" ");
            let quick = read_title(&text, today(), DateOrder::DayFirst);
            // What is left are words that were typed, in their order.
            let mut left = words.iter();
            for word in quick.title.split_whitespace() {
                prop_assert!(left.any(|typed| *typed == word), "{} in {}", word, text);
            }
            let _ = day_named(&text, today(), DateOrder::DayFirst, &WorkWeek::default());
        }
    }
}
