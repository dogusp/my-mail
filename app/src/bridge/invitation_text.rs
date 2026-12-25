//! What the card of an invitation that my-mail judges itself says of the user's calendar and can do there (DESIGN §3.1, "Invitations
//! my-mail judges by itself"). The rest of the card's words are in `reading_text`.

use my_mail_core::{
    CalendarOffer, CalendarProgress, CalendarTrouble, GuestAnswer, Invitation, InvitationAnswer,
    InvitationCalendar, InvitationNote, InvitationState,
};

use super::calendar_change_text;
use super::reading_text::{answer, answer_id, can_send_again, clean, is_warned, named};
use super::reading_view::Cell;

/// The card's values about the calendar, the last roles of `reading_view::INVITATION`. All are empty where nobody looks into one.
pub(crate) fn cells(invitation: &Invitation) -> [Cell; 10] {
    let calendar = invitation.calendar.as_ref();
    let guest = calendar.and_then(|calendar| calendar.guest.as_ref());
    [
        calendar.and_then(stays).unwrap_or_default().into(),
        guest.map_or("", |guest| answer_id(guest.answer)).into(),
        guest.map(said).unwrap_or_default().into(),
        calendar.map_or("", done).into(),
        calendar
            .and_then(|calendar| failed(calendar, &invitation.title))
            .unwrap_or_default()
            .into(),
        calendar.map_or("", asked_again).into(),
        calendar.map_or("", offer).into(),
        show(invitation).into(),
        Cell::Flag(can_try_calendar(invitation)),
        Cell::Flag(is_not_taken(invitation)),
    ]
}

/// The answer holds although the meeting changed otherwise.
fn stays(calendar: &InvitationCalendar) -> Option<String> {
    let given = calendar.stays?;
    Some(format!("{}, and that stays", answer(given)))
}

/// "Lena declined: “I'm travelling.”"
fn said(guest: &GuestAnswer) -> String {
    let who = named(&guest.person, false);
    let said = match guest.answer {
        InvitationAnswer::Accepted => "accepted",
        InvitationAnswer::Tentative => "said maybe",
        InvitationAnswer::Declined => "declined",
    };
    match clean(&guest.note) {
        note if note.is_empty() => format!("{who} {said}"),
        note => format!("{who} {said}: “{note}”"),
    }
}

const fn done(calendar: &InvitationCalendar) -> &'static str {
    match &calendar.guest {
        Some(guest) if guest.is_on_list => "On your guest list",
        None if calendar.is_up_to_date => "Your calendar is up to date",
        _ => "",
    }
}

/// A button's work could not be done. Why is said by the calendar's own message.
fn failed(calendar: &InvitationCalendar, title: &str) -> Option<String> {
    let is_failed = matches!(calendar.progress, CalendarProgress::Failed(_));
    is_failed.then(|| {
        let title = calendar_change_text::quoted(&clean(title));
        format!("Couldn't save {title}.")
    })
}

/// Why nobody got the answer, and the user is asked once more.
const fn asked_again(calendar: &InvitationCalendar) -> &'static str {
    match calendar.trouble {
        Some(CalendarTrouble::OtherTime) => {
            "The time changed before your answer went out, so it wasn't sent. Please answer again."
        }
        Some(CalendarTrouble::Gone) => {
            "This meeting isn't in your calendar any more, so your answer wasn't sent. Please answer again."
        }
        Some(CalendarTrouble::NotTaken | CalendarTrouble::NotTakenForGood) | None => "",
    }
}

/// The words of the card's own button. "Remove from calendar" is an older one's.
const fn offer(calendar: &InvitationCalendar) -> &'static str {
    match calendar.offer {
        Some(CalendarOffer::Update) => "Update my calendar",
        Some(CalendarOffer::Add) => "Add to calendar",
        Some(CalendarOffer::GuestList) => "Add to the guest list",
        Some(CalendarOffer::Remove) | None => "",
    }
}

/// Whether the button does something now: not while what it did is on its way.
pub(crate) fn can_take(calendar: &InvitationCalendar) -> bool {
    let is_idle = matches!(
        calendar.progress,
        CalendarProgress::None | CalendarProgress::Failed(_)
    );
    is_idle && !offer(calendar).is_empty()
}

