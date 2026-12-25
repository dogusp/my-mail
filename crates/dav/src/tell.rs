//! Who hears of a change: nobody, or the people of a meeting, and through whom.
//!
//! A server with automatic scheduling (RFC 6638) writes to people as soon as an event is saved, changed or deleted. So
//! **what would tell somebody is refused unless the user asked for it** ([`Telling`]), and what the server does not
//! do is reported, so that the core sends it by mail and nobody is told twice or never.

use my_mail_ical::{Address, Calendar, Event};

use crate::error::{DavError, Result};
use crate::file::{File, differs_privately};
use crate::homes::{Homes, Invitations};

/// What the user decided about the people of an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Telling {
    /// They pressed "Send", or answered: people may hear of it.
    People,
    /// Nobody may hear of it: something without people, one's own reminder, an import. If the server would tell
    /// somebody nevertheless, nothing is done ([`DavError::WouldTell`]).
    Nobody,
    /// What the user answered when the server didn't say who invites people
    /// ([`DavError::InvitationsUndecided`]), now or once for the account. It says **whether** people hear of it. Who tells
    /// them is found out each time: once the server says it, this is [`People`](Self::People) or
    /// [`Nobody`](Self::Nobody).
    Chosen(Choice),
}

/// The two ways out while a server doesn't say who invites people. Something new is written so that the server leaves its
/// people alone. Where people are in it already, the server may tell them as well.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// my-mail tells them by mail ([`Told::ByMail`]).
    ByMail,
    /// my-mail tells nobody.
    Nobody,
}

/// Who was told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Told {
    /// Nobody, and nobody has to be.
    Nobody,
    /// The server told them, or is about to.
    ByServer {
        /// It could not tell these: an invitation by mail reaches them, or nothing does.
        not_reached: Vec<Address>,
    },
    /// The server told nobody. The invitation, the change, the cancellation or the answer has to go by mail.
    ByMail,
    /// Nobody can say whether the server told them. It has the event without the word that it is to leave its people
    /// alone: an earlier try of the same call left it out, or the server dropped it. **Nothing goes by mail by itself**, or
    /// they could be invited twice: the user is asked.
    Unknown,
}

/// Who would write to whom about an event.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sender {
    /// There is nobody else in it.
    None,
    Server,
    /// Not the server: it does not do it, does not know the user by this address, or was told to leave it.
    Mail,
    /// The server or not: it did not say.
    Unknown,
}

/// Whether the user holds the event or is invited, as far as the server knows them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Holds,
    IsInvited,
}

fn sender(homes: &Homes, event: &Event) -> (Sender, Option<Part>) {
    let organizer = event.organizer().map(|organizer| organizer.address);
    let people = event.attendees();
    let holds = organizer
        .as_ref()
        .is_some_and(|who| homes.is_my_address(who));
    let is_invited = !holds
        && people
            .iter()
            .any(|person| homes.is_my_address(&person.address));
    let part = if holds {
        Some(Part::Holds)
    } else if is_invited && organizer.is_some() {
        Some(Part::IsInvited)
    } else {
        None
    };
    let has_others = people.iter().any(|person| {
        !homes.is_my_address(&person.address)
            && organizer
                .as_ref()
                .is_none_or(|organizer| !organizer.is_same(&person.address))
    });
    if !has_others && !is_invited {
        // The organiser alone, or nobody. When the server does not know who the user is, somebody invited is among the
        // others.
        return (Sender::None, part);
    }
    let could_be_the_server = match part {
        Some(Part::Holds) => event.server_tells_the_invited(),
        Some(Part::IsInvited) => event.server_tells_the_organizer(),
        // It could be the user by an address the server knows and did not name.
        None => {
            homes.addresses.is_empty()
                && (event.server_tells_the_invited() || event.server_tells_the_organizer())
        }
    };
    let sender = match homes.invitations {
        Invitations::ByServer if could_be_the_server => Sender::Server,
        Invitations::Unknown | Invitations::Undecided if could_be_the_server => Sender::Unknown,
        _ => Sender::Mail,
    };
    (sender, part)
}

