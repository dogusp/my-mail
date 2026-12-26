//! The forms: what is written is never lost, only what differs is sent, and nobody else's change is overwritten unasked.

use my_mail_model::{
    AttendeeKind, EmailAddress, EventField, EventTime, Invitee, Kept, OccurrenceTime, Privacy,
    RepeatEnd, RepeatOn, RepeatRule, TellingChoice, Weekday,
};

use super::acting::*;
use super::*;
use crate::calendar::{
    Agreed, Cannot, Edits, FormAct, FormEnd, FormProblem, FormValue, Keeping, Looked, Question,
    ShownForm, ShownWords, Which, WordsStand, WrittenEvent,
};

/// What a form comes to when it is sent.
#[derive(Debug, PartialEq)]
pub(super) enum Sent {
    /// As this step.
    As(i64),
    Asks(Question),
    Cannot(Cannot),
    Nothing,
}

impl Bench {
    pub(super) fn fills(&self, form: u64, act: FormAct) {
        self.send(CalendarCommand::Form { form, act });
    }

    pub(super) fn sets(&self, form: u64, value: FormValue) {
        self.fills(form, FormAct::Set(value));
    }

    pub(super) async fn form(
        &mut self,
        form: u64,
        wanted: impl Fn(&ShownForm) -> bool,
    ) -> ShownForm {
        let mut last = None;
        let found = tokio::time::timeout(PATIENCE, async {
            loop {
                match self.event().await {
                    CalendarEvent::Form { form: of, shown } if of == form => {
                        if wanted(&shown) {
                            return *shown;
                        }
                        last = Some(shown);
                    }
                    CalendarEvent::FormEnded { form: of, end } if of == form => {
                        panic!("it ended: {end:?}")
                    }
                    _ => {}
                }
            }
        });
        let found = found.await;
        found.unwrap_or_else(|_| panic!("the last one was {last:?}"))
    }

    async fn words(&mut self, form: u64) -> ShownWords {
        loop {
            if let CalendarEvent::FormWords { form: of, words } = self.event().await
                && of == form
            {
                return words;
            }
        }
    }

    pub(super) async fn ends(&mut self, form: u64) -> FormEnd {
        loop {
            if let CalendarEvent::FormEnded { form: of, end } = self.event().await
                && of == form
            {
                return end;
            }
        }
    }

    async fn written(&mut self, wanted: impl Fn(&[WrittenEvent]) -> bool) -> Vec<WrittenEvent> {
        loop {
            if let CalendarEvent::Written(all) = self.event().await
                && wanted(&all)
            {
                return all;
            }
        }
    }

    pub(super) async fn sends(&mut self, form: u64, agreed: Agreed) -> Sent {
        self.request += 1;
        let request = self.request;
        self.fills(form, FormAct::Send { request, agreed });
        let sent = loop {
            let (of, sent) = match self.event().await {
                CalendarEvent::Done { request, step, .. } => (request, Sent::As(step)),
                CalendarEvent::Asks {
                    request, question, ..
                } => (request, Sent::Asks(*question)),
                CalendarEvent::CannotBeDone { request, why } => (request, Sent::Cannot(why)),
                CalendarEvent::NothingToDo { request } => (request, Sent::Nothing),
                _ => continue,
            };
            assert_eq!(of, request);
            break sent;
        };
        if let Sent::As(step) = &sent {
            assert_eq!(self.ends(form).await, FormEnd::Sent { step: *step });
        }
        sent
    }

    /// Opens a form for a new event at two o'clock today.
    pub(super) fn opens_new(&self, form: u64) {
        let act = FormAct::New {
            calendar: None,
            time: OccurrenceTime::Timed(local("2026-12-22T14:00"), local("2026-12-22T15:00")),
            title: String::new(),
        };
        self.fills(form, act);
    }

    /// A calendar on the screen, and a form over the event with this title.
    pub(super) async fn opens(&mut self, form: u64, title: &str) -> (Key, ShownForm) {
        self.show(View::Day, Goal::Today);
        let view = self
            .view(|view| view.known == Known::Current && names(view).contains(&title))
            .await;
        let key = key(&view, title);
        self.fills(form, FormAct::Edit { key: key.clone() });
        let shown = self.form(form, |_| true).await;
        (key, shown)
    }

    pub(super) async fn drafts(&self) -> usize {
        self.store.event_drafts().await.unwrap().len()
    }
}

pub(super) fn title(text: &str) -> FormValue {
    FormValue::Title(text.to_owned())
}

pub(super) fn place(text: &str) -> FormValue {
    FormValue::Place(text.to_owned())
}

fn problem(problem: FormProblem) -> Sent {
    Sent::Cannot(Cannot::Unfinished(problem))
}

pub(super) fn sam() -> Invitee {
    Invitee {
        address: "sam@example.org".parse().unwrap(),
        name: "Sam".to_owned(),
        kind: AttendeeKind::Required,
    }
}

/// The same event with something else about it.
fn stand_up(lines: &str) -> String {
    event(
        "stand-up",
        &format!("DTSTART:20261222T083000Z\r\nDTEND:20261222T090000Z\r\n{lines}"),
    )
}

