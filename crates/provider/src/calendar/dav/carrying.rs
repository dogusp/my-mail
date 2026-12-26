//! What is wished of a whole series, and the single meetings in it that differ.
//!
//! In a file a meeting that differs says everything itself, also what it has from its series. So what is wished of the series has to be
//! written into each of them, or whoever is uninvited would still be invited to one, and a new title stand beside the old one.
//!
//! **What a meeting has of its own stays.** A wish goes in where the meeting still said what the series said before, field by field; of the
//! people only the difference goes in: who joins, who leaves, and who is needed now or not any more. The second time there is nothing left to
//! do. The rule itself is [`EventWish::carried`] and [`carried_kind`], by which it is also shown while it waits.

use my_mail_ical::{Address, Attendee, Event, Series};
use my_mail_model::{EventWish, Invitee, Reminder, StillSays, carried_kind};

use super::{Writer, reminder};
use crate::calendar::error::Refusal;
use crate::calendar::words;

impl Writer<'_> {
    /// Says everything but the times of a series and of its meetings that differ. Those that change are stamped, but the whole is not. In a
    /// series that is new altogether (`is_new`) all of them are already.
    pub(super) fn say_to_all(
        &self,
        series: &mut Series,
        wish: &EventWish,
        is_new: bool,
    ) -> Result<(), Refusal> {
        let master = series.master_mut().ok_or(Refusal::Kept)?;
        let old = master.clone();
        self.say(master, wish)?;
        let single = series.events_mut();
        for event in single.filter(|event| event.occurrence().is_some()) {
            let was = event.clone();
            self.carry(event, &old, wish)?;
            if is_new || *event == was {
                continue;
            }
            let there = event.attendees();
            let is_somebody_out = was
                .attendees()
                .iter()
                .any(|was| find(&there, &was.address).is_none());
            self.stamp(event, is_somebody_out || was.location() != event.location());
        }
        Ok(())
    }

    /// Takes over in a single meeting what is wished of its series, which was `old` before.
    fn carry(&self, event: &mut Event, old: &Event, wish: &EventWish) -> Result<(), Refusal> {
        let still = StillSays {
            title: event.summary() == old.summary(),
            description: event.description() == old.description() && event.html() == old.html(),
            place: event.location() == old.location(),
            show_as: event.show_as() == old.show_as(),
            privacy: event.class() == old.class(),
            categories: event.categories() == old.categories(),
            reminder: shown(event) == shown(old),
            online: event.meeting_links().first() == old.meeting_links().first(),
        };
        self.say(event, &wish.carried(still))?;
        if let Some(people) = &wish.people {
            self.invite_as_well(event, &old.attendees(), people);
        }
        Ok(())
    }

    /// Changes the people of a single meeting as those of its series changed, who were `usual`.
    fn invite_as_well(&self, event: &mut Event, usual: &[Attendee], people: &[Invitee]) {
        let organizer = event.organizer();
        let there = event.attendees();
        let wished: Vec<(Attendee, &Invitee)> = people
            .iter()
            .map(|who| (words::attendee(who), who))
            .collect();
        let mut now = Vec::new();
        for person in &there {
            let mut person = person.clone();
            let will = wished
                .iter()
                .find(|(will, _)| will.address.is_same(&person.address));
            let is_organizer = (organizer.as_ref())
                .is_some_and(|organizer| organizer.address.is_same(&person.address));
            // Nobody could name them, or it is who holds it.
            if person.address.email().is_some() && !is_organizer {
                let was = find(usual, &person.address).map(|was| words::invited(was).kind);
                let is = words::invited(&person).kind;
                match carried_kind(was, Some(is), will.map(|(_, who)| who.kind)) {
                    None => continue,
                    Some(kind) if kind != is => words::set_kind(&mut person, kind),
                    Some(_) => {}
                }
            }
            now.push(person);
        }
        for (person, who) in wished {
            let address = &person.address;
            let was = find(usual, address).map(|was| words::invited(was).kind);
            if find(&there, address).is_none()
                && carried_kind(was, None, Some(who.kind)).is_some()
                && find(&now, address).is_none()
            {
                now.push(person);
            }
        }
        if now != there {
            self.seat(event, &now);
        }
    }
}

fn find<'a>(people: &'a [Attendee], address: &Address) -> Option<&'a Attendee> {
    people.iter().find(|one| one.address.is_same(address))
}

/// When it comes up on the screen.
fn shown(event: &Event) -> Vec<Reminder> {
    let all = event.alarms();
    let all = all.iter().filter_map(reminder);
    all.filter(|one| !one.by_mail).collect()
}

#[cfg(test)]
#[path = "carrying_tests.rs"]
mod tests;
