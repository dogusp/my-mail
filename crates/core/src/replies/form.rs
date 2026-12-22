//! The form, what is true at Microsoft, and the way between them. Pure, and CPU work for long texts.

use jiff::tz::TimeZone;
use my_mail_compose::Fragment;
use my_mail_graph::{AutomaticReplies, OutsideAudience, ReplyPeriod, WallTime};
use my_mail_model::Timestamp;
use serde::{Deserialize, Serialize};

use super::view::{Outside, RepliesForm, RepliesMistake, RepliesMode, RepliesOn};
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

/// The automatic replies as Microsoft has them, and the zone they were set in. This is what is kept on
/// the disk too.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Known {
    pub(super) period: Period,
    /// The IANA name of the zone the user chose for the times.
    pub(super) zone: Option<String>,
    pub(super) outside: Outside,
    /// The texts as the server has them: HTML that is not to be trusted.
    pub(super) inside_reply: String,
    pub(super) outside_reply: String,
}

impl Known {
    /// What the server answered; `None` when nobody can say when its times are.
    pub(super) fn of(replies: AutomaticReplies) -> Option<Self> {
        let (period, zone) = match &replies.period {
            ReplyPeriod::Off => (Period::Off, None),
            ReplyPeriod::Always => (Period::Always(None), None),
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

    /// As the server takes it.
    pub(super) fn to_send(&self) -> AutomaticReplies {
        AutomaticReplies {
            period: match self.period {
                Period::Off => ReplyPeriod::Off,
                Period::Always(_) => ReplyPeriod::Always,
                Period::Between(from, until) => ReplyPeriod::Between {
                    start: WallTime::utc(from),
                    end: WallTime::utc(until),
                },
            },
            outside: match self.outside {
                Outside::Anyone => OutsideAudience::Everybody,
                Outside::Contacts => OutsideAudience::Contacts,
                Outside::Nobody => OutsideAudience::Nobody,
            },
            inside_reply: self.inside_reply.clone(),
            outside_reply: self.outside_reply.clone(),
        }
    }

    /// What is true at `now`.
    pub(super) fn on(&self, now: Timestamp) -> RepliesOn {
        match self.period {
            Period::Off => RepliesOn::Off,
            Period::Always(since) => RepliesOn::On { since },
            Period::Between(_, until) if until <= now => RepliesOn::Off,
            Period::Between(from, until) if from > now => RepliesOn::Scheduled { from, until },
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

    /// The form that shows this. `home` is this computer's zone.
    pub(super) fn form(&self, now: Timestamp, home: &TimeZone, one_text: bool) -> RepliesForm {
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
        RepliesForm {
            mode: match self.on(now) {
                RepliesOn::Off => RepliesMode::Off,
                RepliesOn::On { .. } => RepliesMode::On,
                RepliesOn::Scheduled { .. } | RepliesOn::OnUntil { .. } => RepliesMode::Between,
            },
            from: zones::on_clock(from, &clock).unwrap_or(first),
            until: zones::on_clock(until, &clock).unwrap_or(first),
            zone,
            outside: self.outside,
            organisation: for_editor(organisation),
            everyone_else: for_editor(&self.outside_reply),
        }
    }
}

/// The server's HTML, made safe, as the editor takes it. Its pictures are left out: the editor of replies
/// has none.
fn for_editor(html: &str) -> String {
    if html.trim().is_empty() {
        return String::new();
    }
    let fragment = Fragment::from_mail(html).fragment;
    if fragment.is_empty() {
        return String::new();
    }
    fragment.for_editor(|_| String::new())
}

/// The editor's HTML as a message's; `None` when it is far too long.
fn from_editor(html: &str) -> Option<String> {
    if html.is_empty() {
        return Some(String::new());
    }
    let converted = Fragment::from_editor(html, |_| None).ok()?;
    Some(converted.fragment.html().to_owned())
}

/// Whether two texts of the editor say the same: it writes what it was given in its own way.
fn same_text(one: &str, other: &str) -> bool {
    one == other || from_editor(one) == from_editor(other)
}

/// Whether `form` differs from `saved` in something that would be sent.
pub(super) fn differs(form: &RepliesForm, saved: &RepliesForm, one_text: bool) -> bool {
    let times = |form: &RepliesForm| (form.from, form.until, form.zone.clone());
    form.mode != saved.mode
        || (form.mode == RepliesMode::Between && times(form) != times(saved))
        || form.outside != saved.outside
        || !same_text(&form.organisation, &saved.organisation)
        || (!one_text && !same_text(&form.everyone_else, &saved.everyone_else))
}

/// Why a form cannot be sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Refused {
    Mistake(RepliesMistake),
    /// A time that is none, or a text beyond all bounds: nothing a page can have.
    Impossible,
}

/// What `form` asks for. A text that was not touched goes back as the server had it.
pub(super) fn read(
    form: &RepliesForm,
    saved: Option<(&Known, &RepliesForm)>,
    now: Timestamp,
    one_text: bool,
) -> Result<Known, Refused> {
    let period = match form.mode {
        RepliesMode::Off => Period::Off,
        RepliesMode::On => match saved.map(|(known, _)| known.period) {
            Some(Period::Always(since @ Some(_))) => Period::Always(since),
            _ => Period::Always(Some(now)),
        },
        RepliesMode::Between => {
            let (_, clock) = zones::known(&form.zone).ok_or(Refused::Impossible)?;
            let moment = |minute| zones::of_clock(minute, &clock).ok_or(Refused::Impossible);
            let same_times = |shown: &RepliesForm| {
                (form.from, form.until, &form.zone) == (shown.from, shown.until, &shown.zone)
            };
            let (from, until) = match saved {
                // To the second, as they were.
                Some((
                    Known {
                        period: Period::Between(from, until),
                        ..
                    },
                    shown,
                )) if same_times(shown) => (*from, *until),
                _ => (moment(form.from)?, moment(form.until)?),
            };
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
        let sent = read(&form, Some((&before, &shown)), now(), false).unwrap();
        assert_eq!(
            (sent.period, &sent.inside_reply),
            (before.period, &before.inside_reply)
        );
        assert!(sent.outside_reply.contains("Gone fishing"));
        let sent = sent.to_send();
        match sent.period {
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
    fn a_personal_account_has_one_text() {
        let before = away();
        let shown = before.form(now(), &home(), true);
        assert!(shown.organisation.contains("Away"));
        let form = RepliesForm {
            organisation: "<p>One</p>".to_owned(),
            ..shown.clone()
        };
        let sent = read(&form, Some((&before, &shown)), now(), true).unwrap();
        assert_eq!(sent.inside_reply, sent.outside_reply);
        assert!(sent.inside_reply.contains("One"));
    }

    #[test]
    fn times_that_cannot_be_are_mistakes() {
        let shown = away().form(now(), &home(), false);
        let with = |change: &dyn Fn(&mut RepliesForm)| {
            let mut form = shown.clone();
            change(&mut form);
            read(&form, None, now(), false).map(|_| ())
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
            ..away().to_send()
        });
        assert_eq!(of.unwrap().zone.as_deref(), Some("Europe/Istanbul"));
    }
}