/// The form of an event that is saved names the calendars it can be moved to, and follows it there. While it is on its way it stays on it.
#[tokio::test]
async fn a_form_follows_its_event_to_another_calendar() {
    let fake = dav().await;
    fake.add_collection(Kind::Calendars, "home", "Home");
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    let (key, _) = bench.opens(1, "stand-up").await;
    bench.settle().await;
    // One that opens now has everything that is known.
    bench.fills(1, FormAct::Close);
    bench.ends(1).await;
    bench.fills(2, FormAct::Edit { key: key.clone() });
    let shown = bench.form(2, |shown| shown.calendars.len() == 2).await;
    let from = shown.calendar;
    let other = shown.calendars.iter().find(|one| Some(one.id) != from);
    let to = other.unwrap().id;
    // The calendar of an event that is saved is nothing that stands in its form.
    bench.sets(2, FormValue::Calendar(to));
    let shown = bench.form(2, |_| true).await;
    assert_eq!((shown.calendar, shown.is_changed), (from, false));

    // `does` takes in what the form says meanwhile, so it is asked again after it.
    bench.does(&Act::Move { key, to }, Agreed::default()).await;
    bench.sets(2, title("Offsite"));
    let shown = bench
        .form(2, |shown| {
            shown.calendar == Some(to) && shown.is_moving && shown.is_changed
        })
        .await;
    assert!(shown.key.is_some() && shown.elsewhere.is_none());
    assert_eq!(shown.calendars.len(), 1);
    bench.waits_out();
    holds(&fake, "home", 1).await;
    let shown = bench.form(2, |shown| shown.calendars.len() == 2).await;
    assert!(!shown.is_moving);
    assert_eq!((shown.calendar, shown.edits), (Some(to), Edits::All));
    assert_eq!(shown.says.title, "Offsite");
    bench.stop().await;
}

/// Somebody else's meeting stays where it came to, unless its server moves files as they are, and then inside the account alone.
#[tokio::test]
async fn a_form_of_somebody_elses_meeting_names_calendars_of_its_account_alone() {
    let (first, second) = (dav().await, FakeDav::start(Manner::default()).await);
    first.remove("work", "stand-up.ics");
    first.add_collection(Kind::Calendars, "home", "Home");
    first.put(
        "work",
        "stand-up.ics",
        stand_up(
            "ORGANIZER:mailto:mara@example.org\r\nATTENDEE:mailto:mara@example.org\r\n\
             ATTENDEE;PARTSTAT=ACCEPTED:mailto:me1@example.com",
        ),
    );
    let places = vec![at_dav(&first).await, at_dav(&second).await];
    let mut bench = Bench::new(places).await;
    let (key, _) = bench.opens(1, "stand-up").await;
    bench.settle().await;
    bench.fills(1, FormAct::Close);
    bench.ends(1).await;
    bench.fills(2, FormAct::Edit { key });
    let shown = bench.form(2, |shown| shown.calendars.len() == 2).await;
    assert_eq!(bench.store.calendars().await.unwrap().len(), 3);
    let account = bench.account(0);
    assert!(shown.calendars.iter().all(|one| one.account == account));
    assert_eq!(shown.edits, Edits::OwnPart);
    bench.stop().await;
}

#[tokio::test]
async fn a_new_event_is_written_kept_sent_and_brought_back() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&["stand-up"]).await;
    bench.opens_new(1);
    let shown = bench.form(1, |_| true).await;
    assert!(shown.key.is_none() && !shown.is_change && !shown.is_changed && !shown.sends);
    assert!(shown.calendar.is_some() && shown.calendars.len() == 1);
    assert_eq!(shown.edits, Edits::All);
    assert_eq!((shown.words, shown.problems.len()), (WordsStand::Whole, 0));
    assert_eq!(bench.words(1).await, ShownWords::Whole(String::new()));
    // Once the server was asked it is known what the calendar has.
    let shown = bench.form(1, |shown| shown.offers.is_known).await;
    assert!(!shown.offers.rich_text && shown.offers.online.is_none());

    bench.sets(1, title("Lunch"));
    bench.sets(1, FormValue::Words("<p>Bring <b>cake</b></p>".to_owned()));
    // It is on the disk a moment later, without a word of the user's.
    let written = bench.written(|all| !all.is_empty()).await;
    assert_eq!(written[0].title, "Lunch");
    assert!(!written[0].is_change && written[0].key.is_none());
    let said = format!("{written:?} {:?}", bench.store.event_drafts().await);
    assert!(!said.contains("Lunch") && !said.contains("cake"), "{said}");
    // Whoever comes later hears of it too.
    bench.settle().await;
    bench.send(CalendarCommand::TellAfter);
    assert_eq!(bench.written(|_| true).await[0].id, written[0].id);

    bench.sets(1, place("Room 2"));
    bench.fills(1, FormAct::Close);
    let end = bench.ends(1).await;
    assert_eq!(
        end,
        FormEnd::Kept {
            draft: written[0].id
        }
    );
    assert_eq!(fake.names("work").len(), 1, "nothing is sent by itself");

    let draft = written[0].id;
    bench.fills(2, FormAct::Resume { draft });
    let shown = bench.form(2, |_| true).await;
    assert!(shown.written_at.is_some() && shown.is_changed);
    assert_eq!(
        (shown.says.title.as_str(), shown.says.place.as_str()),
        ("Lunch", "Room 2")
    );
    let ShownWords::Whole(words) = bench.words(2).await else {
        panic!("they are the user's")
    };
    assert!(words.contains("cake"), "{words}");
    let Sent::As(step) = bench.sends(2, Agreed::default()).await else {
        panic!("nothing has to be asked")
    };
    bench.has(&["stand-up", "Lunch"]).await;
    assert_eq!(bench.drafts().await, 0);

    // Undo brings all of it back, under its number.
    assert!(bench.undoes(step).await);
    loop {
        if let CalendarEvent::CameBack {
            step: of,
            draft: back,
        } = bench.event().await
        {
            assert_eq!((of, back), (step, draft));
            break;
        }
    }
    bench.fills(3, FormAct::Resume { draft });
    assert_eq!(bench.form(3, |_| true).await.says, shown.says);
    assert!(matches!(
        bench.sends(3, Agreed::default()).await,
        Sent::As(_)
    ));
    bench.waits_out();
    holds(&fake, "work", 2).await;
    let name = fake.names("work");
    let name = name.iter().find(|name| *name != "stand-up.ics").unwrap();
    let text = fake.text("work", name).unwrap();
    for wanted in [
        "SUMMARY:Lunch",
        "LOCATION:Room 2",
        "DESCRIPTION:Bring cake",
        "TZID=Europe/Berlin:20261222T140000",
    ] {
        assert!(text.contains(wanted), "{wanted}: {text}");
    }
    assert_eq!(bench.drafts().await, 0);
    bench.stop().await;
}

