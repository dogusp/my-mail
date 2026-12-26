//! What every event and every contact goes through before it is brought in, wherever it comes from. See the module above.

use jiff::Timestamp;
use jiff::tz::TimeZone;
use my_mail_ical::{
    Address, Budget, Calendar, Contact, Event, Organizer, ScheduleAgent, Series, Trigger,
};

use super::{Item, ItemError, ItemLoss, ItemLossKind};

/// An address that nobody has and no mail can go to, as Exchange and Outlook write it.
const NOBODY: &str = "invalid:nomail";

/// So many people without an address who hold a meeting are named: each changed time can have another one.
const MOST_HOLDERS: usize = 20;

/// For each time of a series that is named by itself, the lines of the series are looked through: so many altogether, and no more. A
/// series with a hundred lines and all twenty thousand dates that are ever read is at a hundredth of it.
const MOST_LOOKED_THROUGH: usize = 200_000_000;

/// Who brings something in, and when.
#[derive(Clone, Copy)]
pub struct Now<'a> {
    /// All addresses of the account it goes to.
    pub addresses: &'a [Address],
    /// The time.
    pub at: Timestamp,
    /// Where the user is.
    pub zone: &'a TimeZone,
}

impl std::fmt::Debug for Now<'_> {
    /// Without the addresses.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Now")
            .field("at", &self.at)
            .finish_non_exhaustive()
    }
}

/// Whose event it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Whose {
    /// The user's own, with nobody else in it.
    Own,
    /// A meeting that the user holds, by the address of its organiser.
    Held,
    /// Somebody else's meeting, or one where nobody can say whose it is. The user may never invite or tell anybody for it.
    Theirs,
}

impl Item {
    /// Takes an event in as a stranger's: `text` is a calendar with one event and its changed times.
    ///
    /// # Errors
    /// [`ItemError::Damaged`] and [`ItemError::TooLarge`].
    pub fn event(text: &[u8], now: &Now<'_>) -> Result<Self, ItemError> {
        let there = Calendar::read(text)?;
        let components = count_events(text)?;
        let [series] = &there.series[..] else {
            return Err(ItemError::Damaged);
        };
        if series.any().is_none_or(|event| event.start().is_none()) {
            return Err(ItemError::Damaged);
        }
        if is_too_much(series) {
            return Err(ItemError::TooLarge);
        }
        let mut losses = Vec::new();
        if there.left_out() > 0 {
            losses.push(ItemLoss::new(ItemLossKind::Lines(there.left_out())));
        }
        if there.is_cut() {
            losses.push(ItemLoss::new(ItemLossKind::End));
        }
        let older = components.saturating_sub(series.events().count());
        if older > 0 {
            losses.push(ItemLoss::new(ItemLossKind::OlderCopy(older)));
        }

        let reminders = reminders(series, now);
        let mails = series.events().map(mails).sum::<usize>();
        if mails > 0 {
            losses.push(ItemLoss::new(ItemLossKind::MailReminder(mails)));
        }
        // Reminders that are there stay as they are when others are set, and a server sends those that are mails. So none is there.
        let bare = without_alarms(&series.to_calendar().without_method().to_text());
        let mut calendar = Calendar::read(bare.as_bytes())?;
        let [series] = &mut calendar.series[..] else {
            return Err(ItemError::Damaged);
        };
        let mut whose = Whose::Own;
        for (event, reminders) in series.events_mut().zip(reminders) {
            if !reminders.is_empty() {
                event.set_reminders(&reminders);
                // Those of the times that are over do not come any more.
                event.acknowledge(now.at);
            }
            let own = hold(event, now, &mut losses);
            whose = match (whose, own) {
                (Whose::Theirs, _) | (_, Whose::Theirs) => Whose::Theirs,
                (Whose::Held, _) | (_, Whose::Held) => Whose::Held,
                (Whose::Own, Whose::Own) => Whose::Own,
            };
        }
        calendar.set_schedule_agent(ScheduleAgent::Client);
        Ok(Self::Event {
            calendar: Box::new(calendar),
            whose,
            losses,
        })
    }

    /// Takes a contact in: `text` is one card.
    ///
    /// # Errors
    /// [`ItemError::Damaged`] and [`ItemError::TooLarge`].
    pub fn contact(text: &[u8], is_cut: bool) -> Result<Self, ItemError> {
        let mut all = Contact::read_all(text)?;
        if all.len() != 1 {
            return Err(ItemError::Damaged);
        }
        let contact = Box::new(all.remove(0));
        let mut losses = Vec::new();
        let left_out = my_mail_ical::Document::read(text)?.left_out;
        if left_out > 0 {
            losses.push(ItemLoss::new(ItemLossKind::Lines(left_out)));
        }
        if is_cut || contact.is_cut() {
            losses.push(ItemLoss::new(ItemLossKind::End));
        }
        Ok(Self::Contact { contact, losses })
    }
}

