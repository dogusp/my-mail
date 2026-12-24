//! Every word others read in a mail about a meeting (`docs/DESIGN.md`, "The mails others get"). They stand here and nowhere else.
//!
//! Plain text and always English, clear without my-mail and without its name: first who did what, then what they wrote in quotes,
//! then the meeting.

use my_mail_ical::Answer;
use my_mail_model::Subject;

use crate::times::When;

const HOW_TO_ANSWER: &str = "You can answer in your mail program, or simply reply to this mail.";

/// Subject and text.
pub(crate) type Words = (String, String);

/// What is said of a meeting.
pub(crate) struct Meeting {
    pub(crate) title: String,
    pub(crate) when: When,
    pub(crate) place: String,
}

/// What it was before, where that is different.
#[derive(Default)]
pub(crate) struct Before {
    pub(crate) title: Option<String>,
    pub(crate) when: Option<When>,
    pub(crate) place: Option<String>,
}

/// How an answer is said: in the subject, in the text, and with another time.
fn answered(answer: Answer) -> Option<(&'static str, &'static str)> {
    match answer {
        Answer::Accepted => Some(("Accepted", "accepted")),
        Answer::Tentative => Some(("Maybe", "said maybe")),
        Answer::Declined => Some(("Declined", "declined")),
        _ => None,
    }
}

/// `None` for what is no answer.
pub(crate) fn answer(who: &str, answer: Answer, note: &str, meeting: &Meeting) -> Option<Words> {
    let (subject, said) = answered(answer)?;
    let text = paragraphs(&[
        &format!("{who} {said}."),
        &quoted(note),
        &format!("{}\nWhen: {}", meeting.title, meeting.when.whole()),
    ]);
    Some((format!("{subject}: {}", meeting.title), text))
}

/// The same with another time.
pub(crate) fn other_time(
    who: &str,
    answer: Answer,
    proposed: &When,
    note: &str,
    meeting: &Meeting,
) -> Option<Words> {
    let (subject, said) = answered(answer)?;
    let now = meeting.when.beside(proposed);
    let text = paragraphs(&[
        &format!(
            "{who} {said} and proposes another time:\n{}",
            proposed.whole()
        ),
        &quoted(note),
        &format!("{}\nNow: {now}", meeting.title),
    ]);
    Some((format!("{subject}: {}", meeting.title), text))
}

pub(crate) fn invitation(who: &str, message: &str, meeting: &Meeting, description: &str) -> Words {
    let said = format!("{who} invites you to a meeting.");
    asking("Invitation", &said, message, meeting, description)
}

pub(crate) fn reminder(who: &str, message: &str, meeting: &Meeting, description: &str) -> Words {
    let said = format!("{who} is waiting for your answer.");
    asking("Reminder", &said, message, meeting, description)
}

fn asking(subject: &str, said: &str, message: &str, meeting: &Meeting, description: &str) -> Words {
    let text = paragraphs(&[
        said,
        &quoted(message),
        &facts(meeting, &Before::default()),
        &lines(description),
        HOW_TO_ANSWER,
    ]);
    (format!("{subject}: {}", meeting.title), text)
}

/// `is_time_new`: they have to answer again.
pub(crate) fn changed(
    who: &str,
    message: &str,
    meeting: &Meeting,
    before: &Before,
    is_time_new: bool,
) -> Words {
    let said = if is_time_new {
        format!("{who} changed this meeting. The time is new, so please answer again.")
    } else {
        format!(
            "{who} changed this meeting. The time is the same, so you don't need to answer again."
        )
    };
    let text = paragraphs(&[
        &said,
        &quoted(message),
        &facts(meeting, before),
        if is_time_new { HOW_TO_ANSWER } else { "" },
    ]);
    (format!("Changed: {}", meeting.title), text)
}

/// `is_one_of_many`: the series goes on.
pub(crate) fn called_off(
    who: &str,
    message: &str,
    meeting: &Meeting,
    is_one_of_many: bool,
) -> Words {
    let said = if is_one_of_many {
        format!("{who} cancelled this meeting on one day. The other days stay.")
    } else {
        format!("{who} cancelled this meeting.")
    };
    told("Cancelled", &said, message, meeting)
}

