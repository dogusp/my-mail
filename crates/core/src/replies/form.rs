//! The form, what is true at the server, and the way between them. Pure, and CPU work for long texts.

use jiff::tz::TimeZone;
use my_mail_compose::Fragment;
use my_mail_graph::{OutsideAudience, WallTime};
use my_mail_model::Timestamp;
use my_mail_provider::{
    AutomaticReplies, AutomaticRepliesChange, Narrowed as NarrowedThere, ReplyPeriod,
};
use serde::{Deserialize, Serialize};

use super::view::{Narrowed, Outside, RepliesForm, RepliesMistake, RepliesMode, RepliesOn};
use super::zones;

/// How long an absence is suggested.
const A_WEEK: i64 = 7 * 24 * 60 * 60 * 1000;

const HOUR: i64 = 60 * 60 * 1000;

/// When they go out, in moments.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "KeptPeriod", into = "KeptPeriod")]
pub(super) enum Period {
    Off,
    /// Since when, where that is known.
    Always(Option<Timestamp>),
    Between(Timestamp, Timestamp),
}

/// A [`Period`] on the disk, in milliseconds since 1970.
#[derive(Serialize, Deserialize)]
enum KeptPeriod {
    Off,
    Always(Option<i64>),
    Between(i64, i64),
}

impl From<KeptPeriod> for Period {
    fn from(kept: KeptPeriod) -> Self {
        let moment = Timestamp::from_unix_millis;
        match kept {
            KeptPeriod::Off => Self::Off,
            KeptPeriod::Always(since) => Self::Always(since.map(moment)),
            KeptPeriod::Between(from, until) => Self::Between(moment(from), moment(until)),
        }
    }
}

impl From<Period> for KeptPeriod {
    fn from(period: Period) -> Self {
        match period {
            Period::Off => Self::Off,
            Period::Always(since) => Self::Always(since.map(Timestamp::unix_millis)),
            Period::Between(from, until) => Self::Between(from.unix_millis(), until.unix_millis()),
        }
    }
}

/// Parts of the replies that are changed for themselves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Parts {
    /// The start and the end. Both, when it is another thing that changed: whether they go out at all, or the zone.
    // An earlier version wrote down only whether one of them changed; what is no change is found out.
    #[serde(default = "both")]
    pub(super) times: [bool; 2],
    pub(super) outside: bool,
    /// The text for colleagues, which is the only one of a personal account, and the one for everyone else.
    pub(super) texts: [bool; 2],
}

const fn both() -> [bool; 2] {
    [true; 2]
}

impl Parts {
    pub(super) const NONE: Self = Self {
        times: [false; 2],
        outside: false,
        texts: [false; 2],
    };
    pub(super) const ALL: Self = Self {
        times: [true; 2],
        outside: true,
        texts: [true; 2],
    };
    pub(super) const PERIOD: Self = Self {
        times: [true; 2],
        ..Self::NONE
    };

    fn each(self, other: Self, of: impl Fn(bool, bool) -> bool) -> Self {
        let both =
            |own: [bool; 2], other: [bool; 2]| [0, 1].map(|which| of(own[which], other[which]));
        Self {
            times: both(self.times, other.times),
            outside: of(self.outside, other.outside),
            texts: both(self.texts, other.texts),
        }
    }

    pub(super) fn or(self, other: Self) -> Self {
        self.each(other, |one, other| one || other)
    }

    pub(super) fn and(self, other: Self) -> Self {
        self.each(other, |one, other| one && other)
    }

    pub(super) fn has_period(self) -> bool {
        self.times != [false; 2]
    }

    /// As they go to the server, which takes the start and the end only together.
    pub(super) fn as_sent(self) -> Self {
        Self {
            times: [self.has_period(); 2],
            ..self
        }
    }

    pub(super) fn without(self, other: Self) -> Self {
        self.each(other, |one, other| one && !other)
    }
}

/// The automatic replies as the server has them, and the zone they were set in. This is what is kept on
/// the disk too.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Known {
    pub(super) period: Period,
    /// The IANA name of the zone the user chose for the times.
    pub(super) zone: Option<String>,
    pub(super) outside: Outside,
    /// An earlier version did not write it down.
    #[serde(default)]
    pub(super) narrowed: Option<Narrowed>,
    /// The texts as the server has them: HTML that is not to be trusted.
    pub(super) inside_reply: String,
    pub(super) outside_reply: String,
}

impl Known {
    /// What the server answered; `None` when nobody can say when its times are.
    pub(super) fn of(replies: AutomaticReplies) -> Option<Self> {
        let (period, zone) = match &replies.period {
            ReplyPeriod::Off => (Period::Off, None),
            ReplyPeriod::Always(since) => (Period::Always(*since), None),
            ReplyPeriod::Between { start, end } => {
                let period = Period::Between(zones::moment(start)?, zones::moment(end)?);
                // UTC is how times are written, not where somebody is.
                let zone = zones::known(start.zone()).map(|(name, _)| name);
                (period, zone.filter(|_| start.moment().is_none()))
            }
        };
        Some(Self {
            period,
            zone,
            outside: match replies.outside {
                OutsideAudience::Everybody => Outside::Anyone,
                OutsideAudience::Contacts => Outside::Contacts,
                OutsideAudience::Nobody => Outside::Nobody,
            },
            narrowed: replies.narrowed.map(|narrowed| match narrowed {
                NarrowedThere::Contacts => Narrowed::Contacts,
                NarrowedThere::Organisation => Narrowed::Organisation,
                NarrowedThere::ContactsInOrganisation => Narrowed::ContactsInOrganisation,
            }),
            inside_reply: replies.inside_reply,
            outside_reply: replies.outside_reply,
        })
    }

