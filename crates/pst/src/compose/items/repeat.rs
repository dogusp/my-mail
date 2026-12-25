//! How an appointment repeats: `PidLidAppointmentRecur` ([MS-OXOCAL] 2.2.1.44).
//!
//! All its times are minutes since 1601 on the clock of the series' own time zone. It says the rule, the days that are
//! left out, and what is different about single ones; a day that was changed stands among those left out too.

use jiff::civil::{Date, DateTime, Weekday};
use jiff::{SignedDuration, ToSpan as _};
use my_mail_ical::{CalendarTime, Frequency, Rule, WeekdayOf};

use super::bytes::Bytes;

/// The most days that are left out, and the most that are changed, that are read. Ten years of a daily meeting are fewer.
pub(super) const MOST_LEFT_OUT: usize = 20_000;
pub(super) const MOST_CHANGED: usize = 2000;
const DAY: u32 = 1440;
/// The version of the writer from which on a changed day has a colour of its own.
const WITH_COLOUR: u32 = 0x3009;

/// What an exception says otherwise ([MS-OXOCAL] 2.2.1.44.2, `OverrideFlags`).
mod says {
    pub(super) const SUBJECT: u16 = 0x0001;
    pub(super) const MEETING_TYPE: u16 = 0x0002;
    pub(super) const REMINDER_DELTA: u16 = 0x0004;
    pub(super) const REMINDER: u16 = 0x0008;
    pub(super) const LOCATION: u16 = 0x0010;
    pub(super) const SHOWN_AS: u16 = 0x0020;
    pub(super) const FILES: u16 = 0x0040;
    pub(super) const ALL_DAY: u16 = 0x0080;
    pub(super) const COLOUR: u16 = 0x0100;
    pub(super) const BODY: u16 = 0x0200;
}

/// A text of a changed day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Words {
    /// In the code page of the item.
    Narrow(Vec<u8>),
    /// UTF-16.
    Wide(Vec<u8>),
}

/// What is different about one time of a series.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Changed {
    /// When it was to begin, in minutes.
    pub(super) original: u32,
    /// When it begins and ends.
    pub(super) start: u32,
    pub(super) end: u32,
    pub(super) subject: Option<Words>,
    pub(super) location: Option<Words>,
    pub(super) reminder: Option<bool>,
    pub(super) reminder_delta: Option<i32>,
    pub(super) shown_as: Option<u32>,
    pub(super) all_day: Option<bool>,
    /// Whether it has files, and a text, of its own. They are in a message inside the item.
    pub(super) has_files: bool,
    pub(super) has_body: bool,
}

/// When a series ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Never,
    Count(u32),
    On(Date),
}

/// By what it repeats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pattern {
    Days {
        every: u32,
    },
    Weeks {
        every: u32,
        on: u32,
    },
    /// On a day of the month; the last one in a month that has not so many.
    Months {
        every: u32,
        day: i8,
    },
    /// On the first (1) to the fourth, or the last (5), of the days in `on`.
    Weekdays {
        every: u32,
        on: u32,
        which: u8,
    },
}

/// A repetition, as it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Repeat {
    /// `None` for one of another calendar than ours, or a kind nobody knows.
    pattern: Option<Pattern>,
    is_yearly: bool,
    week_start: Weekday,
    end: End,
    /// When the first one begins and ends.
    pub(super) first: (DateTime, DateTime),
    /// When each begins, in minutes after midnight.
    start: u32,
    /// The days that are left out, without those that are only changed.
    pub(super) left_out: Vec<Date>,
    pub(super) changed: Vec<Changed>,
    /// Some of what was changed, or left out, could not be read, or is more than any series has.
    pub(super) is_cut: bool,
}

/// The time so many minutes after the beginning of 1601.
pub(super) fn clock(minutes: u32) -> Option<DateTime> {
    let start = DateTime::constant(1601, 1, 1, 0, 0, 0, 0);
    let span = SignedDuration::from_mins(i64::from(minutes));
    start.checked_add(span).ok()
}

