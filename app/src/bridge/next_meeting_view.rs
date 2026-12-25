//! What `NextMeeting` shows: the card under the folders (DESIGN §3.15, ARCHITECTURE §9.10), and the reminder that takes its place
//! (§3.28). Plain Rust, tested without Qt.

use my_mail_core::calendar::{CalendarCommand, Card, CardContent, CardMeeting, Key, Reminder};
use my_mail_core::{Day, ParentWindow, Timestamp};

use super::agenda_text as words;
use super::reminders_view as reminders;
use super::when::Calendar;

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
    /// The number of the reminder: another one is said anew. 0 without one.
    pub(crate) ring: i32,
}

/// The card.
#[derive(Debug, Default)]
pub(crate) struct CardView {
    card: Option<Card>,
    reminder: Option<Box<Reminder>>,
}

impl CardView {
    pub(crate) fn told(&mut self, card: Card) {
        self.card = Some(card);
    }

    /// A reminder takes the card's place, also where there is no card; `None` gives it back.
    pub(crate) fn told_reminder(&mut self, reminder: Option<Box<Reminder>>) {
        self.reminder = reminder;
    }

    pub(crate) fn face(&self, calendar: &Calendar) -> Face {
        if let Some(reminder) = &self.reminder {
            return reminder_face(reminder, calendar);
        }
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
                face.joinable = meeting.joins;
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

    /// The event the card is about, and the day it is shown on.
    pub(crate) fn event(&self, now: Timestamp, calendar: &Calendar) -> Option<(Key, Option<Day>)> {
        if let Some(reminder) = &self.reminder {
            let day = reminders::day_to_show(reminder.time, now, calendar);
            return Some((reminder.key.clone(), day));
        }
        match &self.card.as_ref()?.content {
            CardContent::Meeting(meeting)
            | CardContent::NothingToday {
                tomorrow: Some(meeting),
            } => Some((meeting.id.clone(), calendar.day_of(meeting.start.max(now)))),
            CardContent::AllDay { id, .. } => Some((id.clone(), calendar.day_of(now))),
            CardContent::Hidden
            | CardContent::NothingElseToday
            | CardContent::NothingToday { tomorrow: None } => None,
        }
    }

    /// Joins the meeting, where the card has "Join".
    pub(crate) fn join(&self, window: ParentWindow) -> Option<CalendarCommand> {
        if let Some(reminder) = &self.reminder {
            return reminder.joins.then(|| CalendarCommand::Join {
                key: reminder.key.clone(),
                window,
            });
        }
        match &self.card.as_ref()?.content {
            CardContent::Meeting(meeting) if meeting.joins => Some(CalendarCommand::Join {
                key: meeting.id.clone(),
                window,
            }),
            _ => None,
        }
    }
}

fn reminder_face(reminder: &Reminder, calendar: &Calendar) -> Face {
    let headline = reminders::headline(reminder, calendar);
    let title = words::title(&reminder.title, false);
    let detail = reminders::detail(reminder, calendar);
    Face {
        state: "reminder",
        spoken_name: words::spoken([headline.as_str(), title.as_str(), detail.as_str()]),
        headline,
        title,
        detail,
        joinable: reminder.joins,
        ring: i32::try_from(reminder.ring).unwrap_or(i32::MAX),
        ..Face::default()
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
    let place = words::room_or_online(&meeting.place.room, meeting.is_online);
    face.detail = if place.is_empty() {
        time
    } else {
        format!("{time} · {place}")
    };
}

#[cfg(test)]
mod tests {
    use my_mail_core::{AsOf, Countdown, MeetingService, Place};

    use super::*;
    use crate::bridge::reminders_view::tests::reminder;
    use crate::bridge::when::tests::{NOW, american, calendar};

    const MINUTE: i64 = 60_000;

    fn at(minutes: i64) -> Timestamp {
        Timestamp::from_unix_millis(NOW + minutes * MINUTE)
    }

    fn meeting(countdown: Countdown, online: bool) -> CardMeeting {
        CardMeeting {
            id: Key::Draft(1),
            title: "Weekly stand-up".to_owned(),
            start: at(12),
            end: at(27),
            countdown,
            place: Place {
                room: if online { "" } else { "Room 4" }.to_owned(),
                online: online.then_some(MeetingService::Teams),
            },
            is_online: online,
            joins: online,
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
        assert_eq!(CardView::default().event(at(0), &calendar(NOW)), None);
        let hidden = card(CardContent::Hidden);
        assert_eq!(hidden.face(&calendar(NOW)).state, "hidden");
        assert_eq!(hidden.event(at(0), &calendar(NOW)), None);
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
            ring: 0,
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
    fn join_is_there_when_the_core_says_so() {
        let mut call = meeting(Countdown::StartsIn(15), true);
        let view = card(CardContent::Meeting(call.clone()));
        assert!(view.face(&calendar(NOW)).joinable);
        let join = CalendarCommand::Join {
            key: call.id.clone(),
            window: ParentWindow::none(),
        };
        assert_eq!(view.join(ParentWindow::none()), Some(join));
        call.joins = false;
        let view = card(CardContent::Meeting(call));
        assert!(!view.face(&calendar(NOW)).joinable);
        assert_eq!(view.join(ParentWindow::none()), None);
    }

    #[test]
    fn it_is_online_whichever_service_it_is() {
        let mut call = meeting(Countdown::StartsIn(15), true);
        call.place.online = None;
        assert_eq!(
            face(CardContent::Meeting(call)).detail,
            "10:12–10:27 · Online"
        );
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
        let today = calendar(NOW).day_of(at(0));
        let event = card(all_day(0)).event(at(0), &calendar(NOW));
        assert_eq!(event, Some((Key::Draft(1), today)));
        let shown = face(CardContent::NothingElseToday);
        assert_eq!(
            (shown.state, shown.headline.as_str()),
            ("line", "Nothing else today")
        );
        assert_eq!(
            card(CardContent::NothingElseToday).event(at(0), &calendar(NOW)),
            None
        );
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
        let day = calendar(NOW).day_of(tomorrow.start);
        assert_eq!(view.event(at(0), &calendar(NOW)), Some((tomorrow.id, day)));
        assert_eq!(view.join(ParentWindow::none()), None);
    }

    #[test]
    fn a_reminder_takes_its_place() {
        // The card is turned off; what the user asked to be reminded of comes all the same.
        let mut view = card(CardContent::Hidden);
        view.told_reminder(Some(Box::new(reminder())));
        let expected = Face {
            state: "reminder",
            headline: "Starts in 15 min".to_owned(),
            title: "Weekly stand-up".to_owned(),
            detail: "10:15–10:30 · Online".to_owned(),
            joinable: true,
            overlap: String::new(),
            age_text: String::new(),
            spoken_name: "Starts in 15 min, Weekly stand-up, 10:15–10:30, Online".to_owned(),
            ring: 1,
        };
        assert_eq!(view.face(&calendar(NOW)), expected);
        let today = calendar(NOW).day_of(at(0));
        let event = view.event(at(0), &calendar(NOW));
        assert_eq!(event, Some((Key::Draft(3), today)));
        let join = CalendarCommand::Join {
            key: Key::Draft(3),
            window: ParentWindow::none(),
        };
        assert_eq!(view.join(ParentWindow::none()), Some(join));
        view.told_reminder(None);
        assert_eq!(view.face(&calendar(NOW)).state, "hidden");
        assert_eq!(view.event(at(0), &calendar(NOW)), None);
    }

    #[test]
    fn a_reminder_over_a_meeting_is_all_there_is() {
        let mut view = card(CardContent::Meeting(meeting(Countdown::StartsIn(12), true)));
        let mut quiet = reminder();
        quiet.joins = false;
        quiet.title = String::new();
        quiet.ring = u64::MAX;
        view.told_reminder(Some(Box::new(quiet)));
        let shown = view.face(&calendar(NOW));
        assert_eq!((shown.title.as_str(), shown.ring), ("(No title)", i32::MAX));
        // Not the meeting's under it either.
        assert!(!shown.joinable);
        assert_eq!(view.join(ParentWindow::none()), None);
        view.told_reminder(None);
        let shown = view.face(&calendar(NOW));
        assert_eq!((shown.state, shown.ring), ("meeting", 0));
        assert!(view.join(ParentWindow::none()).is_some());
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