    /// With what only this computer knows of the same replies: the zone, and since when they are on.
    pub(super) fn with_memory_of(mut self, before: &Self) -> Self {
        if let (Period::Always(since @ None), Period::Always(known)) =
            (&mut self.period, before.period)
        {
            *since = known;
        }
        if self.zone.is_none() {
            self.zone.clone_from(&before.zone);
        }
        self
    }

    /// `parts` of it as the server takes them; it keeps what is left out.
    pub(super) fn to_send(&self, parts: Parts, one_text: bool) -> AutomaticRepliesChange {
        let [inside, outside] = parts.texts;
        AutomaticRepliesChange {
            period: parts.has_period().then(|| match self.period {
                Period::Off => ReplyPeriod::Off,
                Period::Always(since) => ReplyPeriod::Always(since),
                Period::Between(from, until) => ReplyPeriod::Between {
                    start: WallTime::utc(from),
                    end: WallTime::utc(until),
                },
            }),
            outside: parts.outside.then_some(match self.outside {
                Outside::Anyone => OutsideAudience::Everybody,
                Outside::Contacts => OutsideAudience::Contacts,
                Outside::Nobody => OutsideAudience::Nobody,
            }),
            inside_reply: inside.then(|| self.inside_reply.clone()),
            // Outlook.com has two places for its one text.
            outside_reply: if one_text { inside } else { outside }
                .then(|| self.outside_reply.clone()),
        }
    }

    /// What is true at `now`.
    pub(super) fn on(&self, now: Timestamp) -> RepliesOn {
        match self.period {
            Period::Off => RepliesOn::Off,
            Period::Always(Some(from)) if from > now => RepliesOn::Scheduled { from, until: None },
            Period::Always(since) => RepliesOn::On { since },
            Period::Between(_, until) if until <= now => RepliesOn::Off,
            Period::Between(from, until) if from > now => RepliesOn::Scheduled {
                from,
                until: Some(until),
            },
            Period::Between(_, until) => RepliesOn::OnUntil { until },
        }
    }

    /// When what is true changes next.
    pub(super) fn next_change(&self, now: Timestamp) -> Option<Timestamp> {
        match self.on(now) {
            RepliesOn::Scheduled { from, .. } => Some(from),
            RepliesOn::OnUntil { until } => Some(until),
            RepliesOn::Off | RepliesOn::On { .. } => None,
        }
    }

    /// The form that shows this, and of which of its texts a part is missing, because the editor cannot have all of it. `home`
    /// is this computer's zone.
    pub(super) fn shown(
        &self,
        now: Timestamp,
        home: &TimeZone,
        one_text: bool,
    ) -> (RepliesForm, [bool; 2]) {
        let own = self.zone.as_deref().and_then(zones::known);
        let (zone, clock) = own.unwrap_or_else(|| {
            let name = home.iana_name().unwrap_or("UTC");
            (name.to_owned(), home.clone())
        });
        let (from, until) = if let Period::Between(from, until) = self.period {
            (from, until)
        } else {
            // From the next full hour, for a week: a start for whoever chooses dates.
            let from = (now.unix_millis() / HOUR + 1) * HOUR;
            let moment = Timestamp::from_unix_millis;
            (moment(from), moment(from + A_WEEK))
        };
        let first = super::view::LocalMinute {
            year: 1970,
            month: 1,
            day: 1,
            hour: 0,
            minute: 0,
        };
        // Outlook.com sends the outside text to everybody.
        let organisation = if one_text && !self.outside_reply.is_empty() {
            &self.outside_reply
        } else {
            &self.inside_reply
        };
        let (organisation, is_first_cut) = for_editor(organisation);
        let (everyone_else, is_second_cut) = for_editor(&self.outside_reply);
        let form = RepliesForm {
            mode: match self.on(now) {
                RepliesOn::Off => RepliesMode::Off,
                RepliesOn::On { .. } | RepliesOn::Scheduled { until: None, .. } => RepliesMode::On,
                RepliesOn::Scheduled { .. } | RepliesOn::OnUntil { .. } => RepliesMode::Between,
            },
            from: zones::on_clock(from, &clock).unwrap_or(first),
            until: zones::on_clock(until, &clock).unwrap_or(first),
            zone,
            outside: self.outside,
            organisation,
            everyone_else,
        };
        // Where there is one text, nobody sees the other.
        (form, [is_first_cut, is_second_cut && !one_text])
    }

    #[cfg(test)]
    fn form(&self, now: Timestamp, home: &TimeZone, one_text: bool) -> RepliesForm {
        self.shown(now, home, one_text).0
    }
}

/// The server's HTML, made safe, as the editor takes it, and whether a part of it is missing. Its pictures are left out: the
/// editor of replies has none.
fn for_editor(html: &str) -> (String, bool) {
    if html.trim().is_empty() {
        return (String::new(), false);
    }
    let read = Fragment::from_mail(html);
    let text = if read.fragment.is_empty() {
        String::new()
    } else {
        read.fragment.for_editor(|_| String::new())
    };
    (text, read.is_cut)
}

