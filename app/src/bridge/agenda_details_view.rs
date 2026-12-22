//! What `AgendaDetails` shows: the chosen event of the agenda (ARCHITECTURE §9.10). Plain Rust, tested
//! without Qt.
//!
//! What is on screen stays until the core has answered for the next event, so nothing flickers while
//! the keys run through the list; an answer for one that is not chosen any more is dropped. While
//! nobody sees the agenda the core has no details to keep up to date.

use my_mail_core::{
    AccountId, AgendaCommand, AgendaEvent, Day, EventDetails, EventKey, LinkText, ParentWindow,
    Recipient, Subject,
};

use super::agenda_text as words;
use super::reading_view::Cell;
use super::when::Calendar;

/// The properties, and the rows of the people.
#[allow(clippy::struct_excessive_bools)] // one flag per property
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Face {
    pub(crate) state: &'static str,
    pub(crate) title: String,
    pub(crate) when_text: String,
    pub(crate) place_text: String,
    pub(crate) online: bool,
    pub(crate) repeats_text: String,
    pub(crate) joinable: bool,
    pub(crate) people_text: String,
    pub(crate) people: Vec<Vec<Cell>>,
    pub(crate) preview: String,
    pub(crate) can_mail_everyone: bool,
    pub(crate) can_open_in_browser: bool,
}

/// What the object does after a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    Send(AgendaCommand),
    /// Another event is shown.
    Replaced,
    Announce(&'static str),
    Copy(LinkText),
    /// Write a new mail.
    Write {
        account: AccountId,
        to: Vec<Recipient>,
        subject: Subject,
    },
}

/// Everybody in a meeting but the user, as a mail is addressed. An invitation can name somebody
/// without an address that mail can be sent to; they are left out. Nobody where no people are listed.
fn everyone(details: &EventDetails) -> Vec<Recipient> {
    if words::invited(&details.people).is_empty() {
        return Vec::new();
    }
    details
        .people
        .iter()
        .filter(|person| !person.you)
        .filter_map(|person| {
            let address = person.mailbox.address.as_str().parse().ok()?;
            Some(Recipient::new(person.mailbox.name.as_str(), address))
        })
        .collect()
}

/// The details.
#[derive(Debug, Default)]
pub(crate) struct DetailsView {
    /// The event that is chosen.
    chosen: Option<EventKey>,
    /// What is on screen.
    details: Option<EventDetails>,
    /// The chosen event is not in the calendar any more.
    gone: bool,
    /// The core's today, for "Today" and "Tomorrow".
    today: Option<Day>,
    /// Somebody sees the agenda.
    seen: bool,
    effects: Vec<Effect>,
}

impl DetailsView {
    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// The agenda has something else chosen.
    pub(crate) fn choose(&mut self, event: Option<EventKey>) {
        if self.chosen == event && !self.gone {
            return;
        }
        self.gone = false;
        self.chosen = event;
        if self.chosen.is_none() {
            self.details = None;
        }
        self.ask();
    }

    /// Somebody sees the agenda, or no longer does.
    pub(crate) fn set_seen(&mut self, seen: bool) {
        if self.seen != seen {
            self.seen = seen;
            if self.chosen.is_some() {
                self.ask();
            }
        }
    }

    /// Tells the core which details are to be kept up to date.
    fn ask(&mut self) {
        let command = match &self.chosen {
            Some(event) if self.seen => AgendaCommand::OpenDetails {
                event: event.clone(),
            },
            _ => AgendaCommand::CloseDetails,
        };
        self.effects.push(Effect::Send(command));
    }

    /// Takes in an event; false when it changes nothing here.
    pub(crate) fn apply(&mut self, event: AgendaEvent) -> bool {
        match event {
            AgendaEvent::Agenda(agenda) => {
                let today = agenda.days.first().map(|day| day.day);
                today.is_some() && std::mem::replace(&mut self.today, today) != today
            }
            AgendaEvent::Details(details) if self.chosen.as_ref() == Some(&details.id) => {
                let another = self.details.as_ref().map(|shown| &shown.id) != Some(&details.id);
                self.gone = false;
                self.details = Some(*details);
                if another {
                    self.effects.push(Effect::Replaced);
                }
                true
            }
            AgendaEvent::DetailsGone { event } if self.chosen.as_ref() == Some(&event) => {
                // Nothing keeps it chosen: it can be asked for again.
                self.chosen = None;
                self.details = None;
                self.gone = true;
                self.effects.push(Effect::Announce(
                    "This meeting isn't in your calendar any more.",
                ));
                true
            }
            _ => false,
        }
    }

