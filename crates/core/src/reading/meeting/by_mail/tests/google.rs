//! What a mail comes to beside what Google has of the meeting.

use super::*;

/// The card, and what is left to do, where the user is invited.
fn beside(mail: &ByMail, reading: &Reading, there: &Known) -> (Option<Meeting>, Offers) {
    match mail.judge_beside_google(reading, there, true) {
        (Found::Card(card), offers) => (Some(card), offers),
        (Found::Nothing, offers) => (None, offers),
        (Found::Several(count), _) => panic!("{count}"),
    }
}

const NOTHING: (bool, bool, Option<CalendarOffer>) = (false, false, None);

#[test]
fn the_answer_goes_through_google_for_the_time_google_has() {
    let there = known(EVENT);
    let invitation = mail("REQUEST", EVENT);
    let (card, offers) = beside(&invitation, &priya(), &there);
    let card = card.unwrap();
    assert!(card.asks_answer && card.takes_proposals);
    assert_eq!(does(&offers), (false, true, None));
    // Google doesn't say that the user is invited: a mailing list is.
    let (found, offers) = invitation.judge_beside_google(&priya(), &there, false);
    assert!(matches!(found, Found::Card(card) if card.asks_answer));
    assert_eq!(does(&offers), NOTHING);
}

#[test]
fn a_change_google_does_not_have_is_shown_and_never_written() {
    let there = known(&with(&[ACCEPTED]));
    let later = mail("REQUEST", &with(&LATER));
    for mail in [&later, &proven(&later)] {
        let (card, offers) = beside(mail, &priya(), &there);
        let card = card.unwrap();
        assert!(card.asks_answer && shown(&card).instead_of.is_some());
        assert_eq!(does(&offers), NOTHING);
    }
    // Another room alone leaves the answer, and has no button either.
    let room = with(&[("SEQUENCE:1", "SEQUENCE:2"), ("Room 4", "Room 2")]);
    let (card, offers) = beside(&mail("REQUEST", &room), &priya(), &there);
    assert!(!card.unwrap().asks_answer);
    assert_eq!(offers.stays, Some(InvitationAnswer::Accepted));
    assert_eq!(does(&offers), NOTHING);
}

#[test]
fn what_was_called_off_can_be_taken_out() {
    let there = known(&with(&[ACCEPTED]));
    let off = mail("CANCEL", &with(&[("SEQUENCE:1", "SEQUENCE:2")]));
    let (_, offers) = beside(&proven(&off), &priya(), &there);
    assert_eq!(does(&offers), (false, false, Some(CalendarOffer::Remove)));
    let (_, offers) = beside(&off, &from("Sam Lee", SAM), &there);
    assert_eq!(does(&offers), NOTHING);
}

#[test]
fn a_day_that_google_took_out_is_not_in_the_calendar() {
    let day = [
        ("20261217T130000Z", "20261218T130000Z"),
        ("20261217T140000Z", "20261218T140000Z"),
        ("SEQUENCE:1", "SEQUENCE:2"),
    ];
    let day = with(&day) + "RECURRENCE-ID:20261218T130000Z\r\nSTATUS:CANCELLED\r\n";
    let series = format!("{EVENT}RRULE:FREQ=DAILY;COUNT=5\r\n");
    let off = mail("CANCEL", &day);
    let (card, offers) = beside(&off, &priya(), &known(&series));
    assert!(matches!(card.unwrap().state, State::Cancelled));
    assert_eq!(offers.offer, Some(CalendarOffer::Remove));

    let mut there = known(&series);
    let id = "20261218T130000Z"
        .parse::<my_mail_model::OccurrenceKey>()
        .unwrap();
    let id = id.to_string().parse().unwrap();
    assert!(there.series.leave_out(id, &TimeZone::UTC));
    let (card, offers) = beside(&off, &priya(), &there);
    assert!(matches!(card.unwrap().state, State::NotInCalendar));
    assert_eq!(does(&offers), NOTHING);
    assert!(!off.is_ahead_of(&priya(), &there));
}

#[test]
fn a_guests_answer_is_left_to_google() {
    let lena = from("Lena", "lena@example.com");
    let own = known(&with(&[(PRIYA, ME)]));
    let (card, offers) = beside(&of_lena("REPLY", "ACCEPTED"), &lena, &own);
    assert!(card.is_none() && offers.guest.is_none());
    assert_eq!(does(&offers), NOTHING);
    assert!(!of_lena("REPLY", "ACCEPTED").is_ahead_of(&lena, &own));
    // Another time is something else: Google knows none.
    let (card, _) = beside(&of_lena("COUNTER", "TENTATIVE"), &lena, &own);
    assert!(matches!(card.unwrap().state, State::Proposal));
}

#[test]
fn only_news_of_the_organiser_is_waited_for() {
    let there = known(EVENT);
    let is_ahead = |mail: &ByMail, reading: &Reading| mail.is_ahead_of(reading, &there);
    assert!(is_ahead(&mail("REQUEST", &with(&LATER)), &priya()));
    let off = with(&[("SEQUENCE:1", "SEQUENCE:2")]);
    assert!(is_ahead(&mail("CANCEL", &off), &priya()));
    assert!(!is_ahead(&mail("REQUEST", EVENT), &priya()));
    // An older one says something else, too, and nothing new.
    let older = with(&[("SEQUENCE:1", "SEQUENCE:0"), ("Room 4", "Room 2")]);
    assert!(!is_ahead(&mail("REQUEST", &older), &priya()));
    let other = of_lena("COUNTER", "DECLINED");
    assert!(!is_ahead(&other, &from("Lena", "lena@example.com")));
}