/// The minutes after the beginning of 1601.
pub(super) fn minutes(at: DateTime) -> Option<u32> {
    let start = DateTime::constant(1601, 1, 1, 0, 0, 0, 0);
    u32::try_from(at.duration_since(start).as_mins()).ok()
}

/// The days of the week in some bits, Monday first.
fn weekdays(bits: u32) -> Vec<WeekdayOf> {
    let mut days = (0..7_i8)
        .filter(|day| bits >> day & 1 == 1)
        .filter_map(|day| Weekday::from_sunday_zero_offset(day).ok())
        .map(WeekdayOf::every)
        .collect::<Vec<_>>();
    days.sort_unstable();
    days
}

impl Repeat {
    /// Reads it. `None` when it says no rule and no first day.
    pub(super) fn read(bytes: &[u8]) -> Option<Self> {
        let mut rest = Bytes(bytes);
        let _versions = rest.take(4)?;
        let (frequency, kind, calendar) = (rest.u16()?, rest.u16()?, rest.u16()?);
        let _first_date_time = rest.u32()?;
        let (period, _sliding) = (rest.u32()?, rest.u32()?);
        let is_yearly = frequency == 0x200d;
        // Those whose months are not ours: Hijri, Hebrew, and those of the moon.
        let is_ours = !matches!(calendar, 6 | 8 | 0xe..=0x17);
        let pattern = match kind {
            0 => period.is_multiple_of(DAY).then_some(Pattern::Days {
                every: period / DAY,
            }),
            1 => Some(Pattern::Weeks {
                every: period,
                on: rest.u32()? & 0x7f,
            }),
            2 | 4 | 0xa | 0xc => {
                let day = rest.u32()?;
                let day = if kind == 4 { 31 } else { day };
                let day = i8::try_from(day).ok().filter(|day| (1..=31).contains(day));
                day.map(|day| Pattern::Months { every: period, day })
                    .filter(|_| kind < 0xa && is_ours)
            }
            3 | 0xb => {
                let (on, which) = (rest.u32()? & 0x7f, rest.u32()?);
                let which = u8::try_from(which).ok().filter(|n| (1..=5).contains(n));
                which
                    .map(|which| Pattern::Weekdays {
                        every: period,
                        on,
                        which,
                    })
                    .filter(|_| kind == 3 && is_ours)
            }
            _ => return None,
        };
        let (end, count) = (rest.u32()?, rest.u32()?);
        let first_weekday = rest.u32()?;
        let (deleted, modified) = (rest.numbers()?, rest.numbers()?);
        let (first, last) = (clock(rest.u32()?)?.date(), rest.u32()?);
        let end = match end {
            0x2021 => clock(last).map_or(End::Never, |last| End::On(last.date())),
            0x2022 if count > 0 => End::Count(count),
            _ => End::Never,
        };
        let mut repeat = Self {
            pattern: pattern.filter(Pattern::is_possible),
            is_yearly,
            week_start: i8::try_from(first_weekday)
                .ok()
                .and_then(|day| Weekday::from_sunday_zero_offset(day).ok())
                .unwrap_or(Weekday::Sunday),
            end,
            first: (first.at(0, 0, 0, 0), first.at(0, 0, 0, 0)),
            start: 0,
            left_out: Vec::new(),
            changed: Vec::new(),
            is_cut: false,
        };
        repeat.times(rest, modified.len())?;
        repeat.leave_out(deleted);
        Some(repeat)
    }