/// The button that leads to what the calendar has, where that is what one wants to look at.
pub(crate) fn show(invitation: &Invitation) -> &'static str {
    let calendar = invitation.calendar.as_ref();
    let Some(calendar) = calendar.filter(|calendar| calendar.event.is_some()) else {
        return "";
    };
    let is_other = |note: &InvitationNote| matches!(note, InvitationNote::OtherMeetingThere { .. });
    if invitation.notes.iter().any(is_other) {
        return "Show the other one";
    }
    let is_on_list = calendar
        .guest
        .as_ref()
        .is_some_and(|guest| guest.is_on_list);
    // Beside a proposal there is none.
    let is_refused = is_warned(invitation) && invitation.state != InvitationState::Proposal;
    if is_on_list || is_refused {
        "Show in calendar"
    } else {
        ""
    }
}

/// The organiser gets the answer, and the calendar didn't take it.
pub(crate) fn is_not_taken(invitation: &Invitation) -> bool {
    let trouble = invitation.calendar.as_ref().and_then(|it| it.trouble);
    let is_not_taken = matches!(
        trouble,
        Some(CalendarTrouble::NotTaken | CalendarTrouble::NotTakenForGood)
    );
    // The mail comes first: as long as it isn't out nobody gets the answer.
    is_not_taken && !can_send_again(invitation)
}

/// The same, and the calendar can be tried again without a second word to the organiser.
pub(crate) fn can_try_calendar(invitation: &Invitation) -> bool {
    let trouble = invitation.calendar.as_ref().and_then(|it| it.trouble);
    trouble == Some(CalendarTrouble::NotTaken) && is_not_taken(invitation)
}

/// Whether `answer` is written into the calendar, and mailed after that: then it can be taken back on the way there.
pub(crate) fn goes_to_calendar(invitation: &Invitation, answer: InvitationAnswer) -> bool {
    // A meeting that isn't there is not put there to be declined.
    invitation.calendar.as_ref().is_some_and(|calendar| {
        calendar.takes_answer && (calendar.event.is_some() || answer != InvitationAnswer::Declined)
    })
}

/// The toast once a guest's answer is written down: "Lena is on your guest list as accepted".
pub(crate) fn listed(guest: &GuestAnswer) -> String {
    let as_what = match guest.answer {
        InvitationAnswer::Accepted => "accepted",
        InvitationAnswer::Tentative => "maybe",
        InvitationAnswer::Declined => "declined",
    };
    format!(
        "{} is on your guest list as {as_what}",
        named(&guest.person, false)
    )
}

#[cfg(test)]
mod tests {
    use my_mail_core::{ClaimedAddress, DisplayName, Mailbox};

    use super::*;

    fn guest(answer: InvitationAnswer, note: &str) -> GuestAnswer {
        GuestAnswer {
            person: Mailbox {
                name: DisplayName::new("Lena Fischer"),
                address: ClaimedAddress::new("lena@example.com"),
            },
            answer,
            note: note.to_owned(),
            is_on_list: false,
        }
    }

    #[test]
    fn a_guests_answer_stands_with_what_they_wrote() {
        for (answer, note, words, toast) in [
            (InvitationAnswer::Accepted, "", "Lena accepted", "accepted"),
            (
                InvitationAnswer::Tentative,
                " \n",
                "Lena said maybe",
                "maybe",
            ),
            (
                InvitationAnswer::Declined,
                "I'm\ntravelling.\u{202E}",
                "Lena declined: “I'm travelling.”",
                "declined",
            ),
        ] {
            let guest = guest(answer, note);
            assert_eq!(said(&guest), words);
            let expected = format!("Lena is on your guest list as {toast}");
            assert_eq!(listed(&guest), expected);
        }
    }

    #[test]
    fn a_button_does_nothing_while_it_is_at_work() {
        let with = |offer, progress| InvitationCalendar {
            offer,
            progress,
            ..InvitationCalendar::default()
        };
        let update = Some(CalendarOffer::Update);
        assert!(can_take(&with(update, CalendarProgress::None)));
        assert!(!can_take(&with(update, CalendarProgress::Waiting)));
        assert!(!can_take(&with(update, CalendarProgress::Saving)));
        assert!(!can_take(&with(None, CalendarProgress::None)));
        // The older button has a way of its own.
        let remove = Some(CalendarOffer::Remove);
        assert!(!can_take(&with(remove, CalendarProgress::None)));
    }
}