/// The most of all events in a file: one that the server tells about is enough.
fn sender_of(homes: &Homes, calendar: Option<&Calendar>) -> (Sender, Option<Part>) {
    let mut found = (Sender::None, None);
    for event in calendar
        .into_iter()
        .flat_map(|calendar| &calendar.series)
        .flat_map(my_mail_ical::Series::events)
    {
        match sender(homes, event) {
            by_server @ (Sender::Server | Sender::Unknown, _) => return by_server,
            by_mail @ (Sender::Mail, _) => found = by_mail,
            (Sender::None, _) => {}
        }
    }
    found
}

/// What has to be done so that only those hear of it who may.
pub(crate) struct Plan<F> {
    /// The user's addresses.
    pub(crate) own: Vec<Address>,
    /// What to write.
    pub(crate) file: Option<F>,
    /// Who tells, once it is done.
    pub(crate) by: By,
    /// The server is asked not to answer the organiser (`Schedule-Reply: F`).
    pub(crate) is_silent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum By {
    Nobody,
    Server,
    /// The server, except these: it was told to leave them alone, and they are not in the event any more.
    ServerExcept(Vec<Address>),
    Mail,
}

/// Plans a change from `before` to `after`; one of them is missing for something new and for deleting.
pub(crate) fn plan<F: File>(
    homes: &Homes,
    before: Option<&F>,
    after: Option<&F>,
    telling: Telling,
) -> Result<Plan<F>> {
    let (old, part) = sender_of(homes, before.and_then(F::meetings));
    let (new, _) = sender_of(homes, after.and_then(F::meetings));
    let by_server = old == Sender::Server || new == Sender::Server;
    let is_unsaid = matches!(
        homes.invitations,
        Invitations::Unknown | Invitations::Undecided
    );
    // Also where the server was told to leave them: that the user chose it once doesn't mean that they hear of this.
    let is_asked =
        telling == Telling::People && is_unsaid && (old, new) != (Sender::None, Sender::None);
    let is_unknown = is_asked || old == Sender::Unknown || new == Sender::Unknown;
    let mut plan = Plan {
        own: homes.addresses.clone(),
        file: after.cloned(),
        by: By::Nobody,
        is_silent: false,
    };
    if is_unknown {
        return plan_unsaid(homes, plan, before, (old, part), telling);
    }
    if matches!(telling, Telling::People | Telling::Chosen(Choice::ByMail)) {
        plan.by = if by_server {
            // Everybody is the server's from now on, those of an import too. Otherwise they would never hear of it.
            plan.file = plan.file.map(F::told_by_server);
            let left = left_out(homes, before, after);
            if left.is_empty() {
                By::Server
            } else {
                By::ServerExcept(left)
            }
        } else if old == Sender::Mail || new == Sender::Mail {
            By::Mail
        } else {
            By::Nobody
        };
        return Ok(plan);
    }
    if !by_server {
        return Ok(plan);
    }
    match (before, after) {
        // Something new: the server is told to leave it alone, now and later.
        (None, Some(after)) => plan.file = Some(after.clone().told_to_nobody()),
        (Some(before), Some(after)) if differs_privately(before, after) => {}
        (Some(_), None) if part == Some(Part::IsInvited) => plan.is_silent = true,
        // Taking the server's hands off a meeting it has told people about is a cancellation for it (3.2.1.2).
        _ => return Err(DavError::WouldTell),
    }
    Ok(plan)
}

/// The same where the server didn't say whether it tells people. `old` is who tells about what is there, and what the user
/// is in it.
fn plan_unsaid<F: File>(
    homes: &Homes,
    mut plan: Plan<F>,
    before: Option<&F>,
    (old, part): (Sender, Option<Part>),
    telling: Telling,
) -> Result<Plan<F>> {
    let server_may_tell = old == Sender::Unknown;
    let is_quiet = matches!(telling, Telling::Nobody | Telling::Chosen(Choice::Nobody));
    if is_quiet && let Some(before) = before {
        match &plan.file {
            Some(after) if differs_privately(before, after) => return Ok(plan),
            None if part == Some(Part::IsInvited) => {
                plan.is_silent = true;
                return Ok(plan);
            }
            _ => {}
        }
    }
    if homes.invitations != Invitations::Undecided {
        return Err(DavError::InvitationsUnknown);
    }
    let is_said = match telling {
        Telling::Chosen(_) => true,
        // Nobody may hear of it, and nobody will.
        Telling::Nobody => !server_may_tell,
        Telling::People => false,
    };
    if !is_said {
        return Err(DavError::InvitationsUndecided { server_may_tell });
    }
    // A meeting the server may have told people about stays as it is: to take its hands off would be a cancellation for it
    // (3.2.1.2), and to be told twice of a change does less harm than that.
    if !server_may_tell {
        plan.file = plan.file.map(F::told_to_nobody);
    }
    if !is_quiet {
        plan.by = By::Mail;
    }
    Ok(plan)
}

/// Those the server was to leave alone in `before` and who are not in `after`: it does not tell them that it is over.
fn left_out<F: File>(homes: &Homes, before: Option<&F>, after: Option<&F>) -> Vec<Address> {
    let events = |file: Option<&F>| -> Vec<Event> {
        let series = file
            .and_then(F::meetings)
            .into_iter()
            .flat_map(|calendar| &calendar.series);
        series
            .flat_map(my_mail_ical::Series::events)
            .cloned()
            .collect()
    };
    let still: Vec<_> = events(after).iter().flat_map(Event::attendees).collect();
    let mut left: Vec<Address> = Vec::new();
    for event in events(before) {
        if sender(homes, &event).1 != Some(Part::Holds) {
            continue;
        }
        for who in event.left_to_others() {
            if !homes.is_my_address(&who)
                && !still.iter().any(|person| person.address.is_same(&who))
                && !left.iter().any(|known| known.is_same(&who))
            {
                left.push(who);
            }
        }
    }
    left
}

/// What an event at the server says about one of its people.
struct Line {
    who: Address,
    /// The server is to leave them alone.
    is_left: bool,
    /// What the server says about having told them.
    status: Option<String>,
}

/// The lines of those who hear of it: of the user's own meeting the invited, of another's the organiser, and all of them
/// when the server doesn't know who the user is.
fn audience<F: File>(own: &[Address], file: &F) -> Vec<Line> {
    let is_own = |who: &Address| own.iter().any(|own| own.is_same(who));
    let events = file
        .meetings()
        .into_iter()
        .flat_map(|calendar| &calendar.series)
        .flat_map(my_mail_ical::Series::events);
    let mut lines = Vec::new();
    for event in events {
        let holder = event.organizer().map(|organizer| organizer.address);
        let is_mine = holder.as_ref().is_none_or(is_own);
        for (name, is_heard) in [
            ("ATTENDEE", own.is_empty() || is_mine),
            ("ORGANIZER", !is_mine),
        ] {
            for line in event.component().all(name).filter(|_| is_heard) {
                let Some(who) = Address::parse(line.value()).filter(|who| !is_own(who)) else {
                    continue;
                };
                lines.push(Line {
                    who,
                    is_left: line
                        .parameter("SCHEDULE-AGENT")
                        .is_some_and(|word| word.eq_ignore_ascii_case("CLIENT")),
                    status: line.parameter("SCHEDULE-STATUS"),
                });
            }
        }
    }
    lines
}

impl<F: File> Plan<F> {
    /// What came of it. `now` is what the server has, `wished` what it was to have.
    pub(crate) fn told(&self, now: Option<&F>, wished: Option<&F>) -> Told {
        let left = match &self.by {
            By::Nobody | By::Mail => {
                let otherwise = if self.by == By::Mail {
                    Told::ByMail
                } else {
                    Told::Nobody
                };
                return match (now, wished) {
                    (Some(now), Some(wished)) => self.heard(now, wished).unwrap_or(otherwise),
                    _ => otherwise,
                };
            }
            By::Server => &[][..],
            By::ServerExcept(left) => left,
        };
        let mut not_reached = left.to_vec();
        let events = now
            .and_then(F::meetings)
            .into_iter()
            .flat_map(|calendar| &calendar.series)
            .flat_map(my_mail_ical::Series::events);
        for event in events {
            // An earlier try of the same call can have told the server to leave them, when it didn't say yet that it
            // invites.
            let is_own = |who: &Address| self.own.iter().any(|own| own.is_same(who));
            let holder = event.organizer().map(|organizer| organizer.address);
            let left = match holder {
                Some(holder) if !is_own(&holder) => {
                    let is_left = !event.server_tells_the_organizer();
                    is_left.then_some(holder).into_iter().collect()
                }
                _ => {
                    let mut left = event.left_to_others();
                    left.retain(|who| !is_own(who));
                    left
                }
            };
            for address in left.into_iter().chain(event.not_reached()) {
                if !not_reached.iter().any(|known| known.is_same(&address)) {
                    not_reached.push(address);
                }
            }
        }
        Told::ByServer { not_reached }
    }