#[tokio::test]
async fn what_nobody_wrote_anything_in_leaves_nothing_and_what_was_thrown_away_comes_back() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&["stand-up"]).await;
    bench.opens_new(1);
    bench.fills(1, FormAct::Close);
    assert_eq!(bench.ends(1).await, FormEnd::Unchanged);

    bench.opens_new(2);
    bench.sets(2, title("Lunch"));
    bench
        .form(2, |shown| matches!(shown.keeping, Keeping::Kept(_)))
        .await;
    // Written back to what it was: there is nothing to keep.
    bench.sets(2, title(""));
    bench.fills(2, FormAct::Close);
    assert_eq!(bench.ends(2).await, FormEnd::Unchanged);
    assert_eq!(bench.drafts().await, 0);

    bench.opens_new(3);
    bench.sets(3, title("Lunch"));
    bench.fills(3, FormAct::Discard);
    assert_eq!(bench.ends(3).await, FormEnd::Discarded);
    assert_eq!(bench.drafts().await, 0);
    bench.fills(4, FormAct::BringBack);
    assert_eq!(bench.form(4, |_| true).await.says.title, "Lunch");
    assert_eq!(bench.drafts().await, 1);
    bench.fills(5, FormAct::BringBack);
    assert_eq!(bench.ends(5).await, FormEnd::Cannot(Cannot::Gone));
    bench.fills(6, FormAct::Resume { draft: 999 });
    assert_eq!(bench.ends(6).await, FormEnd::Cannot(Cannot::Gone));
    // One that is not open is not there: nothing happens.
    bench.sets(9, title("x"));
    bench.stop().await;
}

#[tokio::test]
async fn what_is_written_is_on_the_disk_when_my_mail_ends() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.opens_new(1);
    bench.form(1, |_| true).await;
    bench.sets(1, title("Lunch"));
    let store = bench.store.clone();
    bench.stop().await;
    let kept = store.event_drafts().await.unwrap();
    assert!(kept.len() == 1 && kept[0].fields.contains("Lunch"));
}

#[tokio::test]
async fn only_what_differs_is_sent() {
    let fake = dav().await;
    let lines = "LOCATION:Room 4\r\nDESCRIPTION:Bring the numbers.\r\nX-OWN:kept";
    fake.put("work", "stand-up.ics", stand_up(lines));
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    let (key, shown) = bench.opens(1, "stand-up").await;
    assert_eq!(shown.key, Some(key.clone()));
    assert_eq!(shown.says.place, "Room 4");
    let ShownWords::Whole(words) = bench.words(1).await else {
        panic!("they are in the file")
    };
    // The editor gives back what it was given: that is no change.
    bench.sets(1, FormValue::Words(words));
    assert_eq!(bench.sends(1, Agreed::default()).await, Sent::Nothing);
    assert_eq!(bench.ends(1).await, FormEnd::Unchanged);

    bench.fills(2, FormAct::Edit { key: key.clone() });
    bench.form(2, |_| true).await;
    // The same is not written twice at once.
    bench.fills(3, FormAct::Edit { key });
    assert_eq!(bench.ends(3).await, FormEnd::IsOpen { form: 2 });
    bench.sets(2, title("coffee"));
    assert!(matches!(
        bench.sends(2, Agreed::default()).await,
        Sent::As(_)
    ));
    bench.waits_out();
    text_has(&fake, "stand-up.ics", "SUMMARY:coffee").await;
    let text = fake.text("work", "stand-up.ics").unwrap();
    for kept in [
        "LOCATION:Room 4",
        "DESCRIPTION:Bring the numbers.",
        "X-OWN:kept",
    ] {
        assert!(text.contains(kept), "{kept}: {text}");
    }
    bench.stop().await;
}