    /// Reads what follows the rule: the times of day, and what is changed. `None` when they are later than any clock shows.
    fn times(&mut self, mut rest: Bytes<'_>, modified: usize) -> Option<()> {
        let mut head = || {
            let _reader = rest.u32()?;
            Some((rest.u32()?, rest.u32()?, rest.u32()?, rest.u16()?))
        };
        let Some((version, start, end, count)) = head() else {
            self.is_cut = true;
            return Some(());
        };
        self.start = start;
        let first = self.start_on(self.first.0.date())?;
        let length = i64::from(end.saturating_sub(start)).minutes();
        self.first = (first, first.checked_add(length).ok()?);
        for _ in 0..count {
            match Changed::read(&mut rest).filter(|_| self.changed.len() < MOST_CHANGED) {
                Some((changed, _)) if clock(changed.original).is_none() => self.is_cut = true,
                Some((changed, flags)) => self.changed.push(Changed {
                    has_files: flags & says::FILES != 0,
                    has_body: flags & says::BODY != 0,
                    ..changed
                }),
                None => {
                    self.is_cut = true;
                    return Some(());
                }
            }
        }
        self.is_cut |= self.changed.len() < modified;
        // The same texts again, in letters of every language. Without them there are still the others.
        if rest.sized().is_none() {
            return Some(());
        }
        for changed in &mut self.changed {
            if changed.read_more(&mut rest, version).is_none() {
                break;
            }
        }
        Some(())
    }

    fn leave_out(&mut self, deleted: Vec<u32>) {
        let mut changed = self
            .changed
            .iter()
            .map(|changed| changed.original / DAY)
            .collect::<Vec<_>>();
        changed.sort_unstable();
        let mut days = deleted
            .into_iter()
            .map(|at| at / DAY)
            .filter(|day| changed.binary_search(day).is_err())
            .collect::<Vec<_>>();
        days.sort_unstable();
        days.dedup();
        self.is_cut |= days.len() > MOST_LEFT_OUT;
        days.truncate(MOST_LEFT_OUT);
        let days = days.into_iter().filter_map(|day| clock(day * DAY));
        self.left_out = days.map(DateTime::date).collect();
    }

    /// The rule; `None` when it is one that cannot be said here.
    pub(super) fn rule(&self) -> Option<Rule> {
        let mut rule = Rule::every(Frequency::Daily);
        let months = |rule: &mut Rule, every: u32| {
            // Outlook counts years in months.
            if self.is_yearly && every.is_multiple_of(12) {
                rule.frequency = Frequency::Yearly;
                rule.interval = every / 12;
                rule.months = vec![self.first.0.month().unsigned_abs()];
            } else {
                rule.frequency = Frequency::Monthly;
                rule.interval = every;
            }
        };
        match self.pattern? {
            Pattern::Days { every } => rule.interval = every,
            Pattern::Weeks { every, on } => {
                rule.frequency = Frequency::Weekly;
                rule.interval = every;
                rule.weekdays = weekdays(on);
                rule.week_start = self.week_start;
            }
            Pattern::Months { every, day } => {
                months(&mut rule, every);
                match day {
                    31 => rule.month_days = vec![-1],
                    // The last one there is of these.
                    29 | 30 => {
                        rule.month_days = (28..=day).collect();
                        rule.positions = vec![-1];
                    }
                    _ => rule.month_days = vec![day],
                }
            }
            Pattern::Weekdays { every, on, which } => {
                months(&mut rule, every);
                let which = if which == 5 { -1 } else { which.cast_signed() };
                rule.weekdays = weekdays(on);
                if let [only] = rule.weekdays.as_mut_slice() {
                    *only = WeekdayOf::nth(which, only.day());
                } else {
                    rule.positions = vec![i16::from(which)];
                }
            }
        }
        match self.end {
            End::Never => {}
            End::Count(count) => rule.count = Some(count),
            End::On(day) => rule.until = Some(CalendarTime::Day(day)),
        }
        Some(rule)
    }

    /// When the one that was to be on `day` begins.
    pub(super) fn start_on(&self, day: Date) -> Option<DateTime> {
        let midnight = day.at(0, 0, 0, 0);
        midnight.checked_add(i64::from(self.start).minutes()).ok()
    }
}