    pub(crate) fn face(&self, calendar: &Calendar) -> Face {
        let Some(details) = &self.details else {
            return Face {
                state: if self.gone { "gone" } else { "none" },
                ..Face::default()
            };
        };
        Face {
            state: "event",
            title: words::title(&details.title, details.private),
            when_text: words::when(details.time, details.countdown, self.today, calendar),
            place_text: words::place_in_full(&details.place),
            online: details.place.online.is_some(),
            repeats_text: words::repeats(&details.repeats, calendar),
            joinable: details.join_link.is_some(),
            people_text: words::invited(&details.people),
            // An appointment of the user's own has nobody else in it.
            people: if words::invited(&details.people).is_empty() {
                Vec::new()
            } else {
                words::people(&details.people)
            },
            preview: details.preview.clone(),
            can_mail_everyone: !everyone(details).is_empty(),
            can_open_in_browser: details.in_browser,
        }
    }

    // ----- What the user does -----

    pub(crate) fn join(&mut self, window: ParentWindow) {
        if let Some(details) = self.details.as_ref().filter(|it| it.join_link.is_some()) {
            self.effects.push(Effect::Send(AgendaCommand::Join {
                event: details.id.clone(),
                window,
            }));
        }
    }

    pub(crate) fn copy_link(&mut self) {
        let link = self.details.as_ref().and_then(|it| it.join_link.as_ref());
        if let Some(link) = link {
            self.effects.push(Effect::Copy(link.clone()));
        }
    }

    pub(crate) fn mail_everyone(&mut self) {
        let Some(details) = &self.details else {
            return;
        };
        let to = everyone(details);
        if !to.is_empty() {
            self.effects.push(Effect::Write {
                account: details.id.account,
                to,
                subject: Subject::new(&details.title),
            });
        }
    }

    pub(crate) fn open_in_browser(&mut self, window: ParentWindow) {
        if let Some(details) = self.details.as_ref().filter(|it| it.in_browser) {
            self.effects
                .push(Effect::Send(AgendaCommand::OpenInBrowser {
                    event: details.id.clone(),
                    window,
                }));
        }
    }
}

#[cfg(test)]
mod tests {
    use my_mail_core::{
        AccountId, Agenda, AgendaDay, CalendarAnswer, CalendarTime, Countdown, Known,
        MeetingService, Participant, Place, Repeats, Timestamp,
    };

    use super::*;
    use crate::bridge::message_text::tests::who;
    use crate::bridge::when::tests::{NOW, calendar};

    const MINUTE: i64 = 60_000;

    fn id(name: &str) -> EventKey {
        EventKey {
            account: "0198c6de-0000-7000-8000-000000000001"
                .parse::<AccountId>()
                .expect("an account's id"),
            event: name.parse().expect("an event's id"),
        }
    }

    fn details(name: &str) -> EventDetails {
        let at = |minutes: i64| Timestamp::from_unix_millis(NOW + minutes * MINUTE);
        let person = |name: &str, answer| Participant {
            mailbox: who(name, "someone@example.com"),
            you: false,
            optional: false,
            answer: Some(answer),
        };
        EventDetails {
            id: id(name),
            title: name.to_owned(),
            time: CalendarTime::Timed {
                start: at(12),
                end: at(27),
            },
            countdown: Some(Countdown::StartsIn(12)),
            place: Place {
                room: String::new(),
                online: Some(MeetingService::Teams),
            },
            join_link: Some(LinkText("https://teams.example.com/join".to_owned())),
            in_browser: true,
            repeats: Repeats::Yes,
            organiser: None,
            people: vec![
                person("Mara Lindqvist", CalendarAnswer::Organiser),
                person("Tom Becker", CalendarAnswer::Accepted),
            ],
            preview: "Short round.".to_owned(),
            answer: CalendarAnswer::Accepted,
            private: false,
        }
    }

    fn told(name: &str) -> AgendaEvent {
        AgendaEvent::Details(Box::new(details(name)))
    }

