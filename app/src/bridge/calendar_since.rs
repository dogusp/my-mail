//! What is said of a series after it was cut (DESIGN §3.29, "Afterwards"): what somebody else, or Microsoft, did to it in the same moment.
//! my-mail changes none of it by itself. Plain Rust, tested without Qt.

use my_mail_core::calendar::{
    After, CutMeeting, CutPart, CutSince, Key, LostChange, OccurrenceKey, SinceCut,
};
use my_mail_core::{AccountKind, Day};

use super::calendar_change::Face;
use super::calendar_change_text::{self as words, Line};
use super::reading_view::{Notice, Offer};
use super::when::Calendar;

/// What is to be said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum What {
    Nothing,
    /// Nobody can tell whether there is something.
    Unsure,
    /// Something of the old series isn't in the new one.
    Later,
    /// Only meetings before the cut were set back.
    Earlier,
}

/// One line of the dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Series,
    CalledOff,
    Gone,
    Changed,
    Answers,
    CameBack,
    PutBack,
}

fn these(after: &After) -> Option<&SinceCut> {
    match &after.since {
        CutSince::These(since) => Some(since),
        CutSince::Nothing | CutSince::CannotTell => None,
    }
}

/// The lines there are, in their order: first what is missing in the new series, then what became of the old one.
fn kinds(since: &SinceCut) -> Vec<Kind> {
    let has_news = since
        .series
        .iter()
        .any(|part| !matches!(part, CutPart::Answers));
    [
        (Kind::Series, has_news || !since.other.is_empty()),
        (Kind::CalledOff, !since.called_off.is_empty()),
        (Kind::Gone, !since.perhaps_called_off.is_empty()),
        (Kind::Changed, !since.changed.is_empty()),
        (Kind::Answers, !since.answers.is_empty()),
        (Kind::CameBack, !since.came_back.is_empty()),
        (Kind::PutBack, !since.put_back.is_empty()),
    ]
    .into_iter()
    .filter_map(|(kind, is_there)| is_there.then_some(kind))
    .collect()
}

const fn is_earlier(kind: Kind) -> bool {
    matches!(kind, Kind::CameBack | Kind::PutBack)
}

/// The meetings a line names, in the order of its days.
fn meetings(kind: Kind, since: &SinceCut) -> Vec<OccurrenceKey> {
    let of = |changes: &[LostChange]| changes.iter().map(|one| one.key).collect();
    match kind {
        Kind::Series | Kind::Answers => Vec::new(),
        Kind::CalledOff => since.called_off.clone(),
        Kind::Gone => since.perhaps_called_off.clone(),
        Kind::Changed => of(&since.changed),
        Kind::CameBack => since.came_back.clone(),
        Kind::PutBack => of(&since.put_back),
    }
}

fn found(after: &After, named: OccurrenceKey) -> Option<&CutMeeting> {
    let cut = after.cut.as_ref()?;
    cut.meetings.iter().find(|one| one.named == named)
}

/// The meeting that is named, where it is that very one. Another one on the same day can be opened, but nothing is done to it.
fn found_for_certain(after: &After, named: OccurrenceKey) -> Option<&CutMeeting> {
    found(after, named).filter(|one| one.is_certain)
}

pub(crate) fn what(after: &After) -> What {
    match &after.since {
        CutSince::Nothing => What::Nothing,
        CutSince::CannotTell => What::Unsure,
        CutSince::These(since) => {
            let kinds = kinds(since);
            if kinds.iter().any(|kind| !is_earlier(*kind)) {
                What::Later
            } else if !kinds.is_empty() {
                What::Earlier
            } else if since.may_be_more {
                What::Unsure
            } else {
                What::Nothing
            }
        }
    }
}

/// Something is stored of the cut, and none of it has a line: that those who answered are asked again goes without saying where nobody is
/// named.
pub(crate) fn is_kept_for_nothing(after: &After) -> bool {
    these(after).is_some() && what(after) == What::Nothing
}