impl Pattern {
    /// Whether there is a rule for it, and one that anything fits.
    const fn is_possible(&self) -> bool {
        match *self {
            Self::Days { every } | Self::Months { every, .. } => every > 0,
            Self::Weeks { every, on } | Self::Weekdays { every, on, .. } => every > 0 && on != 0,
        }
    }
}

impl Changed {
    /// Reads one, with what it says otherwise.
    fn read(rest: &mut Bytes<'_>) -> Option<(Self, u16)> {
        let mut changed = Self {
            start: rest.u32()?,
            end: rest.u32()?,
            original: rest.u32()?,
            ..Self::default()
        };
        let flags = rest.u16()?;
        let has = |what: u16| flags & what != 0;
        let words = |rest: &mut Bytes<'_>| {
            let _with_its_end = rest.u16()?;
            let size = rest.u16()?;
            Some(Words::Narrow(rest.take(usize::from(size))?.to_vec()))
        };
        if has(says::SUBJECT) {
            changed.subject = Some(words(rest)?);
        }
        if has(says::MEETING_TYPE) {
            rest.u32()?;
        }
        if has(says::REMINDER_DELTA) {
            changed.reminder_delta = Some(rest.i32()?);
        }
        if has(says::REMINDER) {
            changed.reminder = Some(rest.u32()? != 0);
        }
        if has(says::LOCATION) {
            changed.location = Some(words(rest)?);
        }
        if has(says::SHOWN_AS) {
            changed.shown_as = Some(rest.u32()?);
        }
        if has(says::FILES) {
            rest.u32()?;
        }
        if has(says::ALL_DAY) {
            changed.all_day = Some(rest.u32()? != 0);
        }
        if has(says::COLOUR) {
            rest.u32()?;
        }
        Some((changed, flags))
    }

    /// Reads what stands about it in the second list: its texts in UTF-16.
    fn read_more(&mut self, rest: &mut Bytes<'_>, version: u32) -> Option<()> {
        if version >= WITH_COLOUR {
            rest.sized()?;
        }
        rest.sized()?;
        if self.subject.is_none() && self.location.is_none() {
            return Some(());
        }
        let _times = rest.take(12)?;
        for words in [&mut self.subject, &mut self.location] {
            if words.is_some() {
                let count = usize::from(rest.u16()?);
                *words = Some(Words::Wide(rest.take(count * 2)?.to_vec()));
            }
        }
        rest.sized()?;
        Some(())
    }
}

#[cfg(test)]
pub(super) mod tests {
    use jiff::civil::date;
    use proptest::prelude::*;

    use super::*;

    /// 3 March 2014, a Monday, in minutes.
    fn day(after: i64) -> u32 {
        let day = date(2014, 3, 3).checked_add(after.days()).unwrap();
        minutes(day.at(0, 0, 0, 0)).unwrap()
    }

    /// A repetition as Outlook packs it: from 10:00 to 11:00, from 3 March 2014.
    struct Packed {
        frequency: u16,
        kind: u16,
        calendar: u16,
        period: u32,
        specific: Vec<u32>,
        end: (u32, u32, u32),
        deleted: Vec<u32>,
        modified: Vec<u32>,
        rest: Vec<u8>,
    }

    impl Packed {
        fn new(frequency: u16, kind: u16, period: u32, specific: &[u32]) -> Self {
            Self {
                frequency,
                kind,
                calendar: 0,
                period,
                specific: specific.to_vec(),
                end: (0x2023, 10, 0x5ae9_80df),
                deleted: Vec::new(),
                modified: Vec::new(),
                rest: Vec::new(),
            }
        }

        fn bytes(&self) -> Vec<u8> {
            let mut out = Vec::new();
            for short in [0x3004, 0x3004, self.frequency, self.kind, self.calendar] {
                out.extend(u16::to_le_bytes(short));
            }
            let mut long = |all: &[u32]| out.extend(all.iter().flat_map(|one| one.to_le_bytes()));
            long(&[0, self.period, 0]);
            long(&self.specific);
            long(&[self.end.0, self.end.1, 1]);
            for days in [&self.deleted, &self.modified] {
                long(&[u32::try_from(days.len()).unwrap()]);
                long(days);
            }
            long(&[day(0), self.end.2, 0x3006, 0x3009, 600, 660]);
            if self.rest.is_empty() {
                out.extend([0; 10]);
            }
            out.extend(&self.rest);
            out
        }