    fn open(name: &str) -> Effect {
        Effect::Send(AgendaCommand::OpenDetails { event: id(name) })
    }

    fn close() -> Effect {
        Effect::Send(AgendaCommand::CloseDetails)
    }

    fn state(view: &DetailsView) -> (&'static str, String) {
        let face = view.face(&calendar(NOW));
        (face.state, face.title)
    }

    /// The agenda is on screen, and nothing is chosen.
    fn seen() -> DetailsView {
        let mut view = DetailsView::default();
        view.set_seen(true);
        assert_eq!(view.take_effects(), []);
        view
    }

    #[test]
    fn a_chosen_event_is_shown() {
        let mut view = seen();
        let day = calendar(NOW).today().expect("today");
        assert!(view.apply(AgendaEvent::Agenda(Agenda {
            known: Known::Current,
            troubles: Vec::new(),
            days: vec![AgendaDay {
                day,
                ahead: 0,
                all_day: Vec::new(),
                timed: Vec::new(),
            }],
            begun: 0,
            meetings_today: 0,
            upcoming: None,
        })));
        assert_eq!(state(&view).0, "none");
        view.choose(Some(id("Stand-up")));
        assert_eq!(view.take_effects(), [open("Stand-up")]);
        assert!(view.apply(told("Stand-up")));
        assert_eq!(view.take_effects(), [Effect::Replaced]);
        let face = view.face(&calendar(NOW));
        assert_eq!(face.state, "event");
        assert_eq!(face.when_text, "Today, 10:12–10:27 · in 12 min");
        assert_eq!(face.place_text, "Online, Microsoft Teams");
        assert_eq!(face.repeats_text, "Repeats");
        assert_eq!(face.people_text, "Mara Lindqvist invited 1 person");
        assert_eq!(face.people.len(), 2);
        assert_eq!(face.preview, "Short round.");
        assert!(face.online && face.joinable && face.can_open_in_browser);
        // A minute later: the same event, so it does not start at its top again.
        let mut later = details("Stand-up");
        later.countdown = Some(Countdown::StartsIn(11));
        assert!(view.apply(AgendaEvent::Details(Box::new(later))));
        assert_eq!(view.take_effects(), []);
        assert_eq!(
            view.face(&calendar(NOW)).when_text,
            "Today, 10:12–10:27 · in 11 min"
        );
    }

    #[test]
    fn late_answers_are_dropped() {
        let mut view = seen();
        view.choose(Some(id("first")));
        view.apply(told("first"));
        view.take_effects();
        view.choose(Some(id("second")));
        view.choose(Some(id("third")));
        assert_eq!(view.take_effects(), [open("second"), open("third")]);
        assert_eq!(state(&view).1, "first", "it stays until there is another");
        assert!(!view.apply(told("second")));
        assert!(!view.apply(AgendaEvent::DetailsGone {
            event: id("second")
        }));
        assert_eq!(state(&view).1, "first");
        assert!(view.apply(told("third")));
        assert_eq!(state(&view).1, "third");
        view.take_effects();
        // Nothing is chosen any more.
        view.choose(None);
        assert_eq!(view.take_effects(), [close()]);
        assert_eq!(state(&view).0, "none");
        assert!(!view.apply(told("third")));
        assert!(!view.apply(AgendaEvent::Now(Timestamp::from_unix_millis(NOW))));
    }

    #[test]
    fn an_event_that_is_gone_says_so() {
        let mut view = seen();
        view.choose(Some(id("Stand-up")));
        view.apply(told("Stand-up"));
        view.take_effects();
        let gone = || AgendaEvent::DetailsGone {
            event: id("Stand-up"),
        };
        assert!(view.apply(gone()));
        assert_eq!(state(&view), ("gone", String::new()));
        assert_eq!(
            view.take_effects(),
            [Effect::Announce(
                "This meeting isn't in your calendar any more."
            )]
        );
        assert!(!view.apply(gone()), "said once");
        // What was there cannot be used any more.
        view.join(ParentWindow::none());
        view.copy_link();
        view.open_in_browser(ParentWindow::none());
        assert_eq!(view.take_effects(), []);
        // It is chosen again (from the card): asked for again.
        view.choose(Some(id("Stand-up")));
        assert_eq!(view.take_effects(), [open("Stand-up")]);
        assert_eq!(state(&view).0, "none");
        // And gone, then nothing chosen: an empty pane.
        view.apply(gone());
        view.choose(None);
        assert_eq!(state(&view).0, "none");
    }