/// Where a press on a day of a line leads: its meeting, or only its day when nobody can find it there.
pub(crate) fn meeting(after: &After, line: usize, day: usize) -> Option<(Option<Key>, Day)> {
    let since = these(after)?;
    let named = *meetings(*kinds(since).get(line)?, since).get(day)?;
    Some(found(after, named).map_or_else(
        || (None, words::day_of(named)),
        |one| (Some(one.key.clone()), one.day),
    ))
}

/// The meetings of the button of this line, with their days; `None` when it has none.
pub(crate) fn to_cancel(after: &After, line: usize) -> Option<Vec<(Key, Day)>> {
    let since = these(after)?;
    let kind = *kinds(since).get(line)?;
    (kind == Kind::CalledOff).then_some(())?;
    let named = since.called_off.iter();
    // Half of them would look like all.
    named
        .map(|named| found_for_certain(after, *named).map(|one| (one.key.clone(), one.day)))
        .collect()
}

/// What the main button shows: the new series, or the old one at the first meeting that was set back.
pub(crate) fn shows(after: &After) -> Option<(Key, Day)> {
    if what(after) != What::Earlier {
        return after.key.clone();
    }
    let since = these(after)?;
    let set_back = [Kind::CameBack, Kind::PutBack]
        .into_iter()
        .flat_map(|kind| meetings(kind, since));
    set_back
        .filter_map(|named| found(after, named))
        .min_by_key(|one| one.day)
        .map(|one| (one.key.clone(), one.day))
}

// ----- What is said -----

/// The bar over the calendar; `None` when there is nothing to show.
pub(crate) fn bar(after: &After, kind: AccountKind) -> Option<String> {
    let title = words::quoted(&after.title);
    match what(after) {
        What::Nothing | What::Unsure => None,
        What::Later => Some(format!(
            "{title} was changed by somebody else while the series was split."
        )),
        What::Earlier => Some(format!(
            "{title}: {} changed earlier meetings when the series ended.",
            words::provider(kind)
        )),
    }
}

/// The toast where nobody can tell whether somebody changed something.
pub(crate) fn unsure(after: &After, calendar: &Calendar) -> Notice {
    let title = words::quoted(&after.title);
    let day = after.key.as_ref().map(|(_, day)| *day);
    let from = day.map_or_else(String::new, |day| {
        format!(" from {}", words::date(day, calendar))
    });
    Notice {
        text: format!(
            "{title} has a new series{from}. A change that somebody made in the same moment may be missing."
        ),
        offer: after
            .key
            .clone()
            .map(|(key, day)| ("Look them over", Offer::ShowEvent(key, day))),
        error: false,
        undoable: false,
    }
}

/// The dialog of "Show what".
pub(crate) fn face(after: &After, kind: AccountKind, calendar: &Calendar) -> Face {
    let Some(since) = these(after) else {
        return Face::default();
    };
    let is_earlier_only = what(after) == What::Earlier;
    let cut_on = after.cut.as_ref().and_then(|cut| cut.on);
    let on = |day: Day| format!("{} {}", Calendar::weekday(day), words::date(day, calendar));
    let provider = words::provider(kind);
    let (title, said) = if is_earlier_only {
        let before = cut_on.map_or_else(String::new, |day| format!(" before {}", on(day)));
        (
            "Earlier meetings changed",
            format!(
                "{provider} did this when the old series ended{before}. This is in your calendar now:"
            ),
        )
    } else {
        let day = after.key.as_ref().map(|(_, day)| *day).or(cut_on);
        (
            "Changed while the series was split",
            day.map_or_else(
                || "The new series doesn't have this:".to_owned(),
                |day| {
                    format!(
                        "The new series starts on {}. It doesn't have this:",
                        on(day)
                    )
                },
            ),
        )
    };
    let kinds = kinds(since);
    let first_earlier = kinds.iter().position(|kind| is_earlier(*kind));
    let mut lines: Vec<Line> = kinds
        .iter()
        .map(|kind| line(*kind, after, since, calendar))
        .collect();
    if !is_earlier_only && let Some(line) = first_earlier.and_then(|at| lines.get_mut(at)) {
        line.above = format!("{provider} changed earlier meetings too:");
    }
    let act = match (shows(after), is_earlier_only) {
        (None, _) => "",
        (Some(_), true) => "Show the old series",
        (Some(_), false) => "Show the new series",
    };
    Face {
        kind: "dialog",
        size: "large",
        title: title.to_owned(),
        words: vec![said],
        remark: remark(since, &kinds),
        lines,
        act,
        back: "Got it",
        focused: if act.is_empty() { "back" } else { "act" },
        ..Face::default()
    }
}