        fn rule(&self) -> Option<String> {
            Repeat::read(&self.bytes())
                .unwrap()
                .rule()
                .map(|rule| rule.to_string())
        }
    }

    #[test]
    fn every_kind_of_rule() {
        for (frequency, kind, period, specific, rule) in [
            (0x200a, 0, 1440, &[][..], "FREQ=DAILY"),
            (0x200a, 0, 4320, &[], "FREQ=DAILY;INTERVAL=3"),
            // Every weekday: a rule of weeks that Outlook calls daily.
            (0x200a, 1, 1, &[0x3e], "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR"),
            (0x200b, 1, 2, &[0x41], "FREQ=WEEKLY;INTERVAL=2;BYDAY=SA,SU"),
            (0x200c, 2, 1, &[3], "FREQ=MONTHLY;BYMONTHDAY=3"),
            (0x200c, 2, 1, &[31], "FREQ=MONTHLY;BYMONTHDAY=-1"),
            (0x200c, 4, 1, &[7], "FREQ=MONTHLY;BYMONTHDAY=-1"),
            (
                0x200c,
                2,
                1,
                &[30],
                "FREQ=MONTHLY;BYMONTHDAY=28,29,30;BYSETPOS=-1",
            ),
            (0x200c, 3, 3, &[0x4, 2], "FREQ=MONTHLY;INTERVAL=3;BYDAY=2TU"),
            (0x200c, 3, 1, &[0x20, 5], "FREQ=MONTHLY;BYDAY=-1FR"),
            (
                0x200c,
                3,
                1,
                &[0x3e, 5],
                "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1",
            ),
            (0x200d, 2, 12, &[3], "FREQ=YEARLY;BYMONTH=3;BYMONTHDAY=3"),
            (
                0x200d,
                3,
                24,
                &[0x2, 1],
                "FREQ=YEARLY;INTERVAL=2;BYMONTH=3;BYDAY=1MO",
            ),
            // No whole number of years.
            (0x200d, 2, 18, &[3], "FREQ=MONTHLY;INTERVAL=18;BYMONTHDAY=3"),
        ] {
            let packed = Packed::new(frequency, kind, period, specific);
            // Weeks begin on a Monday, which is not written.
            assert_eq!(packed.rule().as_deref(), Some(rule));
        }
    }

    #[test]
    fn rules_that_cannot_be_said() {
        for (kind, calendar, period, specific) in [
            // Of the Hijri calendar, by its kind and by its calendar.
            (0xa, 0, 1, &[3][..]),
            (0xb, 0, 1, &[2, 1]),
            (2, 6, 1, &[3]),
            (3, 0xf, 1, &[2, 1]),
            // Nothing fits them.
            (0, 0, 0, &[]),
            (0, 0, 1441, &[]),
            (1, 0, 1, &[0]),
            (1, 0, 0, &[2]),
            (2, 0, 1, &[32]),
            (2, 0, 1, &[0]),
            (3, 0, 1, &[2, 6]),
        ] {
            let mut packed = Packed::new(0x200c, kind, period, specific);
            packed.calendar = calendar;
            assert_eq!(packed.rule(), None, "{kind} {calendar} {period}");
            // Its first time is known all the same.
            let repeat = Repeat::read(&packed.bytes()).unwrap();
            let start = date(2014, 3, 3).at(10, 0, 0, 0);
            assert_eq!(repeat.first, (start, start + 1.hour()));
        }
        // Weeks and days are the same in every calendar.
        let mut packed = Packed::new(0x200b, 1, 1, &[2]);
        packed.calendar = 6;
        assert_eq!(packed.rule().as_deref(), Some("FREQ=WEEKLY;BYDAY=MO"));
        assert_eq!(Repeat::read(&Packed::new(0x200b, 7, 1, &[2]).bytes()), None);
    }