/// Opens a form, writes a title and a place in it, and has somebody else change the place and the time.
async fn changed_by_both() -> (FakeDav, Bench) {
    let fake = dav().await;
    fake.put("work", "stand-up.ics", stand_up("LOCATION:Room 4"));
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.opens(1, "stand-up").await;
    bench.sets(1, title("coffee"));
    bench.sets(1, place("Room 9"));
    let theirs = "DTSTART:20261222T093000Z\r\nDTEND:20261222T100000Z\r\nLOCATION:Room 2";
    fake.put("work", "stand-up.ics", event("stand-up", theirs));
    bench.send(CalendarCommand::Refresh);
    let shown = bench.form(1, |shown| shown.elsewhere.is_some()).await;
    let elsewhere = shown.elsewhere.unwrap();
    assert_eq!(elsewhere.fields, [EventField::Place, EventField::Time]);
    assert_eq!(elsewhere.now.place, "Room 2");
    assert_eq!(shown.says.place, "Room 9", "nothing changes by itself");
    assert_eq!(shown.problems, [FormProblem::ChangedElsewhere]);
    let refused = bench.sends(1, Agreed::default()).await;
    assert_eq!(refused, problem(FormProblem::ChangedElsewhere));
    (fake, bench)
}

#[tokio::test]
async fn somebody_elses_change_is_taken_over_when_the_user_says_so() {
    let (fake, mut bench) = changed_by_both().await;
    bench.fills(1, FormAct::TakeTheirs);
    let shown = bench.form(1, |shown| shown.elsewhere.is_none()).await;
    assert_eq!(shown.says.place, "Room 2");
    assert_eq!(shown.says.title, "coffee", "that is still the user's");
    assert!(matches!(
        bench.sends(1, Agreed::default()).await,
        Sent::As(_)
    ));
    bench.waits_out();
    text_has(&fake, "stand-up.ics", "SUMMARY:coffee").await;
    let text = fake.text("work", "stand-up.ics").unwrap();
    assert!(text.contains("LOCATION:Room 2") && text.contains("T093000Z"));
    bench.stop().await;
}

#[tokio::test]
async fn what_stands_in_the_form_is_sent_when_the_user_keeps_it() {
    let (fake, mut bench) = changed_by_both().await;
    bench.fills(1, FormAct::KeepMine);
    let shown = bench.form(1, |shown| shown.elsewhere.is_none()).await;
    assert_eq!(shown.says.place, "Room 9");
    assert!(matches!(
        bench.sends(1, Agreed::default()).await,
        Sent::As(_)
    ));
    bench.waits_out();
    text_has(&fake, "stand-up.ics", "LOCATION:Room 9").await;
    // The time that was on the screen, too.
    let text = fake.text("work", "stand-up.ics").unwrap();
    assert!(text.contains("T083000Z"), "{text}");
    bench.stop().await;
}

/// Also when it was changed while the form lay on the disk.
#[tokio::test]
async fn what_was_written_before_meets_the_event_as_it_is_now() {
    let fake = dav().await;
    fake.put("work", "stand-up.ics", stand_up("LOCATION:Room 4"));
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    let (key, _) = bench.opens(1, "stand-up").await;
    bench.sets(1, title("coffee"));
    bench.fills(1, FormAct::Close);
    assert!(matches!(bench.ends(1).await, FormEnd::Kept { .. }));
    fake.put("work", "stand-up.ics", stand_up("LOCATION:Room 2"));
    bench.send(CalendarCommand::Refresh);
    bench
        .view(|view| view.rows.iter().any(|row| row.place.room == "Room 2"))
        .await;
    bench.fills(2, FormAct::Edit { key });
    let shown = bench.form(2, |_| true).await;
    assert!(shown.written_at.is_some());
    assert_eq!(shown.says.title, "coffee");
    assert_eq!(shown.elsewhere.unwrap().fields, [EventField::Place]);

    // Begun anew, it is as the event is.
    bench.fills(2, FormAct::StartOver);
    let shown = bench.form(2, |shown| !shown.is_changed).await;
    assert_eq!(
        (shown.says.title.as_str(), shown.says.place.as_str()),
        ("stand-up", "Room 2")
    );
    assert_eq!(bench.drafts().await, 0);
    bench.stop().await;
}

/// What the user does in the grid is not somebody else's doing.
#[tokio::test]
async fn a_form_follows_what_the_user_does_with_its_event_in_the_grid() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    let (key, _) = bench.opens(1, "stand-up").await;
    bench.sets(1, place("Room 9"));
    let step = bench.does(&later(key), Agreed::default()).await;
    let eleven = |shown: &ShownForm| matches!(&shown.says.time, EventTime::Timed { start, .. } if start.0.second_of_day() == 37_800);
    let shown = bench.form(1, eleven).await;
    assert!(shown.elsewhere.is_none() && shown.says.place == "Room 9");
    assert!(bench.undoes(step).await);
    let shown = bench.form(1, |shown| !eleven(shown)).await;
    assert!(shown.elsewhere.is_none() && shown.says.place == "Room 9");
    bench.stop().await;
}

#[tokio::test]
async fn an_event_that_is_gone_is_made_anew_only_when_the_user_says_so() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.opens(1, "stand-up").await;
    bench.sets(1, title("coffee"));
    fake.remove("work", "stand-up.ics");
    bench.send(CalendarCommand::Refresh);
    let gone = |shown: &ShownForm| shown.problems.contains(&FormProblem::Gone);
    let shown = bench.form(1, gone).await;
    assert!(shown.is_change);
    let refused = bench.sends(1, Agreed::default()).await;
    assert_eq!(refused, problem(FormProblem::Gone));
    // Also after it was closed and opened again.
    bench.fills(1, FormAct::Close);
    let FormEnd::Kept { draft } = bench.ends(1).await else {
        panic!("it is kept")
    };
    bench.fills(2, FormAct::Resume { draft });
    bench.form(2, gone).await;
    bench.fills(2, FormAct::AsNew);
    let shown = bench.form(2, |shown| !shown.is_change).await;
    assert_eq!(shown.problems, []);
    assert!(matches!(
        bench.sends(2, Agreed::default()).await,
        Sent::As(_)
    ));
    bench.waits_out();
    holds(&fake, "work", 1).await;
    bench.stop().await;
}