const NOTHING_BY_ITSELF: &str =
    "my-mail changes none of this by itself, because people would be told.";
const MORE_AND_NOTHING_BY_ITSELF: &str = "There may be more: look over the later meetings. \
     my-mail changes none of this by itself, because people would be told.";
const MORE: &str = "There may be more: look over the later meetings.";

/// What stands under the lines. Of a meeting that is back Microsoft lets nobody call it off, so there is nothing my-mail could do.
fn remark(since: &SinceCut, kinds: &[Kind]) -> &'static str {
    let could = kinds.iter().any(|kind| *kind != Kind::CameBack);
    match (since.may_be_more, could) {
        (true, true) => MORE_AND_NOTHING_BY_ITSELF,
        (true, false) => MORE,
        (false, true) => NOTHING_BY_ITSELF,
        (false, false) => "",
    }
}

/// "1 meeting was", "3 meetings were".
fn meetings_are(count: usize, one: &str, several: &str) -> String {
    match count {
        1 => format!("1 meeting {one}"),
        count => format!("{count} meetings {several}"),
    }
}

#[allow(clippy::too_many_lines)] // One text for each line of the tables in DESIGN §3.29.
fn line(kind: Kind, after: &After, since: &SinceCut, calendar: &Calendar) -> Line {
    let named = meetings(kind, since);
    let count = named.len();
    // One meeting has its words beside its day; of several they are said once, above.
    let days = |one: &str, each: &dyn Fn(usize) -> String| -> Vec<(String, String)> {
        named
            .iter()
            .enumerate()
            .map(|(at, key)| {
                let day = found(after, *key).map_or_else(|| words::day_of(*key), |one| one.day);
                let words = if count == 1 { one.to_owned() } else { each(at) };
                (words::short_day(day, calendar), words)
            })
            .collect()
    };
    let nothing = |_: usize| String::new();
    let several = |words: &str| {
        if count == 1 {
            String::new()
        } else {
            words.to_owned()
        }
    };
    let line = match kind {
        Kind::Series => return series(after, since),
        Kind::Answers => return answers(since),
        Kind::CalledOff => Line {
            icon: "warning",
            warning: true,
            title: meetings_are(
                count,
                "was called off, but is in the new series",
                "were called off, but are in the new series",
            ),
            days: days("", &nothing),
            act: match to_cancel_count(after, since) {
                None => "",
                Some(1) => "Cancel it there…",
                Some(_) => "Cancel them there…",
            },
            ..Line::default()
        },
        Kind::Gone => Line {
            icon: "warning",
            warning: true,
            title: meetings_are(
                count,
                "is gone, perhaps called off",
                "are gone, perhaps called off",
            ),
            words: several("They are in the new series."),
            days: days("It is in the new series.", &nothing),
            ..Line::default()
        },
        Kind::Changed => Line {
            icon: "pencil",
            title: meetings_are(
                count,
                "was changed or answered on its own",
                "were changed or answered on their own",
            ),
            words: several("In the new series they are like the others."),
            days: days("In the new series it is like the others.", &|at| {
                words::parts(&since.changed[at])
            }),
            ..Line::default()
        },
        Kind::CameBack => Line {
            icon: "warning",
            warning: true,
            title: if count == 1 {
                "1 meeting that was called off is back".to_owned()
            } else {
                format!("{count} meetings that were called off are back")
            },
            words: several(
                "They are in your calendar again, and perhaps in the others'. Microsoft didn't let my-mail call them off. Try it in Outlook.",
            ),
            days: days(
                "It is in your calendar again, and perhaps in the others'. Microsoft didn't let my-mail call it off. Try it in Outlook.",
                &nothing,
            ),
            ..Line::default()
        },
        Kind::PutBack => Line {
            icon: "pencil",
            title: meetings_are(
                count,
                "is like the others again",
                "are like the others again",
            ),
            words: several("Open them to change them again."),
            days: days(
                &since.put_back.first().map_or_else(String::new, |one| {
                    format!("{} Open it to change it again.", gone_of(one))
                }),
                &|at| gone_of(&since.put_back[at]),
            ),
            ..Line::default()
        },
    };
    Line {
        opens: true,
        ..line
    }
}