    #[test]
    fn every_kind_of_end() {
        let ends = |end| {
            let mut packed = Packed::new(0x200a, 0, 1440, &[]);
            packed.end = end;
            packed.rule().unwrap()
        };
        assert_eq!(ends((0x2021, 10, day(9))), "FREQ=DAILY;UNTIL=20140312");
        assert_eq!(ends((0x2022, 10, day(9))), "FREQ=DAILY;COUNT=10");
        assert_eq!(ends((0x2022, 0, day(9))), "FREQ=DAILY");
        assert_eq!(ends((0x2023, 10, day(9))), "FREQ=DAILY");
        assert_eq!(ends((0xffff_ffff, 10, day(9))), "FREQ=DAILY");
    }

    #[test]
    fn weeks_begin_where_the_user_had_them() {
        let bytes = Packed::new(0x200b, 1, 2, &[2]).bytes();
        let with = |first: u32| {
            let mut bytes = bytes.clone();
            // After the versions, the kinds, three numbers, the days, the end and the count.
            bytes[10 + 12 + 4 + 8..][..4].copy_from_slice(&first.to_le_bytes());
            Repeat::read(&bytes).unwrap().rule().unwrap().to_string()
        };
        let rule = "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO";
        assert_eq!(with(1), rule);
        assert_eq!(with(0), format!("{rule};WKST=SU"));
        assert_eq!(with(6), format!("{rule};WKST=SA"));
        assert_eq!(with(700), format!("{rule};WKST=SU"));
    }

    /// Two changed days: one with every field, one with only another time.
    fn with_changes() -> Packed {
        let mut packed = Packed::new(0x200a, 0, 1440, &[]);
        packed.deleted = vec![day(1), day(2), day(4), day(1)];
        packed.modified = vec![day(2), day(5)];
        let mut rest = 2_u16.to_le_bytes().to_vec();
        let long = |rest: &mut Vec<u8>, all: &[u32]| {
            rest.extend(all.iter().flat_map(|one| one.to_le_bytes()));
        };
        long(&mut rest, &[day(2) + 720, day(2) + 780, day(2) + 600]);
        rest.extend(0x03ff_u16.to_le_bytes());
        rest.extend([4, 0, 3, 0, b'A', b'?', b'c']);
        long(&mut rest, &[1, 5, 1]);
        rest.extend([3, 0, 2, 0, b'R', b'1']);
        long(&mut rest, &[3, 1, 1, 7]);
        long(&mut rest, &[day(5) + 840, day(5) + 900, day(4) + 600]);
        rest.extend(0_u16.to_le_bytes());
        // A reserved block, then what is said again.
        long(&mut rest, &[3]);
        rest.extend([9; 3]);
        long(&mut rest, &[4, 0, 2]);
        rest.extend([8; 2]);
        long(&mut rest, &[day(2) + 720, day(2) + 780, day(2) + 600]);
        for text in ["Aşc", "R1"] {
            rest.extend(
                u16::try_from(text.encode_utf16().count())
                    .unwrap()
                    .to_le_bytes(),
            );
            rest.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        }
        long(&mut rest, &[0, 4, 0, 0, 0]);
        packed.rest = rest;
        packed
    }

    fn wide(text: &str) -> Words {
        Words::Wide(text.encode_utf16().flat_map(u16::to_le_bytes).collect())
    }