pub(crate) fn uninvited(who: &str, message: &str, meeting: &Meeting) -> Words {
    let said =
        format!("{who} took you off the guest list of this meeting. You don't need to come.");
    told("No longer invited", &said, message, meeting)
}

pub(crate) fn keeps_time(who: &str, message: &str, meeting: &Meeting) -> Words {
    let said =
        format!("{who} keeps the time of this meeting and doesn't take the one you proposed.");
    told("Time stays", &said, message, meeting)
}

fn told(subject: &str, said: &str, message: &str, meeting: &Meeting) -> Words {
    let text = paragraphs(&[said, &quoted(message), &facts(meeting, &Before::default())]);
    (format!("{subject}: {}", meeting.title), text)
}

/// The title and the lines about the meeting, each with what it was before under it.
fn facts(meeting: &Meeting, before: &Before) -> String {
    let mut lines = vec![meeting.title.clone()];
    let was = |lines: &mut Vec<String>, text: Option<String>| {
        lines.extend(text.map(|text| format!("Before: {text}")));
    };
    was(&mut lines, before.title.clone());
    lines.push(format!("When: {}", meeting.when.whole()));
    let when = before.when.as_ref();
    was(&mut lines, when.map(|when| when.beside(&meeting.when)));
    if !meeting.place.is_empty() {
        lines.push(format!("Where: {}", meeting.place));
    }
    was(&mut lines, before.place.clone());
    lines.join("\n")
}

/// A title on one line.
pub(crate) fn title(text: &str) -> String {
    let title = line(text);
    if title.is_empty() {
        "(No title)".to_owned()
    } else {
        title
    }
}

/// A name or a place on one line, without what turns text around.
pub(crate) fn line(text: &str) -> String {
    Subject::new(text).as_str().to_owned()
}

/// What somebody wrote, its lines as they are.
fn lines(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let is_shown = |letter: &char| !letter.is_control() || matches!(letter, '\n' | '\t');
    text.chars()
        .filter(is_shown)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn quoted(text: &str) -> String {
    let text = lines(text);
    if text.is_empty() {
        text
    } else {
        format!("“{text}”")
    }
}

fn paragraphs(all: &[&str]) -> String {
    let all: Vec<&str> = all.iter().copied().filter(|one| !one.is_empty()).collect();
    all.join("\n\n") + "\n"
}

/// The words of a repetition, as the interface has them.
pub(crate) mod repeats {
    use jiff::civil::Weekday;

    pub(crate) const NOT: &str = "Doesn't repeat";
    /// For one that no sentence here says whole.
    pub(crate) const SOMEHOW: &str = "Repeats";
    pub(crate) const DAILY: &str = "Every day";
    pub(crate) const ON_WEEKDAYS: &str = "Every weekday";

    pub(crate) fn weekly(day: Weekday) -> String {
        format!("Every week on {}", weekday(day))
    }

    pub(crate) fn monthly(day: i8) -> String {
        let ending = match (day / 10, day % 10) {
            (1, _) => "th",
            (_, 1) => "st",
            (_, 2) => "nd",
            (_, 3) => "rd",
            _ => "th",
        };
        format!("Every month on the {day}{ending}")
    }

    pub(crate) fn yearly(day: &str) -> String {
        format!("Every year on {day}")
    }

    pub(crate) fn times(text: &str, count: u32) -> String {
        format!("{text}, {count} times")
    }

    pub(crate) fn until(text: &str, day: &str) -> String {
        format!("{text}, until {day}")
    }

    fn weekday(day: Weekday) -> &'static str {
        match day {
            Weekday::Monday => "Monday",
            Weekday::Tuesday => "Tuesday",
            Weekday::Wednesday => "Wednesday",
            Weekday::Thursday => "Thursday",
            Weekday::Friday => "Friday",
            Weekday::Saturday => "Saturday",
            Weekday::Sunday => "Sunday",
        }
    }
}