#[tokio::test]
async fn people_are_told_only_as_the_user_answers() {
    let fake = dav().await;
    // It never says whether it writes to people.
    fake.fail("OPTIONS", "", Fault::status(403), 1000);
    fake.put("work", "review.ics", meeting());
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    let (_, shown) = bench.opens(1, "review").await;
    assert!(shown.sends);
    assert_eq!(shown.says.people.len(), 3, "without the user");
    // Whoever is taken out hears of it, a room doesn't.
    let were_in: Vec<&str> = shown.were_in.iter().map(EmailAddress::as_str).collect();
    assert_eq!(were_in, ["mara@example.org", "sam@example.org"]);
    bench.sets(1, title("Design review"));
    let asked = bench.sends(1, Agreed::default()).await;
    assert_eq!(
        asked,
        Sent::Asks(Question::WhoTells {
            guests: 2,
            account: bench.account(0)
        })
    );
    // It is open and can be written on while the question stands.
    let shown = bench.form(1, |shown| !shown.is_held).await;
    assert_eq!(shown.says.title, "Design review");
    assert_eq!(fake.text("work", "review.ics"), Some(meeting()));
    let silently = Agreed {
        tells: Some((TellingChoice::Nobody, false)),
        ..Agreed::default()
    };
    assert!(matches!(bench.sends(1, silently).await, Sent::As(_)));
    bench.waits_out();
    text_has(&fake, "review.ics", "SUMMARY:Design review").await;

    // Somebody is invited to something new.
    bench.opens_new(2);
    let shown = bench.form(2, |_| true).await;
    assert!(!shown.sends && shown.were_in.is_empty());
    bench.sets(2, FormValue::People(vec![sam(), sam()]));
    let shown = bench.form(2, |shown| shown.sends).await;
    assert_eq!(shown.says.people.len(), 1, "nobody is invited twice");
    let asked = bench.sends(2, Agreed::default()).await;
    assert_eq!(
        asked,
        Sent::Asks(Question::WhoTells {
            guests: 1,
            account: bench.account(0)
        })
    );
    bench.stop().await;
}

#[tokio::test]
async fn of_somebody_elses_meeting_only_the_users_part_can_be_written() {
    let fake = dav().await;
    let theirs = event(
        "plan",
        "DTSTART:20261222T083000Z\r\nDTEND:20261222T093000Z\r\nORGANIZER:mailto:mara@example.org\r\n\
         ATTENDEE;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:me1@example.com",
    );
    fake.put("work", "plan.ics", theirs);
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    let (_, shown) = bench.opens(1, "plan").await;
    assert_eq!(shown.edits, Edits::OwnPart);
    assert!(!shown.sends);
    bench.words(1).await;
    bench.sets(1, title("mine"));
    // It is said once more how it is.
    assert_eq!(bench.form(1, |_| true).await.says.title, "plan");
    bench.sets(1, FormValue::Reminder(Some(30)));
    let shown = bench.form(1, |shown| shown.is_changed).await;
    assert_eq!(shown.says.reminder, Some(30));
    assert!(matches!(
        bench.sends(1, Agreed::default()).await,
        Sent::As(_)
    ));
    bench.waits_out();
    text_has(&fake, "plan.ics", "TRIGGER").await;
    bench.stop().await;
}

#[tokio::test]
async fn what_stops_it_and_what_only_warns() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&["stand-up"]).await;
    bench.opens_new(1);
    let shown = bench.form(1, |_| true).await;
    assert!(shown.overlaps.is_empty() && !shown.is_outside_work);
    let EventTime::Timed { start, end } = shown.says.time.clone() else {
        panic!("it has hours")
    };
    let backwards = EventTime::Timed {
        start: end,
        end: start.clone(),
    };
    bench.sets(1, FormValue::Time(backwards));
    let shown = bench.form(1, |shown| !shown.problems.is_empty()).await;
    assert_eq!(shown.problems, [FormProblem::EndBeforeStart]);
    let refused = bench.sends(1, Agreed::default()).await;
    assert_eq!(refused, problem(FormProblem::EndBeforeStart));

    // Over the stand-up, from half past seven on.
    let at = |hour, minute| {
        let time = my_mail_model::LocalTime::new(tuesday(), hour, minute, 0).unwrap();
        (time, start.1.clone())
    };
    let early = EventTime::Timed {
        start: at(7, 30),
        end: at(9, 45),
    };
    bench.sets(1, FormValue::Time(early));
    let shown = bench.form(1, |shown| shown.problems.is_empty()).await;
    assert!(shown.is_outside_work);
    assert_eq!(shown.overlaps.len(), 1);
    assert_eq!(shown.overlaps[0].title, "stand-up");

    // The server knows private events; a rule begins on one of its own days.
    bench.sets(1, FormValue::Privacy(Privacy::Private));
    let rule = RepeatRule {
        every: 1,
        on: RepeatOn::Weeks {
            days: [Weekday::Thursday].into_iter().collect(),
            starts: Weekday::Monday,
        },
        ends: RepeatEnd::After(4),
    };
    bench.sets(1, FormValue::Repeats(Some(rule)));
    let shown = bench.form(1, |shown| shown.says.repeats.is_some()).await;
    let EventTime::Timed { start, .. } = &shown.says.time else {
        panic!("it has hours")
    };
    assert_eq!(start.0.day(), tuesday().plus(2), "from Thursday on");
    assert!(shown.overlaps.is_empty(), "it is on another day now");
    bench.stop().await;
}