    #[test]
    fn changed_days_and_those_left_out() {
        let repeat = Repeat::read(&with_changes().bytes()).unwrap();
        assert!(!repeat.is_cut);
        // The third day was changed, and so was the fifth, which went to the sixth.
        assert_eq!(repeat.left_out, [date(2014, 3, 4)]);
        let [first, second] = repeat.changed.as_slice() else {
            panic!("{repeat:?}");
        };
        let expected = Changed {
            original: day(2) + 600,
            start: day(2) + 720,
            end: day(2) + 780,
            subject: Some(wide("Aşc")),
            location: Some(wide("R1")),
            reminder: Some(true),
            reminder_delta: Some(5),
            shown_as: Some(3),
            all_day: Some(true),
            has_files: true,
            has_body: true,
        };
        assert_eq!(*first, expected);
        let expected = Changed {
            original: day(4) + 600,
            start: day(5) + 840,
            end: day(5) + 900,
            ..Changed::default()
        };
        assert_eq!(*second, expected);
    }

    #[test]
    fn what_is_cut_off_is_told() {
        let whole = with_changes();
        let bytes = whole.bytes();
        let head = bytes.len() - whole.rest.len();
        let first = Repeat::read(&bytes).unwrap();
        for end in 0..bytes.len() {
            let Some(repeat) = Repeat::read(&bytes[..end]) else {
                assert!(end < head, "{end}");
                continue;
            };
            assert_eq!(repeat.rule(), first.rule());
            assert_eq!(repeat.is_cut, repeat.changed.len() < 2, "{end}");
            if let Some(changed) = repeat.changed.first() {
                // In the letters of the code page until the others are there.
                assert!(changed.subject.is_some() && changed.location.is_some());
            }
        }
        // Fewer changes than days that say they were changed.
        let mut packed = with_changes();
        packed.modified.push(day(7));
        assert!(Repeat::read(&packed.bytes()).unwrap().is_cut);
    }

    #[test]
    fn there_is_a_most_of_everything() {
        let mut packed = Packed::new(0x200a, 0, 1440, &[]);
        packed.deleted = (0..20_001).map(day).collect();
        let repeat = Repeat::read(&packed.bytes()).unwrap();
        assert_eq!((repeat.left_out.len(), repeat.is_cut), (20_000, true));
        packed.deleted.pop();
        assert!(!Repeat::read(&packed.bytes()).unwrap().is_cut);

        packed.deleted.clear();
        let changes = |count: u16| {
            let mut rest = count.to_le_bytes().to_vec();
            for index in 0..count {
                let at = day(i64::from(index)) + 600;
                rest.extend(
                    [at + 60, at + 90, at]
                        .iter()
                        .flat_map(|one| one.to_le_bytes()),
                );
                rest.extend([0; 2]);
            }
            rest
        };
        for (count, is_cut) in [(2000, false), (2001, true)] {
            packed.rest = changes(count);
            let repeat = Repeat::read(&packed.bytes()).unwrap();
            assert_eq!((repeat.changed.len(), repeat.is_cut), (2000, is_cut));
        }
    }

    proptest! {
        #[test]
        fn any_bytes_are_read(bytes: Vec<u8>) {
            let _ = Repeat::read(&bytes);
        }

        /// One that is right but for some bytes: whatever comes out can be written and has its limits.
        #[test]
        fn changed_bytes_are_read(
            at in 0..300_usize,
            new in proptest::collection::vec(any::<u8>(), 1..5),
        ) {
            let mut bytes = with_changes().bytes();
            let at = at % (bytes.len() - new.len());
            bytes[at..at + new.len()].copy_from_slice(&new);
            if let Some(repeat) = Repeat::read(&bytes) {
                if let Some(rule) = repeat.rule() {
                    prop_assert_eq!(Rule::parse(&rule.to_string()).unwrap(), rule);
                }
                prop_assert!(repeat.first.0 <= repeat.first.1);
                prop_assert!(repeat.left_out.is_sorted());
                for changed in &repeat.changed {
                    prop_assert!(clock(changed.original).is_some());
                }
            }
        }

        #[test]
        fn minutes_and_clocks_are_the_same(at: u32) {
            let there = clock(at);
            prop_assert!(there.is_none_or(|there| minutes(there) == Some(at)));
        }
    }
}