/// The editor's HTML as a message's; `None` when it is far too long.
fn from_editor(html: &str) -> Option<String> {
    if html.is_empty() {
        return Some(String::new());
    }
    let converted = Fragment::from_editor(html, |_| None).ok()?;
    Some(converted.fragment.html().to_owned())
}

/// Which texts of `form` are those of `other`.
pub(super) fn same_texts(form: &RepliesForm, other: &RepliesForm) -> [bool; 2] {
    [
        same_text(&form.organisation, &other.organisation),
        same_text(&form.everyone_else, &other.everyone_else),
    ]
}

/// Whether two texts of the editor say the same: it writes what it was given in its own way. Of one that is far too
/// long only its letters can tell.
fn same_text(one: &str, other: &str) -> bool {
    one == other || from_editor(one).is_some_and(|one| from_editor(other) == Some(one))
}

/// In what `form` differs from `saved`, of what would be sent.
pub(super) fn difference(form: &RepliesForm, saved: &RepliesForm, one_text: bool) -> Parts {
    let has_dates = form.mode == RepliesMode::Between;
    Parts {
        times: if form.mode != saved.mode || (has_dates && form.zone != saved.zone) {
            [true; 2]
        } else {
            [form.from != saved.from, form.until != saved.until].map(|differs| has_dates && differs)
        },
        outside: form.outside != saved.outside,
        texts: [
            !same_text(&form.organisation, &saved.organisation),
            !one_text && !same_text(&form.everyone_else, &saved.everyone_else),
        ],
    }
}

/// Whether `form` differs from `saved` in something that would be sent.
pub(super) fn differs(form: &RepliesForm, saved: &RepliesForm, one_text: bool) -> bool {
    difference(form, saved, one_text) != Parts::NONE
}

/// Gives `form` the `parts` of `other`. One end alone needs the other: where only `other` has dates it comes with all
/// of them, and where only `form` has them they stay.
pub(super) fn take(form: &mut RepliesForm, other: &RepliesForm, parts: Parts) {
    let has_dates = |form: &RepliesForm| form.mode == RepliesMode::Between;
    let one_end = (parts.times[0] != parts.times[1] && has_dates(form)).then(|| {
        // The same moment, on the clock of `form`.
        let at = if parts.times[0] {
            other.from
        } else {
            other.until
        };
        zones::moved(at, &other.zone, &form.zone)
    });
    match one_end {
        Some(_) if !has_dates(other) => {}
        Some(Some(at)) if parts.times[0] => form.from = at,
        Some(Some(at)) => form.until = at,
        // Also where one of the zones is none that is known: `other` is right in itself.
        None | Some(None) if parts.has_period() => {
            (form.mode, form.from, form.until) = (other.mode, other.from, other.until);
            form.zone.clone_from(&other.zone);
        }
        None | Some(None) => {}
    }
    if parts.outside {
        form.outside = other.outside;
    }
    if parts.texts[0] {
        form.organisation.clone_from(&other.organisation);
    }
    if parts.texts[1] {
        form.everyone_else.clone_from(&other.everyone_else);
    }
}

/// A text of the server as the editor would give it back: two that differ only in how they are written
/// are the same. `None` when a part of it cannot be read: two that begin alike may end differently.
fn settled(html: &str) -> Option<Fragment> {
    let (text, false) = for_editor(html) else {
        return None;
    };
    let converted = Fragment::from_editor(&text, |_| None).ok()?;
    Some(converted.fragment)
}

/// What is read, without how it is broken into lines and spaces.
fn words(text: &str) -> Vec<&str> {
    text.split_whitespace().collect()
}

/// What a reading says about a change that was not proved by an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Outcome {
    /// The server has it.
    Made,
    /// The server has something else.
    NotMade,
    /// The server has a text that nobody here knows: Exchange may have changed the words, or somebody else did. Or it
    /// lets nobody outside have an answer: the organisation may have left that of the change, or somebody else chose it.
    Unclear,
}

/// Whether the server has the text `wanted` when it has `stored`. `others` are the texts it may have had
/// without this change. Exchange writes HTML in its own way, so the words decide where the text is none of them.
fn text_outcome(wanted: &str, stored: &str, others: &[&str]) -> Outcome {
    if wanted == stored {
        return Outcome::Made;
    }
    if others.contains(&stored) {
        return Outcome::NotMade;
    }
    let (Some(wanted), Some(stored)) = (settled(wanted), settled(stored)) else {
        return Outcome::Unclear;
    };
    if wanted.html() == stored.html() {
        return Outcome::Made;
    }
    let others: Vec<Fragment> = others.iter().filter_map(|other| settled(other)).collect();
    if others.iter().any(|other| other.html() == stored.html()) {
        return Outcome::NotMade;
    }
    let said = words(stored.text());
    let is_wanted = words(wanted.text()) == said;
    // A text that differs from `wanted` in its look alone may be the one that was rewritten.
    let is_other = others
        .iter()
        .any(|other| other.html() != wanted.html() && words(other.text()) == said);
    match (is_wanted, is_other) {
        (true, false) => Outcome::Made,
        (false, true) => Outcome::NotMade,
        _ => Outcome::Unclear,
    }
}

/// Whether two periods ask for the same; Microsoft keeps times in its own precision.
fn same_period(one: Period, other: Period) -> bool {
    let minute = |at: Timestamp| at.unix_millis().div_euclid(60_000);
    match (one, other) {
        (Period::Off, Period::Off) | (Period::Always(_), Period::Always(_)) => true,
        (Period::Between(from, until), Period::Between(other_from, other_until)) => {
            (minute(from), minute(until)) == (minute(other_from), minute(other_until))
        }
        _ => false,
    }
}

