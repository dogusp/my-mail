//! The agenda (milestone D1): today and the next 7 days of every account's calendar, read only, and
//! the next-meeting card (`docs/ARCHITECTURE.md` §9.9).
//!
//! - **the hub** ([`hub`]), one task that reads the calendars now and then, keeps them in the store
//!   and tells what changed, also when only time went by;
//! - **the days, the details** ([`days`]) **and the card** ([`card`]): pure functions of what is
//!   kept, the time and the time zone;
//! - **the clock** ([`clock`]): the wall clock and the time zone, which follow sleep and changes;
//! - **join links** ([`join`]): which are known and safe to open;
//! - **from Microsoft Graph to the store** ([`map`]);
//! - **the values** the interface sends and receives ([`view`]).

mod card;
pub(crate) mod clock;
mod days;
mod hub;
mod join;
mod map;
mod view;

use my_mail_model::AccountId;
use my_mail_store::{CalendarEntry, KeptAgenda, Store};
use my_mail_sync::Connectivity;
use tokio::sync::{mpsc, oneshot, watch};

pub use my_mail_model::MeetingService;
pub use view::{
    AccountTrouble, Agenda, AgendaCommand, AgendaDay, AgendaEvent, AgendaRow, AsOf, Card,
    CardContent, CardMeeting, Countdown, EventDetails, EventKey, Known, LinkText, MonthDay,
    Participant, Phase, Phase as EventPhase, Place, RepeatPattern, Repeats, Trouble, Upcoming,
};

use self::clock::Clock;
pub(crate) use self::days::JOIN_EARLY;
use crate::accounts::tokens::Mailboxes;
use crate::driver::Work;
use crate::event::EventSink;
use crate::mail::Mailbox;
use crate::mail::clients::Clients;
use crate::reading::Desktop;
use crate::{Event, Settings};

/// What the hub is told.
#[derive(Debug)]
pub(crate) enum Input {
    /// A command from the interface.
    Command(AgendaCommand),
    /// The calendar of this account may be different: mail about a meeting came, or an invitation
    /// was answered.
    Changed(AccountId),
    /// The window came to the front: somebody looks, perhaps after a journey to another time zone.
    Looked,
    /// Stop, then answer. The store may be closed after that.
    Shutdown(oneshot::Sender<()>),
}

/// The hub, before it runs.
pub(crate) struct Opened {
    /// Where commands, news and the shutdown go.
    pub(crate) inputs: mpsc::UnboundedSender<Input>,
    /// The hub, to be run.
    pub(crate) run: Work,
}

/// What the hub works with.
pub(crate) struct Parts<M, D, C> {
    pub(crate) store: Store,
    pub(crate) clients: Clients<M>,
    pub(crate) mailboxes: watch::Receiver<Mailboxes<M>>,
    pub(crate) network: watch::Receiver<Connectivity>,
    pub(crate) settings: watch::Receiver<Settings>,
    pub(crate) desktop: D,
    pub(crate) clock: C,
    pub(crate) events: EventSink,
}

/// What was kept of the calendars before they were read as a whole: an event with its account and where it is.
pub(crate) struct KeptEvent {
    pub(crate) id: EventKey,
    pub(crate) place: Place,
    pub(crate) entry: CalendarEntry,
}

/// The events of `kept` that are shown, for the calendar's views until the calendars themselves are here.
pub(crate) fn kept_events(kept: &[KeptAgenda]) -> impl Iterator<Item = KeptEvent> {
    days::items(kept).into_iter().map(|item| KeptEvent {
        place: item.place(),
        id: item.id,
        entry: item.entry,
    })
}

/// Makes the hub.
pub(crate) fn open<M: Mailbox, D: Desktop, C: Clock>(parts: Parts<M, D, C>) -> Opened {
    let (inputs, receiver) = mpsc::unbounded_channel();
    Opened {
        inputs,
        run: Box::pin(hub::Hub::new(parts).run(receiver)),
    }
}

/// Answers `command` in a core that has no calendars.
pub(crate) fn answer_without_mail(command: &AgendaCommand, events: &EventSink) {
    let gone = |event: &EventKey| AgendaEvent::DetailsGone {
        event: event.clone(),
    };
    let answer = match command {
        AgendaCommand::Query => {
            events.emit(Event::Agenda(AgendaEvent::Agenda(Agenda {
                known: Known::NoCalendar,
                troubles: Vec::new(),
                days: Vec::new(),
                begun: 0,
                meetings_today: 0,
                upcoming: None,
            })));
            AgendaEvent::Card(Card {
                content: CardContent::Hidden,
                as_of: None,
            })
        }
        AgendaCommand::OpenDetails { event }
        | AgendaCommand::Join { event, .. }
        | AgendaCommand::OpenInBrowser { event, .. } => gone(event),
        AgendaCommand::Show { .. } | AgendaCommand::Refresh | AgendaCommand::CloseDetails => return,
    };
    events.emit(Event::Agenda(answer));
}

#[cfg(test)]
pub(crate) mod tests;