    /// Whether the server told people though it was not to. The same call can have been made before, when it was known that
    /// the server invites; then it was not told to leave them, and has done it.
    fn heard(&self, now: &F, wished: &F) -> Option<Told> {
        let (there, sent) = (audience(&self.own, now), audience(&self.own, wished));
        let was_left = |line: &Line| {
            sent.iter()
                .any(|sent| sent.is_left && sent.who.is_same(&line.who))
        };
        // Marks that came with the file say what another server did, or this one at another time.
        let is_new = |line: &Line| {
            line.status.is_some()
                && !sent
                    .iter()
                    .any(|sent| sent.status == line.status && sent.who.is_same(&line.who))
        };
        let is_quiet = self.by == By::Nobody;
        let is_told = there
            .iter()
            .any(|line| !line.is_left && is_new(line) && (!is_quiet || was_left(line)));
        if is_told {
            let mut not_reached: Vec<Address> = Vec::new();
            for line in &there {
                let has_failed = line
                    .status
                    .as_ref()
                    .is_some_and(|status| status.trim_start().starts_with(['3', '4', '5']));
                if (line.is_left || has_failed)
                    && !not_reached.iter().any(|known| known.is_same(&line.who))
                {
                    not_reached.push(line.who.clone());
                }
            }
            return Some(Told::ByServer { not_reached });
        }
        there
            .iter()
            .any(|line| !line.is_left && was_left(line))
            .then_some(Told::Unknown)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn homes(invitations: Invitations) -> Homes {
        Homes {
            places: Vec::new(),
            principal: None,
            is_single: false,
            invitations,
            outbox: None,
            inbox: None,
            addresses: vec![
                Address::parse("/principals/ann/").unwrap(),
                Address::mailbox("ann@example.com"),
            ],
            can_make_books: true,
        }
    }

    fn event(lines: &str) -> Calendar {
        let text = format!(
            "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:1\r\nDTSTART:20261215T090000Z\r\n{lines}END:VEVENT\r\n\
             END:VCALENDAR\r\n"
        );
        Calendar::read(text.as_bytes()).unwrap()
    }

    const MINE: &str = "ORGANIZER:mailto:ann@example.com\r\nATTENDEE:mailto:ben@example.com\r\n";
    const THEIRS: &str = "ORGANIZER:mailto:ben@example.com\r\nATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:Ann@example.com\r\n";

    fn by(
        homes: &Homes,
        before: Option<&str>,
        after: Option<&str>,
        telling: Telling,
    ) -> Result<By> {
        let (before, after) = (before.map(event), after.map(event));
        plan(homes, before.as_ref(), after.as_ref(), telling).map(|plan| plan.by)
    }

    #[test]
    fn the_one_who_tells_is_named() {
        let server = homes(Invitations::ByServer);
        let mail = homes(Invitations::ByMail);
        for (homes, lines, expected) in [
            (&server, "", By::Nobody),
            (&server, MINE, By::Server),
            (&server, THEIRS, By::Server),
            (&mail, MINE, By::Mail),
            (&mail, THEIRS, By::Mail),
            // The user by another address: the server does not know that this is them.
            (
                &server,
                "ORGANIZER:mailto:ann@example.net\r\nATTENDEE:mailto:ben@example.com\r\n",
                By::Mail,
            ),
            // The server was told to leave it.
            (
                &server,
                "ORGANIZER:mailto:ann@example.com\r\nATTENDEE;SCHEDULE-AGENT=CLIENT:mailto:ben@example.com\r\n",
                By::Mail,
            ),
            // Nobody but the user.
            (
                &server,
                "ORGANIZER:mailto:ann@example.com\r\nATTENDEE:mailto:ann@example.com\r\n",
                By::Nobody,
            ),
        ] {
            assert_eq!(
                by(homes, None, Some(lines), Telling::People),
                Ok(expected),
                "{lines}"
            );
        }
        // Not every server heeds `NONE`.
        let quiet = event(&MINE.replace("ATTENDEE:", "ATTENDEE;SCHEDULE-AGENT=NONE:"));
        let asked = plan(&server, None, Some(&quiet), Telling::People).unwrap();
        assert_eq!(asked.by, By::Server);
        assert!(!asked.file.unwrap().to_text().contains("SCHEDULE-AGENT"));
        let louder =
            event(&(MINE.replace("ATTENDEE:", "ATTENDEE;SCHEDULE-AGENT=NONE:") + "SUMMARY:x\r\n"));
        let unasked =
            plan(&server, Some(&quiet), Some(&louder), Telling::Nobody).map(|plan| plan.by);
        assert_eq!(unasked, Err(DavError::WouldTell));
        // The last one uninvited, and a meeting deleted.
        assert_eq!(
            by(&server, Some(MINE), Some(""), Telling::People),
            Ok(By::Server)
        );
        assert_eq!(by(&mail, Some(MINE), None, Telling::People), Ok(By::Mail));
    }

    #[test]
    fn nobody_is_told_without_the_users_word() {
        let server = homes(Invitations::ByServer);
        let new = |lines| plan(&server, None, Some(&event(lines)), Telling::Nobody).unwrap();
        let imported = new(MINE);
        let text = imported.file.unwrap().to_text();
        assert_eq!(text.matches("SCHEDULE-AGENT=CLIENT").count(), 2, "{text}");
        assert_eq!(imported.by, By::Nobody);
        assert!(
            !new("SUMMARY:x\r\n")
                .file
                .unwrap()
                .to_text()
                .contains("SCHEDULE")
        );

        let nobody =
            |before: &str, after: Option<&str>| by(&server, Some(before), after, Telling::Nobody);
        let with = |lines: &str, more: &str| format!("{lines}{more}");
        for more in [
            "BEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT5M\r\nEND:VALARM\r\n",
            "TRANSP:TRANSPARENT\r\n",
            "CATEGORIES:Red\r\n",
            "LAST-MODIFIED:20261215T090000Z\r\n",
        ] {
            assert_eq!(
                nobody(MINE, Some(&with(MINE, more))),
                Ok(By::Nobody),
                "{more}"
            );
        }
        for after in [
            with(MINE, "SUMMARY:x\r\n"),
            with(MINE, "ATTENDEE:mailto:cem@example.com\r\n"),
            String::new(),
        ] {
            assert_eq!(
                nobody(MINE, Some(&after)),
                Err(DavError::WouldTell),
                "{after}"
            );
        }
        let accepted = THEIRS.replace("NEEDS-ACTION", "ACCEPTED");
        assert_eq!(nobody(THEIRS, Some(&accepted)), Err(DavError::WouldTell));
        assert_eq!(nobody(MINE, None), Err(DavError::WouldTell));
        // An invitation can be deleted without an answer.
        let theirs = event(THEIRS);
        let silent = plan(&server, Some(&theirs), None, Telling::Nobody).unwrap();
        assert!(silent.is_silent);
        // Where the server tells nobody, nothing is in the way.
        let mail = homes(Invitations::ByMail);
        assert_eq!(by(&mail, Some(MINE), None, Telling::Nobody), Ok(By::Nobody));
    }

    /// An import nobody heard of, and then the user sends it: nobody in it is left out without a word.
    #[test]
    fn whoever_was_imported_in_silence_hears_of_it_when_it_is_sent() {
        let server = homes(Invitations::ByServer);
        let quiet = plan(&server, None, Some(&event(MINE)), Telling::Nobody);
        let quiet = quiet.unwrap().file.unwrap();
        let more = quiet.to_text().replace(
            "END:VEVENT",
            "ATTENDEE:mailto:cem@example.com\r\nEND:VEVENT",
        );
        let more = Calendar::read(more.as_bytes()).unwrap();
        let sent = plan(&server, Some(&quiet), Some(&more), Telling::People).unwrap();
        assert_eq!(sent.by, By::Server);
        let text = sent.file.unwrap().to_text();
        assert!(!text.contains("SCHEDULE-AGENT"), "{text}");

        // Whom the server can't be asked to tell is named: the one who is uninvited, or everybody left to others.
        let not_reached = |before: &Calendar, after: Option<&Calendar>| {
            let plan = plan(&server, Some(before), after, Telling::People).unwrap();
            let Told::ByServer { not_reached } = plan.told(plan.file.as_ref(), plan.file.as_ref())
            else {
                panic!("the server tells the others")
            };
            let all = not_reached.iter().filter_map(Address::email);
            all.collect::<Vec<_>>()
        };
        let cem = event(&MINE.replace("ben@", "cem@"));
        assert_eq!(not_reached(&more, Some(&cem)), ["ben@example.com"]);
        assert_eq!(not_reached(&more, None), ["ben@example.com"]);
        let none = event(&MINE.replace("ATTENDEE:", "ATTENDEE;SCHEDULE-AGENT=NONE:"));
        assert_eq!(not_reached(&none, None), ["ben@example.com"]);
        assert_eq!(not_reached(&event(MINE), None), [""; 0]);
        // All of them left to others: all of them by mail.
        let by = |after| {
            plan(&server, Some(&quiet), after, Telling::People)
                .unwrap()
                .by
        };
        assert_eq!(by(None), By::Mail);
        assert_eq!(by(Some(&quiet)), By::Mail);
    }

    #[test]
    fn who_was_not_reached_is_told_once() {
        let now = event(
            "ATTENDEE;SCHEDULE-STATUS=5.2:mailto:ben@example.com\r\nATTENDEE;SCHEDULE-STATUS=5.2:mailto:BEN@example.com\r\n\
             ATTENDEE;SCHEDULE-STATUS=1.2:mailto:cem@example.com\r\n",
        );
        let told = |by| {
            let homes = homes(Invitations::ByServer);
            let plan = Plan {
                by,
                ..plan::<Calendar>(&homes, None, None, Telling::Nobody).unwrap()
            };
            (
                plan.told(Some(&now), plan.file.as_ref()),
                plan.told(None, None),
            )
        };
        let Told::ByServer { not_reached } = told(By::Server).0 else {
            panic!("the server")
        };
        assert_eq!(not_reached.len(), 1);
        assert_eq!(told(By::Mail), (Told::ByMail, Told::ByMail));
        // Whom the server was told to leave: the invited of one's own meeting, the organiser of another.
        let server = homes(Invitations::ByServer);
        for (lines, expected) in [(MINE, "ben@example.com"), (THEIRS, "ben@example.com")] {
            let lines = format!("{lines}ATTENDEE:mailto:ANN@example.com\r\n");
            let more = "ATTENDEE:mailto:cem@example.com\r\n";
            let is_mine = lines.starts_with(MINE);
            let mut quiet = event(&(lines + if is_mine { "" } else { more }));
            quiet.set_schedule_agent(my_mail_ical::ScheduleAgent::Client);
            let plan = plan(&server, None, Some(&event(MINE)), Telling::People).unwrap();
            let Told::ByServer { not_reached } = plan.told(Some(&quiet), plan.file.as_ref()) else {
                panic!("the server")
            };
            let named: Vec<_> = not_reached.iter().filter_map(Address::email).collect();
            assert_eq!(named, [expected]);
        }
        assert_eq!(told(By::Nobody), (Told::Nobody, Told::Nobody));
    }
}