/// A text that is longer than anything that is kept stays in the editor, and nothing goes out without it.
#[tokio::test]
async fn a_text_that_is_too_long_to_keep_is_said_and_nothing_is_sent() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&["stand-up"]).await;
    bench.opens_new(1);
    assert_eq!(bench.words(1).await, ShownWords::Whole(String::new()));
    bench.sets(1, title("Lunch"));
    bench.sets(1, FormValue::Words("<p>Bring cake</p>".to_owned()));
    let endless = "<br />".repeat(my_mail_compose::MAX_EDITOR_TAGS + 1);
    bench.sets(1, FormValue::Words(endless));
    let shown = loop {
        match bench.event().await {
            CalendarEvent::Form { form: 1, shown } if !shown.problems.is_empty() => break shown,
            CalendarEvent::FormWords { form: 1, words } => panic!("it was replaced: {words:?}"),
            _ => {}
        }
    };
    assert_eq!(shown.problems, [FormProblem::WordsTooLong]);
    assert_eq!(shown.keeping, Keeping::Failed);
    let refused = bench.sends(1, Agreed::default()).await;
    assert_eq!(refused, problem(FormProblem::WordsTooLong));
    // Made shorter, it is as any other.
    bench.sets(1, FormValue::Words("<p>Bring cakes</p>".to_owned()));
    bench.form(1, |shown| shown.problems.is_empty()).await;
    let sent = bench.sends(1, Agreed::default()).await;
    assert!(matches!(sent, Sent::As(_)));
    bench.waits_out();
    holds(&fake, "work", 2).await;
    bench.stop().await;
}

/// A rule is chosen on one meeting of a series and is that of all of them.
#[tokio::test]
async fn the_rule_of_a_series_is_changed_from_one_of_its_meetings() {
    let fake = dav().await;
    fake.remove("work", "stand-up.ics");
    fake.put("work", "daily.ics", daily());
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    let (_, shown) = bench.opens(1, "daily").await;
    assert!(shown.says.repeats.is_some());
    let rule = RepeatRule {
        every: 1,
        on: RepeatOn::Weeks {
            days: [Weekday::Tuesday].into_iter().collect(),
            starts: Weekday::Monday,
        },
        ends: RepeatEnd::After(3),
    };
    bench.sets(1, FormValue::Repeats(Some(rule)));
    let asked = bench.sends(1, Agreed::default()).await;
    assert!(
        matches!(
            asked,
            Sent::Asks(Question::Which {
                one: false,
                later: true,
                ..
            })
        ),
        "{asked:?}"
    );
    assert!(matches!(
        bench.sends(1, only(Which::All)).await,
        Sent::As(_)
    ));
    bench.waits_out();
    // The first one was on a Monday.
    text_has(&fake, "daily.ics", "DTSTART:20261222T083000Z").await;
    text_has(&fake, "daily.ics", "FREQ=WEEKLY").await;
    bench.stop().await;
}

#[tokio::test]
async fn an_event_without_a_calendar_is_kept_until_it_gets_one() {
    let mut bench = Bench::new(vec![Where::Nowhere]).await;
    bench.opens_new(1);
    let shown = bench.form(1, |_| true).await;
    assert_eq!(shown.problems, [FormProblem::NoCalendar]);
    assert!(shown.calendar.is_none() && shown.calendars.is_empty());
    bench.sets(1, title("Lunch"));
    let refused = bench.sends(1, Agreed::default()).await;
    assert_eq!(refused, problem(FormProblem::NoCalendar));
    bench.fills(1, FormAct::Close);
    assert!(matches!(bench.ends(1).await, FormEnd::Kept { .. }));
    bench.stop().await;
}

/// The account it was for is removed while it is written.
#[tokio::test]
async fn what_is_written_outlives_its_account() {
    let (first, second) = (dav().await, dav().await);
    let places = vec![at_dav(&first).await, at_dav(&second).await];
    let mut bench = Bench::new(places).await;
    let (_, shown) = bench.opens(1, "stand-up").await;
    bench.sets(1, title("coffee"));
    bench
        .form(1, |shown| matches!(shown.keeping, Keeping::Kept(_)))
        .await;
    // Both accounts have such an event, and the one that is read first is written to.
    let its = |one: &&ListedCalendar| Some(one.id) == shown.calendar;
    let gone = shown.calendars.iter().find(its).unwrap().account;
    let all = bench.mailboxes.borrow().clone();
    let mut left = all.clone();
    left.retain(|(account, _)| *account != gone);
    bench.mailboxes.send_replace(left.clone());
    let is_gone = |shown: &ShownForm| shown.problems == [FormProblem::Gone];
    bench.form(1, is_gone).await;
    // Undo brings the account back, and all is as it was.
    let all = bench.mailboxes.send_replace(all);
    let shown = bench.form(1, |shown| !is_gone(shown)).await;
    assert!(shown.problems.is_empty() && shown.key.is_some());
    bench.mailboxes.send_replace(all);
    let shown = bench.form(1, is_gone).await;
    assert_eq!(shown.says.title, "coffee");
    // Now it goes for good, and takes its draft along.
    bench.store.remove_account(gone).await.unwrap();
    assert_eq!(bench.drafts().await, 0);
    bench.fills(1, FormAct::Close);
    assert!(matches!(bench.ends(1).await, FormEnd::Kept { .. }));
    let kept = bench.store.event_drafts().await.unwrap();
    assert!(kept.len() == 1 && kept[0].account == left[0].0 && kept[0].is_change);
    bench.stop().await;
}