/// Whether the server, which has `stored`, has the `parts` of `wanted` that were sent. `others` is all that it may
/// have had without this change, and which parts of that were sent: what was there before, and every other change
/// nobody answered.
pub(super) fn outcome(
    (wanted, parts): (&Known, Parts),
    stored: &Known,
    others: &[(&Known, Parts)],
    one_text: bool,
) -> Outcome {
    if parts.has_period() && !same_period(wanted.period, stored.period) {
        return Outcome::NotMade;
    }
    let mut found = [Outcome::Made; 3];
    if parts.outside && wanted.outside != stored.outside {
        // "Nobody" may be what the organisation left of it, or what another device chose since: only the answer to the
        // change itself could tell. Where all that is there may have come without this change too, each part from
        // any of the others, it is not made.
        let any = |is: &dyn Fn(&Known, Parts) -> bool| {
            others.iter().any(|(other, sent)| is(other, *sent))
        };
        let texts = texts_of(wanted, one_text);
        let is_explained = any(&|other, sent| sent.outside && other.outside == Outside::Nobody)
            && (!parts.has_period()
                || any(&|other, sent| {
                    sent.has_period() && same_period(other.period, wanted.period)
                }))
            && (0..2).all(|which| {
                !parts.texts[which]
                    || any(&|other, sent| {
                        sent.texts[which] && texts_of(other, one_text)[which] == texts[which]
                    })
            });
        if stored.outside != Outside::Nobody || is_explained {
            return Outcome::NotMade;
        }
        found[2] = Outcome::Unclear;
    }
    for which in 0..2 {
        if parts.texts[which] {
            found[which] = outcome_of_text(which, wanted, stored, others, one_text);
        }
    }
    if found.contains(&Outcome::NotMade) {
        Outcome::NotMade
    } else if found.contains(&Outcome::Unclear) {
        Outcome::Unclear
    } else {
        Outcome::Made
    }
}

/// Whether the server left the times or the audience as one of `others` had them (as in [`outcome`]), and still said
/// that all was made. An audience that the organisation cut was taken, and so was every text: a server that writes
/// one in its own words does so each time, and what it had before is then just what it answers.
pub(super) fn is_ignored(
    (wanted, parts): (&Known, Parts),
    stored: &Known,
    others: &[(&Known, Parts)],
    now: Timestamp,
) -> bool {
    let is_off = |known: &Known| known.on(now) == RepliesOn::Off;
    let period = parts.has_period()
        && !same_period(wanted.period, stored.period)
        && (is_off(wanted) != is_off(stored)
            || others.iter().any(|(other, sent)| {
                sent.has_period() && same_period(other.period, stored.period)
            }));
    let outside = parts.outside
        && ![wanted.outside, Outside::Nobody].contains(&stored.outside)
        && others
            .iter()
            .any(|(other, sent)| sent.outside && other.outside == stored.outside);
    period || outside
}

/// What became of one of the two texts.
fn outcome_of_text(
    which: usize,
    wanted: &Known,
    stored: &Known,
    others: &[(&Known, Parts)],
    one_text: bool,
) -> Outcome {
    let others = others.iter().filter(|(_, sent)| sent.texts[which]);
    let others: Vec<&str> = others
        .map(|(other, _)| texts_of(other, one_text)[which])
        .collect();
    let [wanted, stored] = [wanted, stored].map(|known| texts_of(known, one_text)[which]);
    text_outcome(wanted, stored, &others)
}

/// The two texts that count; a personal account has one, which is sent to everybody.
fn texts_of(known: &Known, one_text: bool) -> [&str; 2] {
    if !one_text {
        [&known.inside_reply, &known.outside_reply]
    } else if known.outside_reply.is_empty() {
        [&known.inside_reply, ""]
    } else {
        [&known.outside_reply, ""]
    }
}

/// Why a form cannot be sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Refused {
    Mistake(RepliesMistake),
    /// A time that is none, or a text beyond all bounds: nothing a page can have.
    Impossible,
}