/// How many meetings the button cancels, when it can cancel all of them.
fn to_cancel_count(after: &After, since: &SinceCut) -> Option<usize> {
    let all = since.called_off.iter();
    all.clone()
        .all(|named| found_for_certain(after, *named).is_some())
        .then(|| all.count())
}

/// "Its own title and time are gone."
fn gone_of(change: &LostChange) -> String {
    let own: Vec<String> = change
        .parts
        .iter()
        .filter_map(|part| match part {
            CutPart::Title => Some("title"),
            CutPart::Description => Some("description"),
            CutPart::Place => Some("place"),
            CutPart::Time => Some("time"),
            CutPart::People => Some("people"),
            CutPart::Answers => Some("answers"),
            CutPart::Online => Some("way to join"),
            CutPart::Repeats | CutPart::Other => None,
        })
        .map(str::to_owned)
        .collect();
    let is_one = own.len() == 1
        && !change
            .parts
            .iter()
            .any(|part| matches!(part, CutPart::People | CutPart::Answers));
    match own.len() {
        0 => "What was different in it is gone.".to_owned(),
        _ if is_one => format!("Its own {} is gone.", words::names(&own)),
        _ => format!("Its own {} are gone.", words::names(&own)),
    }
}

/// "The old series has a new title and another place", with both under it.
fn series(after: &After, since: &SinceCut) -> Line {
    let mut said: Vec<String> = since
        .series
        .iter()
        .filter_map(|part| match part {
            CutPart::Title => Some("a new title"),
            CutPart::Description => Some("a new description"),
            CutPart::Place => Some("another place"),
            CutPart::Time => Some("another time"),
            CutPart::Repeats => Some("another way to repeat"),
            CutPart::People => Some("other people"),
            CutPart::Online => Some("another way to join"),
            // Who answered has a line.
            CutPart::Answers | CutPart::Other => None,
        })
        .map(str::to_owned)
        .collect();
    if since.series.contains(&CutPart::Other) || !since.other.is_empty() {
        said.push("something my-mail doesn't know".to_owned());
    }
    let cut = after.cut.as_deref();
    let of = |part, text: fn(&my_mail_core::calendar::AfterCut) -> &str| {
        let text = cut.map(text).map(str::trim).unwrap_or_default();
        (since.series.contains(&part) && !text.is_empty()).then(|| text.to_owned())
    };
    let title = of(CutPart::Title, |cut| &cut.title).map(|title| words::quoted(&title));
    let place = of(CutPart::Place, |cut| &cut.place);
    Line {
        icon: "pencil",
        title: format!("The old series has {}", words::names(&said)),
        words: title
            .into_iter()
            .chain(place)
            .collect::<Vec<_>>()
            .join(" · "),
        code: since.other.join(", "),
        ..Line::default()
    }
}

/// "Lena Fischer and Sam Lee answered meanwhile".
fn answers(since: &SinceCut) -> Line {
    let answers = &since.answers;
    let who = if answers.len() > words::FEW {
        words::people(answers.len())
    } else {
        let names: Vec<String> = answers
            .iter()
            .map(|one| one.who.label().to_owned())
            .collect();
        words::names(&names)
    };
    Line {
        icon: "people",
        title: format!("{who} answered meanwhile"),
        words: "They are asked again.".to_owned(),
        people: if words::has_words(answers) {
            words::rows(answers)
        } else {
            Vec::new()
        },
        ..Line::default()
    }
}

#[cfg(test)]
#[path = "calendar_since_tests.rs"]
pub(crate) mod tests;