/// Microsoft's lists say nothing of the words about an event: they are asked for when somebody looks at one.
#[tokio::test]
async fn words_that_no_list_says_are_read_for_the_form_and_for_the_look() {
    use wiremock::matchers::{method, path, path_regex};
    use wiremock::{Mock, ResponseTemplate};
    let server = wiremock::MockServer::start().await;
    let answers = |body: serde_json::Value| ResponseTemplate::new(200).set_body_json(body);
    let list = include_str!("../../../../../graph/tests/fixtures/calendar-list.json");
    let list = serde_json::from_str(list).unwrap();
    let whole = include_str!("../../../../../graph/tests/fixtures/calendar-event.json");
    let mut whole: serde_json::Value = serde_json::from_str(whole).unwrap();
    whole["start"]["dateTime"] = json!("2026-12-22T12:00:00.0000000");
    whole["end"]["dateTime"] = json!("2026-12-22T13:00:00.0000000");
    let mut listed = whole.clone();
    listed.as_object_mut().unwrap().remove("body");
    let page = json!({
        "value": [listed],
        "@odata.deltaLink": format!("{}/v1.0/me/calendarView/delta?$deltatoken=FAKE", server.uri()),
    });
    Mock::given(method("GET"))
        .and(path("/v1.0/me/calendars"))
        .respond_with(answers(list))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path_regex("calendarView"))
        .respond_with(answers(page))
        .mount(&server)
        .await;
    // The first time nobody can say it.
    Mock::given(method("GET"))
        .and(path_regex("events/AAkALgAAFAKEevent0101AAA"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path_regex("events/AAkALgAAFAKEevent0101AAA"))
        .respond_with(answers(whole))
        .mount(&server)
        .await;
    let base = url::Url::parse(&format!("{}/v1.0", server.uri())).unwrap();
    let graph = GraphConfig::default()
        .with_endpoint(GraphEndpoint::at(base).unwrap())
        .with_retry(RetryPolicy::new(0, Duration::ZERO, Duration::ZERO));
    let mut bench = Bench::with(vec![Where::Microsoft], |_| {}, graph).await;
    bench.show(View::Day, Goal::Today);
    let view = bench
        .view(|view| names(view).contains(&"Design review"))
        .await;
    let key = key(&view, "Design review");
    bench.fills(1, FormAct::Edit { key: key.clone() });
    let shown = bench
        .form(1, |shown| shown.words == WordsStand::CannotBeRead)
        .await;
    assert!(shown.offers.rich_text);
    // Everything else can be changed, and the words are left alone.
    bench.sets(1, FormValue::Words("<p>mine</p>".to_owned()));
    bench.sets(1, title("Review"));
    let shown = bench.form(1, |shown| shown.is_changed).await;
    assert_eq!(shown.words, WordsStand::CannotBeRead);
    bench.fills(1, FormAct::Close);
    bench.ends(1).await;

    // Opened again, it is asked for once more, and what came is no change of somebody else's.
    bench.fills(2, FormAct::Edit { key: key.clone() });
    let shown = bench
        .form(2, |shown| shown.words == WordsStand::Whole)
        .await;
    assert!(shown.elsewhere.is_none() && shown.says.title == "Review");
    let words = bench.words(2).await;
    assert!(matches!(&words, ShownWords::Whole(html) if html.contains("drawings")));
    bench.fills(2, FormAct::Discard);
    bench.ends(2).await;
    let look = CalendarCommand::LookAt {
        look: 1,
        key: Some(key),
    };
    bench.send(look);
    loop {
        if let CalendarEvent::Looked {
            looked: Looked::At(details),
            ..
        } = bench.event().await
            && details.words.is_some()
        {
            break;
        }
    }
    bench.stop().await;
}

/// Somebody calls off just the one meeting that is written to, and the others of the series stay.
#[tokio::test]
async fn one_meeting_that_was_called_off_is_made_anew_as_one() {
    let fake = dav().await;
    fake.remove("work", "stand-up.ics");
    fake.put("work", "daily.ics", daily());
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.opens(1, "daily").await;
    bench.sets(1, title("coffee"));
    let without = daily().replace("RRULE", "EXDATE:20261222T083000Z\r\nRRULE");
    fake.put("work", "daily.ics", without);
    bench.send(CalendarCommand::Refresh);
    bench
        .form(1, |shown| shown.problems.contains(&FormProblem::Gone))
        .await;
    let refused = bench.sends(1, only(Which::OnlyThis)).await;
    assert_eq!(refused, problem(FormProblem::Gone));
    bench.fills(1, FormAct::AsNew);
    let shown = bench.form(1, |shown| !shown.is_change).await;
    assert_eq!(shown.says.repeats, None, "nobody wants a second series");
    assert!(matches!(
        bench.sends(1, Agreed::default()).await,
        Sent::As(_)
    ));
    bench.waits_out();
    holds(&fake, "work", 2).await;
    let names = fake.names("work");
    let name = names.iter().find(|name| *name != "daily.ics").unwrap();
    let text = fake.text("work", name).unwrap();
    assert!(text.contains("coffee") && !text.contains("RRULE"), "{text}");
    bench.stop().await;
}

