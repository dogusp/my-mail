//! What `NextMeeting` shows: the card under the folders (DESIGN §3.15, ARCHITECTURE §9.10). Plain Rust,
//! tested without Qt.

use my_mail_core::{
    AgendaCommand, Card, CardContent, CardMeeting, Countdown, EventKey, ParentWindow,
};

use super::agenda_text as words;
use super::when::Calendar;

/// "Join" is there from this many minutes before the start, as in the agenda (`AgendaRow::join`).
const JOIN_BEFORE: u8 = 15;

/// The properties.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) state: &'static str,
    pub(crate) headline: String,
    pub(crate) title: String,
    pub(crate) detail: String,
    pub(crate) joinable: bool,
    pub(crate) overlap: String,
    pub(crate) age_text: String,
    pub(crate) spoken_name: String,
}

/// The card.
#[derive(Debug, Default)]
pub(crate) struct CardView {
    card: Option<Card>,
}

impl CardView {
    pub(crate) fn told(&mut self, card: Card) {
        self.card = Some(card);
    }

    pub(crate) fn face(&self, calendar: &Calendar) -> Face {
        let mut face = Face {
            state: "hidden",
            ..Face::default()
        };
        let Some(card) = &self.card else {
            return face;
        };
        match &card.content {
            CardContent::Hidden => return face,
            CardContent::Meeting(meeting) => {
                let span = (meeting.start, meeting.end);
                show(&mut face, meeting, "", calendar);
                face.headline = words::headline(meeting.countdown, span, calendar);
                face.joinable = can_join(meeting);
                if let Some(other) = &meeting.overlaps {
                    let other = if other.is_empty() {
                        "Another meeting"
                    } else {
                        other
                    };
                    face.overlap = format!("{other} overlaps");
                }
            }
            CardContent::AllDay { title, more, .. } => {
                face.state = "line";
                face.headline = format!("All day · {}", words::title(title, false));
                if *more > 0 {
                    face.headline = format!("{} and {more} more", face.headline);
                }
            }
            CardContent::NothingElseToday => {
                face.state = "line";
                "Nothing else today".clone_into(&mut face.headline);
            }
            CardContent::NothingToday { tomorrow } => {
                face.state = "line";
                if let Some(meeting) = tomorrow {
                    show(&mut face, meeting, "Tomorrow", calendar);
                }
                "Nothing today".clone_into(&mut face.headline);
            }
        }
        if let Some(as_of) = card.as_of {
            face.age_text = words::age(as_of, calendar);
        }
        face.spoken_name = words::spoken([
            face.headline.as_str(),
            face.title.as_str(),
            face.detail.as_str(),
            face.overlap.as_str(),
            face.age_text.as_str(),
        ]);
        face
    }

    /// The event the card is about.
    pub(crate) fn event(&self) -> Option<&EventKey> {
        match &self.card.as_ref()?.content {
            CardContent::Meeting(meeting)
            | CardContent::NothingToday {
                tomorrow: Some(meeting),
            } => Some(&meeting.id),
            CardContent::AllDay { id, .. } => Some(id),
            CardContent::Hidden
            | CardContent::NothingElseToday
            | CardContent::NothingToday { tomorrow: None } => None,
        }
    }

    /// Joins the meeting, where the card has "Join".
    pub(crate) fn join(&self, window: ParentWindow) -> Option<AgendaCommand> {
        match &self.card.as_ref()?.content {
            CardContent::Meeting(meeting) if can_join(meeting) => Some(AgendaCommand::Join {
                event: meeting.id.clone(),
                window,
            }),
            _ => None,
        }
    }
}

/// The title, and the line under it: "10:00–10:15 · Online", "Tomorrow 09:30 · Online".
fn show(face: &mut Face, meeting: &CardMeeting, day: &str, calendar: &Calendar) {
    face.state = "meeting";
    face.title = words::title(&meeting.title, false);
    let time = if day.is_empty() {
        words::span(meeting.start, meeting.end, calendar)
    } else {
        format!("{day} {}", calendar.time_of_day(meeting.start))
    };
    let place = words::place(&meeting.place);
    face.detail = if place.is_empty() {
        time
    } else {
        format!("{time} · {place}")
    };
}

/// The agenda's rule, read from the core's countdown.
fn can_join(meeting: &CardMeeting) -> bool {
    meeting.place.online.is_some()
        && match meeting.countdown {
            Countdown::StartsIn(minutes) => minutes <= JOIN_BEFORE,
            Countdown::EndsIn(_) | Countdown::EndsAt => true,
            Countdown::StartsAt | Countdown::Over => false,
        }
}

#[cfg(test)]
mod tests {
    use my_mail_core::{AccountId, AsOf, MeetingService, Place, Timestamp};

    use super::*;
    use crate::bridge::when::tests::{NOW, american, calendar};

    const MINUTE: i64 = 60_000;

    fn at(minutes: i64) -> Timestamp {
        Timestamp::from_unix_millis(NOW + minutes * MINUTE)
    }