    #[test]
    fn nothing_is_kept_up_to_date_while_nobody_looks() {
        let mut view = DetailsView::default();
        // The card chose it before the agenda is on screen.
        view.choose(Some(id("Stand-up")));
        assert_eq!(view.take_effects(), [close()]);
        view.set_seen(true);
        assert_eq!(view.take_effects(), [open("Stand-up")]);
        view.apply(told("Stand-up"));
        view.take_effects();
        view.set_seen(false);
        assert_eq!(view.take_effects(), [close()]);
        view.set_seen(false);
        assert_eq!(view.take_effects(), []);
        view.set_seen(true);
        assert_eq!(view.take_effects(), [open("Stand-up")]);
        // The same event: where it was scrolled to stays.
        view.apply(told("Stand-up"));
        assert_eq!(view.take_effects(), []);
    }

    #[test]
    fn a_mail_goes_to_everyone_but_the_user() {
        let mut view = seen();
        view.mail_everyone();
        assert_eq!(view.take_effects(), [], "nothing is shown");
        view.choose(Some(id("Stand-up")));
        let with = |people: &[(&str, &str, bool)]| {
            let mut meeting = details("Stand-up");
            meeting.people = people
                .iter()
                .map(|&(name, address, you)| Participant {
                    mailbox: who(name, address),
                    you,
                    optional: false,
                    answer: None,
                })
                .collect();
            AgendaEvent::Details(Box::new(meeting))
        };
        view.apply(with(&[
            ("Mara Lindqvist", "mara@example.com", false),
            ("Me", "me@example.com", true),
            ("Nobody's address", "", false),
            ("Tom Becker", "tom@example.com", false),
        ]));
        view.take_effects();
        assert!(view.face(&calendar(NOW)).can_mail_everyone);
        view.mail_everyone();
        let to =
            |name: &str, address: &str| Recipient::new(name, address.parse().expect("an address"));
        assert_eq!(
            view.take_effects(),
            [Effect::Write {
                account: id("Stand-up").account,
                to: vec![
                    to("Mara Lindqvist", "mara@example.com"),
                    to("Tom Becker", "tom@example.com"),
                ],
                subject: Subject::new("Stand-up"),
            }]
        );
        // Somebody's own entry, which nobody was invited to: no people are listed either.
        let mut alone = details("Stand-up");
        alone.people.truncate(1);
        view.apply(AgendaEvent::Details(Box::new(alone)));
        assert!(!view.face(&calendar(NOW)).can_mail_everyone);
        // Nobody else can be written to.
        view.apply(with(&[("Me", "me@example.com", true)]));
        assert!(!view.face(&calendar(NOW)).can_mail_everyone);
        view.mail_everyone();
        assert_eq!(view.take_effects(), []);
    }

    #[test]
    fn links_are_the_core_s_alone() {
        let mut view = seen();
        view.choose(Some(id("Stand-up")));
        view.apply(told("Stand-up"));
        view.take_effects();
        view.join(ParentWindow::none());
        view.copy_link();
        view.open_in_browser(ParentWindow::none());
        assert_eq!(
            view.take_effects(),
            [
                Effect::Send(AgendaCommand::Join {
                    event: id("Stand-up"),
                    window: ParentWindow::none(),
                }),
                Effect::Copy(LinkText("https://teams.example.com/join".to_owned())),
                Effect::Send(AgendaCommand::OpenInBrowser {
                    event: id("Stand-up"),
                    window: ParentWindow::none(),
                }),
            ]
        );
        // An appointment of the user's own: no link, nobody else.
        let mut own = details("Stand-up");
        own.join_link = None;
        own.in_browser = false;
        own.people.truncate(1);
        view.apply(AgendaEvent::Details(Box::new(own)));
        let face = view.face(&calendar(NOW));
        assert!(!face.joinable && !face.can_open_in_browser);
        assert_eq!((face.people_text.as_str(), face.people.len()), ("", 0));
        view.join(ParentWindow::none());
        view.copy_link();
        view.open_in_browser(ParentWindow::none());
        assert_eq!(view.take_effects(), []);
    }
}