/// What `form` asks for, where only `parts` of it are sent. A text that was not touched is as the server had it.
pub(super) fn read(
    form: &RepliesForm,
    parts: Parts,
    saved: Option<(&Known, &RepliesForm)>,
    now: Timestamp,
    one_text: bool,
) -> Result<Known, Refused> {
    let period = match form.mode {
        // Dates that nobody chose now are no mistake of now.
        _ if let Some((known, _)) = saved.filter(|_| !parts.has_period()) => known.period,
        RepliesMode::Off => Period::Off,
        RepliesMode::On => match saved.map(|(known, _)| known.period) {
            Some(Period::Always(since @ Some(_))) => Period::Always(since),
            _ => Period::Always(Some(now)),
        },
        RepliesMode::Between => {
            let (_, clock) = zones::known(&form.zone).ok_or(Refused::Impossible)?;
            let moment = |minute| zones::of_clock(minute, &clock).ok_or(Refused::Impossible);
            // To the second, as it was.
            let as_it_was = |which: usize| match saved? {
                (known, shown) if !difference(form, shown, one_text).times[which] => {
                    match known.period {
                        Period::Between(from, until) => Some([from, until][which]),
                        _ => None,
                    }
                }
                _ => None,
            };
            let from = as_it_was(0).map_or_else(|| moment(form.from), Ok)?;
            let until = as_it_was(1).map_or_else(|| moment(form.until), Ok)?;
            if until <= from {
                return Err(Refused::Mistake(RepliesMistake::EndBeforeStart));
            }
            if until <= now {
                return Err(Refused::Mistake(RepliesMistake::Over));
            }
            Period::Between(from, until)
        }
    };
    let text = |own: &str, before: Option<(&str, &str)>| match before {
        Some((shown, stored)) if same_text(own, shown) => Ok(stored.to_owned()),
        _ => from_editor(own).ok_or(Refused::Impossible),
    };
    let inside_reply = text(
        &form.organisation,
        saved.map(|(known, shown)| {
            let stored = if one_text && !known.outside_reply.is_empty() {
                &known.outside_reply
            } else {
                &known.inside_reply
            };
            (shown.organisation.as_str(), stored.as_str())
        }),
    )?;
    let outside_reply = if one_text {
        inside_reply.clone()
    } else {
        text(
            &form.everyone_else,
            saved
                .map(|(known, shown)| (shown.everyone_else.as_str(), known.outside_reply.as_str())),
        )?
    };
    Ok(Known {
        period,
        zone: Some(form.zone.clone()),
        outside: form.outside,
        narrowed: saved.and_then(|(known, _)| known.narrowed),
        inside_reply,
        outside_reply,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moment(text: &str) -> Timestamp {
        let at: jiff::Timestamp = text.parse().unwrap();
        Timestamp::from_unix_millis(at.as_millisecond())
    }

    fn known(period: Period) -> Known {
        Known {
            period,
            zone: None,
            outside: Outside::Anyone,
            narrowed: None,
            inside_reply: "<html><body><div>Back <b>Monday</b></div></body></html>".to_owned(),
            outside_reply: "<p onclick='x()'>Away<script>x()</script></p>".to_owned(),
        }
    }

    fn home() -> TimeZone {
        TimeZone::get("Europe/Istanbul").unwrap()
    }

    fn now() -> Timestamp {
        moment("2026-12-22T09:20:00Z")
    }

    fn away() -> Known {
        let from = moment("2026-12-24T15:00:00Z");
        known(Period::Between(from, moment("2027-01-04T05:00:00Z")))
    }

    #[test]
    fn what_is_true_follows_the_clock() {
        let away = away();
        let at = |text: &str| away.on(moment(text));
        assert!(matches!(
            at("2026-12-22T00:00:00Z"),
            RepliesOn::Scheduled { .. }
        ));
        assert!(matches!(
            at("2026-12-24T15:00:00Z"),
            RepliesOn::OnUntil { .. }
        ));
        assert_eq!(at("2027-01-04T05:00:00Z"), RepliesOn::Off);
        assert_eq!(
            away.next_change(now()),
            Some(moment("2026-12-24T15:00:00Z"))
        );
        assert_eq!(known(Period::Always(None)).next_change(now()), None);
    }

    /// Gmail's page asks for a first day, and a last one only if one wants it.
    #[test]
    fn a_beginning_without_an_end_is_told_and_kept() {
        let from = moment("2026-12-24T15:00:00Z");
        let away = known(Period::Always(Some(from)));
        let scheduled = RepliesOn::Scheduled { from, until: None };
        assert_eq!(away.on(now()), scheduled);
        assert_eq!(away.next_change(now()), Some(from));
        assert_eq!(away.on(from), RepliesOn::On { since: Some(from) });
        let form = away.form(now(), &home(), true);
        assert_eq!(form.mode, RepliesMode::On);
        // Another text goes out with it, and "on" does not mean "from now on".
        let saved = Some((&away, &form));
        let mut changed = form.clone();
        changed.organisation = "<p>New</p>".to_owned();
        let parts = difference(&changed, &form, true);
        assert!(!parts.has_period());
        let sent =
            read(&changed, parts, saved, now(), true).unwrap_or_else(|_| panic!("it is right"));
        assert_eq!(sent.to_send(parts, true).period, None);
        assert_eq!(
            sent.to_send(Parts::PERIOD, true).period,
            Some(ReplyPeriod::Always(Some(from)))
        );
    }

    #[test]
    fn a_form_shows_the_times_where_the_user_is_and_safe_texts() {
        let form = away().form(now(), &home(), false);
        assert_eq!(
            (form.mode, form.zone.as_str()),
            (RepliesMode::Between, "Europe/Istanbul")
        );
        assert_eq!(
            (form.from.day, form.from.hour, form.until.hour),
            (24, 18, 8)
        );
        assert!(form.everyone_else.contains("Away") && !form.everyone_else.contains("x()"));
        // Off, a week from the next hour is suggested.
        let form = known(Period::Off).form(now(), &home(), false);
        assert_eq!(form.mode, RepliesMode::Off);
        assert_eq!(
            (form.from.hour, form.from.minute, form.until.day),
            (13, 0, 29)
        );
        // One that is over is off.
        let form = away().form(moment("2027-02-01T00:00:00Z"), &home(), false);
        assert_eq!(form.mode, RepliesMode::Off);
    }

    #[test]
    fn what_was_not_touched_goes_back_as_it_was() {
        let before = away();
        let shown = before.form(now(), &home(), false);
        let mut form = shown.clone();
        assert!(!differs(&form, &shown, false));
        form.everyone_else = "<p>Gone fishing</p>".to_owned();
        assert!(differs(&form, &shown, false));
        assert!(!differs(&form, &shown, true), "there is no such text");
        let sent = read(&form, Parts::ALL, Some((&before, &shown)), now(), false).unwrap();
        assert_eq!(
            (sent.period, &sent.inside_reply),
            (before.period, &before.inside_reply)
        );
        assert!(sent.outside_reply.contains("Gone fishing"));
        let sent = sent.to_send(Parts::PERIOD, false);
        assert_eq!(
            (sent.outside, &sent.inside_reply, &sent.outside_reply),
            (None, &None, &None)
        );
        match sent.period.unwrap() {
            ReplyPeriod::Between { start, .. } => {
                assert_eq!(
                    (start.local(), start.zone()),
                    ("2026-12-24T15:00:00", "UTC")
                );
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_start_and_the_end_are_parts_of_their_own() {
        let second = |text: &str| Timestamp::from_unix_millis(moment(text).unix_millis() + 7_000);
        let before = known(Period::Between(
            second("2026-12-24T15:00:00Z"),
            second("2027-01-04T05:00:00Z"),
        ));
        let shown = before.form(now(), &home(), false);
        let mut later = shown.clone();
        later.from.day = 26;
        let parts = difference(&later, &shown, false);
        assert_eq!(parts.times, [true, false]);
        // Both are sent, the one that was not touched to the second.
        let sent = read(&later, parts, Some((&before, &shown)), now(), false).unwrap();
        let until = second("2027-01-04T05:00:00Z");
        assert_eq!(
            sent.period,
            Period::Between(moment("2026-12-26T15:00:00Z"), until)
        );
        assert_eq!(parts.as_sent(), Parts::PERIOD);
        // Whether they go out, and where, are changes of the whole.
        let on = RepliesForm {
            mode: RepliesMode::On,
            ..shown.clone()
        };
        let there = RepliesForm {
            zone: "Europe/London".to_owned(),
            ..shown.clone()
        };
        for other in [&on, &there] {
            assert_eq!(difference(other, &shown, false), Parts::PERIOD);
        }
        let hidden = RepliesForm {
            from: later.from,
            ..on.clone()
        };
        assert!(!differs(&hidden, &on, false), "nobody sees them");
    }

    #[test]
    fn one_end_is_taken_as_the_moment_it_is() {
        let shown = away().form(now(), &home(), false);
        let there = |zone: &str| RepliesForm {
            zone: zone.to_owned(),
            ..shown.clone()
        };
        let end = Parts {
            times: [false, true],
            ..Parts::NONE
        };
        let taken = |mut form: RepliesForm, other: &RepliesForm, parts| {
            take(&mut form, other, parts);
            form
        };
        let london = taken(there("Europe/London"), &shown, end);
        assert_eq!(
            (london.until.hour, london.zone.as_str()),
            (5, "Europe/London"),
            "eight in Istanbul"
        );
        assert_eq!(london.from, shown.from);
        assert_eq!(taken(there("Nowhere/None"), &shown, end), shown);
        // Where the form has no dates, one end brings the other along; where the other has none, they stay.
        let off = RepliesForm {
            mode: RepliesMode::Off,
            until: shown.from,
            ..shown.clone()
        };
        assert_eq!(taken(off.clone(), &shown, end), shown);
        assert_eq!(taken(shown.clone(), &off, end), shown);
        assert_eq!(taken(shown.clone(), &off, Parts::PERIOD), off);
        assert_eq!(
            taken(shown.clone(), &there("Europe/London"), Parts::NONE),
            shown
        );
    }

    #[test]
    fn two_texts_that_are_far_too_long_are_two() {
        let long = |end: &str| "a".repeat(my_mail_compose::MAX_EDITOR_BYTES) + end;
        assert!(from_editor(&long("b")).is_none());
        assert!(same_text(&long("b"), &long("b")));
        assert!(!same_text(&long("b"), &long("c")));
        assert!(!same_text(&long("b"), "b") && !same_text("b", &long("b")));
    }

    #[test]
    fn a_personal_account_has_one_text() {
        let before = away();
        let shown = before.form(now(), &home(), true);
        assert!(shown.organisation.contains("Away"));
        let form = RepliesForm {
            organisation: "<p>One</p>".to_owned(),
            ..shown.clone()
        };
        let narrow = Known {
            narrowed: Some(Narrowed::Contacts),
            ..before.clone()
        };
        let sent = read(&form, Parts::ALL, Some((&narrow, &shown)), now(), true).unwrap();
        // It is said while the change is on its way, too.
        assert_eq!(sent.narrowed, Some(Narrowed::Contacts));
        assert_eq!(sent.inside_reply, sent.outside_reply);
        assert!(sent.inside_reply.contains("One"));
        // Both places of it are written, or none.
        let parts = difference(&form, &shown, true);
        assert_eq!(parts.texts, [true, false]);
        let change = sent.to_send(parts, true);
        assert_eq!((change.period, change.outside), (None, None));
        assert_eq!(change.inside_reply.as_ref(), Some(&sent.inside_reply));
        assert_eq!(change.outside_reply.as_ref(), Some(&sent.inside_reply));
        let change = sent.to_send(Parts::PERIOD, true);
        assert_eq!((change.inside_reply, change.outside_reply), (None, None));
    }

    #[test]
    fn times_that_cannot_be_are_mistakes() {
        let shown = away().form(now(), &home(), false);
        let with = |change: &dyn Fn(&mut RepliesForm)| {
            let mut form = shown.clone();
            change(&mut form);
            read(&form, Parts::ALL, None, now(), false).map(|_| ())
        };
        let mistake = |mistake| Err(Refused::Mistake(mistake));
        assert_eq!(
            with(&|form| form.until = form.from),
            mistake(RepliesMistake::EndBeforeStart)
        );
        let over = |form: &mut RepliesForm| {
            form.from.month = 1;
            form.until = form.from;
            form.until.day += 1;
        };
        assert_eq!(with(&over), mistake(RepliesMistake::Over));
        assert_eq!(
            with(&|form| form.zone = "Nowhere/None".into()),
            Err(Refused::Impossible)
        );
        assert_eq!(with(&|form| form.until.day = 40), Err(Refused::Impossible));
        // The times do not matter while they are not asked for.
        let off = |form: &mut RepliesForm| {
            form.mode = RepliesMode::Off;
            form.until = form.from;
        };
        assert_eq!(with(&off), Ok(()));
        // Nor when only another part is sent.
        let stored = away();
        let mut form = shown.clone();
        over(&mut form);
        let text = Parts {
            texts: [true, false],
            ..Parts::NONE
        };
        let sent = read(&form, text, Some((&stored, &shown)), now(), false);
        assert!(sent.is_ok_and(|sent| sent.period == stored.period));
    }

    #[test]
    fn what_is_kept_on_the_disk_comes_back() {
        for known in [
            away(),
            known(Period::Off),
            known(Period::Always(Some(now()))),
        ] {
            let text = serde_json::to_string(&known).unwrap();
            assert!(serde_json::from_str::<Known>(&text).unwrap() == known);
        }
    }

    #[test]
    fn since_when_and_the_zone_are_remembered() {
        let since = Some(moment("2026-12-20T00:00:00Z"));
        let mut before = known(Period::Always(since));
        before.zone = Some("Europe/Oslo".to_owned());
        let read = known(Period::Always(None)).with_memory_of(&before);
        assert_eq!(
            (read.period, &read.zone),
            (Period::Always(since), &before.zone)
        );
        assert_eq!(away().with_memory_of(&before).period, away().period);
        // The zone of a time that names one is that.
        let zone = "Turkey Standard Time";
        let of = Known::of(AutomaticReplies {
            period: ReplyPeriod::Between {
                start: WallTime::new((2026, 12, 24), (18, 0, 0), zone).unwrap(),
                end: WallTime::new((2026, 12, 25), (18, 0, 0), zone).unwrap(),
            },
            outside: OutsideAudience::Everybody,
            narrowed: Some(NarrowedThere::ContactsInOrganisation),
            inside_reply: String::new(),
            outside_reply: String::new(),
        });
        let of = of.unwrap();
        assert_eq!(of.zone.as_deref(), Some("Europe/Istanbul"));
        assert_eq!(of.narrowed, Some(Narrowed::ContactsInOrganisation));
    }

    #[test]
    fn a_change_is_found_in_what_the_server_wrote_in_its_own_way() {
        let (from, until) = (
            moment("2090-01-01T08:00:00Z"),
            moment("2090-01-09T08:00:00Z"),
        );
        let before = known(Period::Off);
        let wanted = Known {
            period: Period::Between(from, until),
            inside_reply: "<p>Back on <b>Monday</b></p>".to_owned(),
            ..before.clone()
        };
        let second = Timestamp::from_unix_millis(from.unix_millis() + 999);
        let stored = Known {
            period: Period::Between(second, until),
            zone: None,
            inside_reply:
                "<html>\r\n<head><meta charset=\"utf-8\"></head><body>\r\n<div>Back\r\n on \
                           <span style=\"font-weight:bold\">Monday</span></div></body></html>"
                    .to_owned(),
            ..before.clone()
        };
        let was = Some(&before);
        assert!(arrived(&wanted, &stored, was, false));
        assert!(arrived(&wanted, &stored, None, false), "nothing was known");
        assert!(!arrived(&wanted, &before, was, false), "as before");
        // One of the two is still as it was.
        let half = Known {
            inside_reply: before.inside_reply.clone(),
            ..stored.clone()
        };
        assert!(!arrived(&wanted, &half, was, false));
        let half = Known {
            period: Period::Off,
            ..stored.clone()
        };
        assert!(!arrived(&wanted, &half, was, false));
        let other = Known {
            period: Period::Between(from, moment("2090-01-10T08:00:00Z")),
            ..stored.clone()
        };
        assert_eq!(
            judged(&wanted, &other, was, false),
            Outcome::NotMade,
            "another end"
        );
        let other = Known {
            inside_reply: "<p>Somebody else's text</p>".to_owned(),
            ..stored
        };
        assert_eq!(judged(&wanted, &other, was, false), Outcome::Unclear);
        // Off is off: whoever set other times, they still go out.
        let off = Known {
            period: Period::Off,
            ..other.clone()
        };
        let on = known(Period::Always(None));
        let between = Known {
            period: wanted.period,
            ..on.clone()
        };
        let made = |stored| {
            let wanted = (&off_of(&on), Parts::PERIOD);
            outcome(wanted, stored, &[(&on, Parts::ALL)], false)
        };
        assert_eq!(made(&between), Outcome::NotMade);
        assert_eq!(made(&off), Outcome::Made, "whatever became of the text");
    }

    fn off_of(known: &Known) -> Known {
        Known {
            period: Period::Off,
            ..known.clone()
        }
    }

    fn judged(wanted: &Known, stored: &Known, before: Option<&Known>, one_text: bool) -> Outcome {
        let others: Vec<_> = before
            .map(|before| (before, Parts::ALL))
            .into_iter()
            .collect();
        outcome((wanted, Parts::ALL), stored, &others, one_text)
    }

    #[test]
    fn a_text_is_judged_against_every_other_change_without_an_answer() {
        let says = |text: &str| Known {
            inside_reply: text.to_owned(),
            ..known(Period::Always(None))
        };
        let (old, new) = (says("<p>Old text</p>"), says("<p>New <b>text</b></p>"));
        let of = |stored: &Known, others: &[&Known]| {
            let others: Vec<_> = others.iter().map(|other| (*other, Parts::ALL)).collect();
            outcome((&old, Parts::ALL), stored, &others, false)
        };
        // The old text was saved again after the new one, and nobody answered either.
        assert_eq!(of(&new, &[&old, &new]), Outcome::NotMade);
        assert_eq!(of(&new, &[&old]), Outcome::Unclear);
        assert_eq!(of(&old, &[&old, &new]), Outcome::Made);
        let rewritten = says("<div>New <i>text</i></div>");
        assert_eq!(of(&rewritten, &[&old, &new]), Outcome::NotMade);
        // Two that differ in their look alone, and a third look: nobody can say which it was.
        let look = says("<p><i>Old</i> text</p>");
        let third = says("<p><b>Old</b> text</p>");
        assert_eq!(of(&third, &[&old]), Outcome::Made);
        assert_eq!(of(&third, &[&old, &look]), Outcome::Unclear);
    }

    #[test]
    fn a_server_that_did_nothing_and_says_done_is_not_believed() {
        let before = known(Period::Off);
        let wanted = Known {
            period: Period::Always(None),
            outside: Outside::Contacts,
            inside_reply: "<p>New</p>".to_owned(),
            ..before.clone()
        };
        let ignored = |stored: &Known, parts| {
            is_ignored((&wanted, parts), stored, &[(&before, Parts::ALL)], now())
        };
        assert!(ignored(&before, Parts::ALL));
        assert!(!ignored(&before, Parts::NONE), "nothing was sent");
        assert!(!ignored(&wanted, Parts::ALL));
        for part in [
            |stored: &mut Known, before: &Known| stored.period = before.period,
            |stored: &mut Known, before: &Known| stored.outside = before.outside,
        ] as [fn(&mut Known, &Known); 2]
        {
            let mut stored = wanted.clone();
            part(&mut stored, &before);
            assert!(ignored(&stored, Parts::ALL));
        }
        // Cut by the organisation, or written in its own words, as it did before: it was taken.
        let taken = Known {
            outside: Outside::Nobody,
            inside_reply: before.inside_reply.clone(),
            ..wanted.clone()
        };
        assert!(!ignored(&taken, Parts::ALL));
    }

    /// Whether it was made; not when that is not clear either.
    fn arrived(wanted: &Known, stored: &Known, before: Option<&Known>, one_text: bool) -> bool {
        let outcome = judged(wanted, stored, before, one_text);
        assert_ne!(outcome, Outcome::Unclear);
        outcome == Outcome::Made
    }

    #[test]
    fn a_change_of_the_look_alone_is_not_taken_for_made() {
        let before = known(Period::Always(None));
        let wanted = Known {
            inside_reply: "<div><b>Back Monday</b></div>".to_owned(),
            ..before.clone()
        };
        assert!(!arrived(&wanted, &before, Some(&before), false));
        assert!(arrived(&wanted, &wanted.clone(), Some(&before), false));
        // Nothing was to be changed.
        assert!(arrived(&before, &before.clone(), Some(&before), false));
    }

    #[test]
    fn nobody_outside_may_be_what_the_organisation_left_or_somebody_elses_choice() {
        let outside = |outside| Known {
            outside,
            ..known(Period::Always(None))
        };
        let (all, some, none) = (
            outside(Outside::Anyone),
            outside(Outside::Contacts),
            outside(Outside::Nobody),
        );
        let of = |wanted, before| judged(wanted, &none, Some(before), false);
        assert_eq!(of(&some, &all), Outcome::Unclear);
        assert!(!arrived(&some, &none, Some(&none), false), "as before");
        assert!(!arrived(&some, &all, Some(&all), false), "as before");
        let on = Known {
            outside: Outside::Contacts,
            ..known(Period::Always(None))
        };
        let off = Known {
            outside: Outside::Nobody,
            ..known(Period::Off)
        };
        assert_eq!(of(&on, &off), Outcome::Unclear, "on, and cut or changed");
    }

    #[test]
    fn a_personal_account_is_compared_by_its_one_text() {
        let before = known(Period::Off);
        let wanted = Known {
            inside_reply: "<p>Away</p>".to_owned(),
            outside_reply: "<p>Away</p>".to_owned(),
            ..known(Period::Always(None))
        };
        let stored = Known {
            inside_reply: String::new(),
            ..wanted.clone()
        };
        assert!(arrived(&wanted, &stored, Some(&before), true));
        let two = judged(&wanted, &stored, Some(&before), false);
        assert_eq!(two, Outcome::Unclear);
    }
}