    fn meeting(countdown: Countdown, online: bool) -> CardMeeting {
        CardMeeting {
            id: EventKey {
                account: AccountId::random(),
                event: "stand-up".parse().expect("an id"),
            },
            title: "Weekly stand-up".to_owned(),
            start: at(12),
            end: at(27),
            countdown,
            place: Place {
                room: if online { "" } else { "Room 4" }.to_owned(),
                online: online.then_some(MeetingService::Teams),
            },
            overlaps: None,
        }
    }

    fn card(content: CardContent) -> CardView {
        let mut view = CardView::default();
        view.told(Card {
            content,
            as_of: None,
        });
        view
    }

    fn face(content: CardContent) -> Face {
        card(content).face(&calendar(NOW))
    }

    #[test]
    fn nothing_is_known_at_first() {
        assert_eq!(CardView::default().face(&calendar(NOW)).state, "hidden");
        assert_eq!(CardView::default().event(), None);
        let hidden = card(CardContent::Hidden);
        assert_eq!(hidden.face(&calendar(NOW)).state, "hidden");
        assert_eq!(hidden.event(), None);
        assert_eq!(hidden.join(ParentWindow::none()), None);
    }

    #[test]
    fn a_meeting() {
        let shown = face(CardContent::Meeting(meeting(Countdown::StartsIn(12), true)));
        let expected = Face {
            state: "meeting",
            headline: "Next · in 12 min".to_owned(),
            title: "Weekly stand-up".to_owned(),
            detail: "10:12–10:27 · Online".to_owned(),
            joinable: true,
            overlap: String::new(),
            age_text: String::new(),
            spoken_name: "Next, in 12 min, Weekly stand-up, 10:12–10:27, Online".to_owned(),
        };
        assert_eq!(shown, expected);
        let mut nowhere = meeting(Countdown::StartsAt, false);
        nowhere.place = Place::default();
        nowhere.title = String::new();
        nowhere.overlaps = Some("Supplier call".to_owned());
        let shown = face(CardContent::Meeting(nowhere.clone()));
        assert_eq!(shown.title, "(No title)");
        assert_eq!(shown.detail, "10:12–10:27");
        assert_eq!(shown.overlap, "Supplier call overlaps");
        nowhere.overlaps = Some(String::new());
        let shown = face(CardContent::Meeting(nowhere));
        assert_eq!(shown.overlap, "Another meeting overlaps");
    }

    #[test]
    fn join_is_there_when_it_is_in_the_agenda() {
        for (countdown, there) in [
            (Countdown::StartsAt, false),
            (Countdown::StartsIn(16), false),
            (Countdown::StartsIn(15), true),
            (Countdown::EndsIn(1), true),
            (Countdown::EndsAt, true),
            (Countdown::Over, false),
        ] {
            let online = meeting(countdown, true);
            let id = online.id.clone();
            let view = card(CardContent::Meeting(online));
            assert_eq!(view.face(&calendar(NOW)).joinable, there, "{countdown:?}");
            let join = AgendaCommand::Join {
                event: id,
                window: ParentWindow::none(),
            };
            assert_eq!(view.join(ParentWindow::none()), there.then_some(join));
            let room = card(CardContent::Meeting(meeting(countdown, false)));
            assert!(!room.face(&calendar(NOW)).joinable);
            assert_eq!(room.join(ParentWindow::none()), None);
        }
    }

    #[test]
    fn days_without_a_meeting_to_come() {
        let all_day = |more| {
            let id = meeting(Countdown::Over, true).id;
            CardContent::AllDay {
                id,
                title: "Release week 2.4".to_owned(),
                more,
            }
        };
        let shown = face(all_day(0));
        assert_eq!(
            (shown.state, shown.headline.as_str()),
            ("line", "All day · Release week 2.4")
        );
        assert_eq!(
            face(all_day(2)).headline,
            "All day · Release week 2.4 and 2 more"
        );
        assert!(card(all_day(0)).event().is_some());
        let shown = face(CardContent::NothingElseToday);
        assert_eq!(
            (shown.state, shown.headline.as_str()),
            ("line", "Nothing else today")
        );
        assert_eq!(card(CardContent::NothingElseToday).event(), None);
        let shown = face(CardContent::NothingToday { tomorrow: None });
        assert_eq!(
            (shown.state, shown.headline.as_str()),
            ("line", "Nothing today")
        );
        let tomorrow = meeting(Countdown::StartsAt, true);
        let view = card(CardContent::NothingToday {
            tomorrow: Some(tomorrow.clone()),
        });
        let shown = view.face(&american(NOW));
        assert_eq!(shown.state, "meeting");
        assert_eq!(shown.headline, "Nothing today");
        assert_eq!(shown.detail, "Tomorrow 10:12 AM · Online");
        assert!(!shown.joinable);
        assert_eq!(view.event(), Some(&tomorrow.id));
        assert_eq!(view.join(ParentWindow::none()), None);
    }

    #[test]
    fn it_says_how_old_it_is() {
        let mut view = CardView::default();
        view.told(Card {
            content: CardContent::NothingElseToday,
            as_of: Some(AsOf {
                read_at: at(-90),
                offline: true,
            }),
        });
        let shown = view.face(&calendar(NOW));
        assert_eq!(shown.age_text, "As of 08:30, you're offline");
        assert_eq!(
            shown.spoken_name,
            "Nothing else today, As of 08:30, you're offline"
        );
    }
}