/// How many events are written in `text`.
fn count_events(text: &[u8]) -> Result<usize, ItemError> {
    let document = my_mail_ical::Document::read(text)?;
    let calendars = document.components.iter();
    let calendars = calendars.filter(|component| component.is("VCALENDAR"));
    let events = calendars.flat_map(my_mail_ical::Component::components);
    Ok(events.filter(|component| component.is("VEVENT")).count())
}

/// Whether an event was made to keep whoever reads it busy for hours: a series with a million lines, and a hundred thousand times that are
/// different or left out.
fn is_too_much(series: &Series) -> bool {
    let Some(master) = series.master() else {
        return false;
    };
    let lines = master.component().properties();
    let dates = lines
        .iter()
        .filter(|line| ["EXDATE", "RDATE"].iter().any(|name| line.is(name)))
        .map(|line| line.value().split(',').count());
    let times = dates.sum::<usize>() + series.changed().len();
    lines.len().saturating_mul(times) > MOST_LOOKED_THROUGH
}

/// Sees to it that a meeting has somebody who holds it, and says whose it is.
fn hold(event: &mut Event, now: &Now<'_>, losses: &mut Vec<ItemLoss>) -> Whose {
    let holder = event.organizer();
    if !event.has_people() && holder.is_none() {
        return Whose::Own;
    }
    let is_user = |holder: &Organizer| {
        holder.address.email().is_some()
            && now.addresses.iter().any(|own| own.is_same(&holder.address))
    };
    match holder {
        Some(holder) if is_user(&holder) => {
            if event.has_people() {
                Whose::Held
            } else {
                Whose::Own
            }
        }
        Some(holder) if holder.address.email().is_some() => Whose::Theirs,
        holder => {
            let name = holder.map(|holder| holder.name).unwrap_or_default();
            let address = Address::parse(NOBODY).unwrap_or_else(|| Address::mailbox(""));
            event.set_organizer(Some(&Organizer::new(address, &name)));
            let loss = ItemLoss {
                kind: ItemLossKind::Organizer,
                name: Some(name).filter(|name| !name.is_empty()),
            };
            let is_holder = |loss: &&ItemLoss| loss.kind == ItemLossKind::Organizer;
            let loss = if losses.iter().filter(is_holder).count() < MOST_HOLDERS {
                loss
            } else {
                ItemLoss::new(ItemLossKind::Organizer)
            };
            if !losses.contains(&loss) {
                losses.push(loss);
            }
            Whose::Theirs
        }
    }
}

/// How many reminders of an event are mails.
fn mails(event: &Event) -> usize {
    let alarms = event.component().components().iter();
    let alarms = alarms.filter(|component| component.is("VALARM"));
    let is_mail = |alarm: &&my_mail_ical::Component| {
        let action = alarm.property("ACTION");
        action.is_some_and(|action| action.value().trim().eq_ignore_ascii_case("EMAIL"))
    };
    alarms.filter(is_mail).count()
}

/// The reminders of each event of `series` that can still come.
fn reminders(series: &Series, now: &Now<'_>) -> Vec<Vec<Trigger>> {
    let is_series = series.repeats();
    let is_over = || {
        let bounds = series.bounds_within(now.zone, &mut Budget::new());
        // One without a time is; one that has no end, or whose end nobody can say, is not.
        bounds.is_none_or(|(_, last)| last.is_some_and(|last| last <= now.at))
    };
    let mut is_series_over = None;
    let zones = series.zones();
    let mut of = |event: &Event| {
        let shown = event
            .alarms()
            .into_iter()
            .filter(my_mail_ical::Alarm::is_shown);
        let mut triggers: Vec<_> = shown.map(|alarm| alarm.trigger).collect();
        if triggers.is_empty() {
            return triggers;
        }
        triggers.retain(|trigger| !matches!(trigger, Trigger::At(at) if *at <= now.at));
        if is_series && event.occurrence().is_none() {
            if *is_series_over.get_or_insert_with(is_over) {
                triggers.clear();
            }
            return triggers;
        }
        let moment = |time| zones.moment(&time, now.zone);
        let start = event.start().and_then(moment);
        let end = event.end().and_then(moment).or(start);
        let (Some(start), Some(end)) = (start, end) else {
            return Vec::new();
        };
        triggers.retain(|trigger| trigger.moment(start, end).is_some_and(|at| at > now.at));
        triggers
    };
    series.events().map(&mut of).collect()
}

/// A calendar as `crates/ical` writes it, without its reminders.
fn without_alarms(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut depth = 0_usize;
    for line in text.split_inclusive("\r\n") {
        let begins = line.strip_prefix("BEGIN:").map(str::trim_end);
        let is_alarm = begins.is_some_and(|name| name.eq_ignore_ascii_case("VALARM"));
        if is_alarm || begins.is_some() && depth > 0 {
            depth += 1;
        } else if depth == 0 {
            out.push_str(line);
        } else if line.starts_with("END:") {
            depth -= 1;
        }
    }
    out
}