/// The series comes to its end before the meeting that is written to.
#[tokio::test]
async fn a_meeting_after_the_end_of_its_series_is_gone() {
    let fake = dav().await;
    fake.remove("work", "stand-up.ics");
    fake.put("work", "daily.ics", daily());
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Day(day(2026, 12, 23)));
    let key = key(&bench.has(&["daily"]).await, "daily");
    bench.fills(1, FormAct::Edit { key });
    bench.form(1, |shown| shown.is_change).await;
    bench.settle().await;
    let rule = daily();
    let rule = rule.lines().find(|line| line.starts_with("RRULE")).unwrap();
    let ended = daily().replace(rule, "RRULE:FREQ=DAILY;UNTIL=20261222T235959Z");
    fake.put("work", "daily.ics", ended);
    bench.send(CalendarCommand::Refresh);
    bench
        .form(1, |shown| shown.problems.contains(&FormProblem::Gone))
        .await;
    bench.stop().await;
}

/// The engine has just stored what somebody else wrote, and the user moves another event before the form has looked.
#[tokio::test]
async fn what_somebody_else_wrote_is_not_taken_for_the_users_own() {
    let fake = dav().await;
    fake.put("work", "walk.ics", at_half_past_nine("walk", "20261222"));
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    let (about, _) = bench.opens(1, "stand-up").await;
    bench.sets(1, title("coffee"));
    bench.form(1, |shown| shown.is_changed).await;
    let Key::Stored { event, occurrence } = about else {
        panic!("{about:?}");
    };
    bench.show(View::Day, Goal::Today);
    let view = bench.view(|view| names(view).contains(&"walk")).await;
    bench.settle().await;
    let open = bench.store.open_event(event, occurrence).await.unwrap();
    let open = open.unwrap();
    let mut theirs = open.event.clone();
    theirs.title = my_mail_model::Subject::new("Theirs");
    let stored = my_mail_model::StoredEvent {
        event: theirs,
        kept: open.kept.clone(),
        kept_with: None,
    };
    let news = vec![my_mail_model::EventNews::Event(Box::new(stored))];
    let written = bench.store.put_read_event(open.calendar, news).await;
    written.unwrap();
    let moved = later(key(&view, "walk"));
    bench.does(&moved, Agreed::default()).await;
    let sent = bench.sends(1, Agreed::default()).await;
    assert_eq!(sent, problem(FormProblem::ChangedElsewhere));
    bench.stop().await;
}

/// The user moves the event in the grid, and just when that is stored the engine stores what somebody else wrote to the same event: one look
/// sees both, and not all of it is the user's own.
#[tokio::test(flavor = "multi_thread")]
async fn what_came_with_the_users_own_change_is_asked_about() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    let (about, _) = bench.opens(1, "stand-up").await;
    bench.sets(1, title("coffee"));
    bench.form(1, |shown| shown.is_changed).await;
    bench.settle().await;
    let Key::Stored { event, occurrence } = about.clone() else {
        panic!("{about:?}");
    };
    let open = bench.store.open_event(event, occurrence).await.unwrap();
    let open = open.unwrap();
    let mut theirs = open.event.clone();
    theirs.title = my_mail_model::Subject::new("Theirs");
    // Another text of the server, and still one that can be read.
    let kept = open
        .kept
        .map(|kept| Kept::new(format!("{} ", kept.as_str())));
    let stored = my_mail_model::StoredEvent {
        event: theirs,
        kept,
        kept_with: None,
    };
    let news = vec![my_mail_model::EventNews::Event(Box::new(stored))];
    let (store, calendar) = (bench.store.clone(), open.calendar);
    let runtime = tokio::runtime::Handle::current();
    bench.clock.meanwhile(move || {
        let write = async {
            if store.waiting_items().await.unwrap().is_empty() {
                return false;
            }
            let written = store.put_read_event(calendar, news.clone()).await;
            written.unwrap();
            true
        };
        tokio::task::block_in_place(|| runtime.block_on(write))
    });
    bench.does(&later(about), Agreed::default()).await;
    let sent = bench.sends(1, Agreed::default()).await;
    assert_eq!(sent, problem(FormProblem::ChangedElsewhere));
    bench.stop().await;
}

#[tokio::test]
async fn undo_after_a_new_start_brings_back_what_was_typed() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&["stand-up"]).await;
    bench.opens_new(1);
    bench.sets(1, title("Lunch"));
    let words = FormValue::Words("<p>An hour of typing</p>".to_owned());
    bench.sets(1, words);
    let Sent::As(step) = bench.sends(1, Agreed::default()).await else {
        panic!("it is sent")
    };
    assert_eq!(bench.drafts().await, 0);
    bench.starts_again().await;
    let is_offered =
        |event: &CalendarEvent| matches!(event, CalendarEvent::Changes(all) if !all.is_empty());
    while !is_offered(&bench.event().await) {}
    assert!(bench.undoes(step).await);
    let rows = bench.store.event_drafts().await.unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].fields.contains("An hour of typing"));
    bench.stop().await;
}
