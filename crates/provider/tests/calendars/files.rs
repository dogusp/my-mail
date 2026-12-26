//! The files of events: at Microsoft they are there before anybody hears of the event, and nothing is attached twice whichever request
//! fails. The others say that they take none.

use my_mail_model::{
    AttendeeKind, CutStart, EventCall, EventDraft, EventField, EventFile, EventOutcome, EventSaved,
    EventSeen, EventWish, EventWork, FileAt, FilesWish, Invitee, Kept, MAX_EVENT_FILE_BYTES,
    NewEventFile, NewItemKey, OccurrenceKey, RemoteId, SeenFile, Telling, Told,
};
use my_mail_provider::calendar::{Attempt, CalendarError, Refusal};
use my_mail_provider::{DownloadError, ErrorKind};
use serde_json::json;
use sha2::{Digest, Sha256};
use tempfile::TempDir;

use crate::graph::{FakeGraph, FileOn, Trouble};
use crate::world::*;

/// Above this a file goes in ranges.
const LARGE: usize = 3 * 1024 * 1024 + 11;

fn graph(world: &World) -> &FakeGraph {
    let Fake::Microsoft(fake) = &world.fake else {
        panic!("{}", world.name)
    };
    fake
}

/// A copy my-mail made of a file the user chose.
fn copy(world: &mut World, dir: &TempDir, name: &str, content: &[u8]) -> NewEventFile {
    let copy = format!("copy-{}", world.copies.len());
    let path = dir.path().join(&copy);
    std::fs::write(&path, content).unwrap();
    world.copies.insert(copy.clone(), path);
    NewEventFile {
        copy,
        name: name.to_owned(),
        size: content.len() as u64,
        sha256: Sha256::digest(content).into(),
    }
}

fn files(add: Vec<NewEventFile>, remove: Vec<RemoteId>) -> EventWish {
    EventWish {
        files: Some(FilesWish {
            add,
            remove,
            ..FilesWish::default()
        }),
        ..EventWish::default()
    }
}

fn with_ben(says: EventWish) -> EventWish {
    let ben = Invitee {
        address: BEN.parse().unwrap(),
        name: "Ben".to_owned(),
        kind: AttendeeKind::Required,
    };
    EventWish {
        people: Some(vec![ben]),
        ..says
    }
}

fn review(add: Vec<NewEventFile>) -> EventWish {
    EventWish {
        title: Some("Design review".to_owned()),
        ..files(add, Vec::new())
    }
}

/// The names of the files of the only event called so.
fn on(world: &World, title: &str) -> Vec<String> {
    let mut mailbox = graph(world).mailbox();
    let book = mailbox.calendar();
    let id = book.event_named("c-main", title).unwrap();
    let mut names = book.files_on(&id);
    names.sort();
    names
}

fn mailed(world: &World, kind: &str) -> usize {
    graph(world).mailbox().calendar().mailed(kind).len()
}

/// Puts a file on an event, as somebody else would.
fn attached(world: &World, id: &str, name: &str, content: &[u8]) -> RemoteId {
    let file = FileOn {
        id: String::new(),
        name: name.to_owned(),
        media: "application/pdf".to_owned(),
        content_id: None,
        bytes: content.to_vec(),
    };
    graph(world).mailbox().add_file(id, file).parse().unwrap()
}

fn refusal(outcome: Result<EventOutcome, CalendarError>) -> Refusal {
    outcome.unwrap_err().refusal().unwrap()
}

#[tokio::test]
async fn only_microsoft_takes_files() {
    let dir = tempfile::tempdir().unwrap();
    for mut world in World::all().await {
        if world.is_microsoft() {
            continue;
        }
        crate::with_series(&mut world).await;
        let file = copy(&mut world, &dir, "Plan.pdf", b"plan");
        let writes = world.writes();
        let unsupported = Refusal::Unsupported(EventField::Files);
        let says = review(vec![file.clone()]);
        let made = world.create(hour(3, 16, 13), says, Telling::Nobody).await;
        assert_eq!(refusal(made), unsupported, "{}", world.name);
        let seen = world.seen("Stand-up", None);
        let wish = files(vec![file], Vec::new());
        let changed = world.change(seen, wish.clone(), Telling::Nobody).await;
        assert_eq!(refusal(changed), unsupported, "{}", world.name);
        let plan = world.plan("Stand-up", key(4, 5, 9), Some(&wish)).await;
        assert_eq!(plan.unwrap_err().refusal(), Some(unsupported));
        let plan = world.plan_whole("Stand-up", &wish).await;
        assert_eq!(plan.unwrap_err().refusal(), Some(unsupported));
        assert_eq!(world.writes(), writes, "{}", world.name);
        let can = world.client.abilities().await.unwrap();
        assert!(!can.files, "{}", world.name);
    }
}

#[tokio::test]
async fn a_colleagues_calendar_takes_none() {
    let dir = tempfile::tempdir().unwrap();
    let mut world = World::microsoft().await;
    let lena = LENA.parse().unwrap();
    world.calendar = my_mail_provider::calendar::colleague(&lena).unwrap();
    let file = copy(&mut world, &dir, "Plan.pdf", b"plan");
    let made = world
        .create(hour(3, 16, 13), review(vec![file]), Telling::Nobody)
        .await;
    assert_eq!(refusal(made), Refusal::Unsupported(EventField::Files));
    assert_eq!(world.writes(), 0);
}

#[tokio::test]
async fn a_copy_that_is_not_what_was_chosen_goes_nowhere() {
    let dir = tempfile::tempdir().unwrap();
    let mut world = World::microsoft().await;
    let whole = copy(&mut world, &dir, "Plan.pdf", b"plan");
    let damaged = copy(&mut world, &dir, "Costs.pdf", b"costs");
    std::fs::write(&world.copies[&damaged.copy], b"cosTs").unwrap();
    let shorter = copy(&mut world, &dir, "List.pdf", b"list");
    std::fs::write(&world.copies[&shorter.copy], b"lis").unwrap();
    let gone = copy(&mut world, &dir, "Map.pdf", b"map");
    std::fs::remove_file(&world.copies[&gone.copy]).unwrap();
    let unknown = NewEventFile {
        copy: "never made".to_owned(),
        ..whole.clone()
    };
    let too_large = NewEventFile {
        size: MAX_EVENT_FILE_BYTES + 1,
        ..whole.clone()
    };
    for (file, why) in [
        (damaged, Refusal::FileGone),
        (shorter, Refusal::FileGone),
        (gone, Refusal::FileGone),
        (unknown, Refusal::FileGone),
        (too_large, Refusal::TooLarge),
    ] {
        let says = review(vec![whole.clone(), file]);
        let made = world.create(hour(3, 16, 13), says, Telling::Nobody).await;
        assert_eq!(refusal(made), why);
    }
    assert_eq!(world.writes(), 0);
}

#[tokio::test]
async fn files_are_there_before_anybody_is_invited() {
    let dir = tempfile::tempdir().unwrap();
    let mut world = World::microsoft().await;
    let small = copy(&mut world, &dir, "Plan.pdf", b"plan");
    let empty = copy(&mut world, &dir, "Empty.txt", b"");
    let large = copy(&mut world, &dir, "Photos.zip", &vec![7_u8; LARGE]);
    let says = with_ben(review(vec![small, empty, large]));
    let saved = world.create(hour(3, 16, 13), says, Telling::People).await;
    let saved = done(saved.unwrap());
    assert!(saved.is_as_wished && matches!(saved.told, Told::ByServer { .. }));
    assert!(world.shelf.event("Design review").event.has_files);
    assert_eq!(
        on(&world, "Design review"),
        ["Empty.txt", "Photos.zip", "Plan.pdf"]
    );
    assert_eq!((mailed(&world, "invitation"), world.told()), (1, 1));
    let writes = graph(&world).mailbox().writes.clone();
    let last_file = writes.iter().rposition(|one| one.contains("/attachments"));
    let invited = writes.iter().position(|one| one.starts_with("PATCH"));
    assert!(last_file.unwrap() < invited.unwrap(), "{writes:?}");
}

/// Does the same work once for each request it makes, with a failure at that one, before it is done and after.
async fn whichever_request_fails(
    prepare: impl AsyncFn(&mut World, &TempDir) -> EventWork,
    is_right: impl Fn(&World, &str),
) {
    for mishap in [Mishap::Refused, Mishap::LostAnswer] {
        for request in 0.. {
            let dir = tempfile::tempdir().unwrap();
            let mut world = World::gated(0).await;
            let work = prepare(&mut world, &dir).await;
            let before = world.requests();
            world.fail_after(request, mishap);
            let what = format!("{mishap:?} at request {request}");
            let outcome = world.act(work, Telling::People).await;
            let outcome = outcome.unwrap_or_else(|error| panic!("{what}: {error}"));
            assert!(
                matches!(outcome, EventOutcome::Done(_)),
                "{what}: {outcome:?}"
            );
            let asked = world.requests() - before;
            world.recover();
            is_right(&world, &what);
            if asked <= request {
                assert!(request > 3, "every request had its turn");
                break;
            }
        }
    }
}

#[tokio::test]
async fn a_new_event_and_its_files_are_made_once_whichever_request_fails() {
    whichever_request_fails(
        async |world, dir| {
            let one = copy(world, dir, "Plan.pdf", b"plan");
            // The same name twice, and the same bytes twice: they are three files.
            let other = copy(world, dir, "Plan.pdf", b"another plan");
            let same = copy(world, dir, "Copy.pdf", b"plan");
            EventWork::Create {
                key: NewItemKey::random(at("2027-03-01T08:00:00Z")),
                draft: Box::new(EventDraft {
                    time: hour(3, 16, 13),
                    says: with_ben(review(vec![one, other, same])),
                }),
            }
        },
        |world, what| {
            assert_eq!(world.count(), 1, "{what}");
            let there = on(world, "Design review");
            assert_eq!(there, ["Copy.pdf", "Plan.pdf", "Plan.pdf"], "{what}");
            assert_eq!(mailed(world, "invitation"), 1, "{what}");
            assert_eq!(world.told(), 1, "{what}");
        },
    )
    .await;
}

#[tokio::test]
async fn files_come_and_go_once_whichever_request_fails() {
    whichever_request_fails(
        async |world, dir| {
            let id = world.put_review(true);
            let old = attached(world, id.as_str(), "Old.pdf", b"old");
            attached(world, id.as_str(), "Stays.pdf", b"stays");
            world.read().await;
            let new = copy(world, dir, "Plan.pdf", b"plan");
            EventWork::Change {
                seen: world.seen("Design review", None),
                wish: Box::new(files(vec![new], vec![old])),
                loses: Box::default(),
            }
        },
        |world, what| {
            let there = on(world, "Design review");
            assert_eq!(there, ["Plan.pdf", "Stays.pdf"], "{what}");
            // Whoever is invited already gets the file with an update. Nobody can tell whether one arrived whose answer was lost.
            let updates = mailed(world, "update");
            assert!((1..=2).contains(&updates), "{what}: {updates}");
            assert_eq!(world.told(), updates, "{what}");
        },
    )
    .await;
}

#[tokio::test]
async fn a_change_with_files_tells_everybody_once() {
    let dir = tempfile::tempdir().unwrap();
    for beside in [
        EventWish::default(),
        // Something of it only the user sees.
        EventWish {
            reminder: Some(Some(30)),
            ..EventWish::default()
        },
        titled("Final review"),
    ] {
        let mut world = World::microsoft().await;
        world.put_review(true);
        world.read().await;
        let file = copy(&mut world, &dir, "Plan.pdf", b"plan");
        let wish = EventWish {
            files: files(vec![file], Vec::new()).files,
            ..beside
        };
        let seen = world.seen("Design review", None);
        // Not unasked.
        let writes = world.writes();
        let quiet = world.change(seen.clone(), wish.clone(), Telling::Nobody);
        assert_eq!(refusal(quiet.await), Refusal::WouldTell);
        assert_eq!(world.writes(), writes);
        let saved = done(world.change(seen, wish, Telling::People).await.unwrap());
        assert!(saved.is_as_wished && matches!(saved.told, Told::ByServer { .. }));
        assert_eq!((mailed(&world, "update"), world.told()), (1, 1));
    }
}

#[tokio::test]
async fn an_event_without_people_gets_files_quietly() {
    let dir = tempfile::tempdir().unwrap();
    let mut world = World::microsoft().await;
    let id = world.put_review(false);
    world.read().await;
    let file = copy(&mut world, &dir, "Plan.pdf", b"plan");
    let seen = world.seen("Design review", None);
    let wish = files(vec![file], Vec::new());
    let saved = world.change(seen.clone(), wish, Telling::Nobody).await;
    let saved = done(saved.unwrap());
    assert_eq!((saved.told, saved.is_as_wished), (Told::Nobody, true));
    assert!(world.shelf.event("Design review").event.has_files);
    // What is gone already is no error, and the last one leaves none.
    let mut all = world
        .client
        .event_files(&world.calendar, &seen, None)
        .await
        .unwrap();
    let there = all.remove(0).id;
    let wish = files(Vec::new(), vec![there, "file-99".parse().unwrap()]);
    done(world.change(seen, wish, Telling::Nobody).await.unwrap());
    assert!(!world.shelf.event("Design review").event.has_files);
    assert_eq!(world.told(), 0);
    assert_eq!(id, world.shelf.event("Design review").event.id);
}

#[tokio::test]
async fn what_somebody_else_changed_is_not_written_over() {
    let dir = tempfile::tempdir().unwrap();
    let mut world = World::microsoft().await;
    let id = world.put_review(true);
    world.read().await;
    world.rename_elsewhere(&id, "Moved review");
    let file = copy(&mut world, &dir, "Plan.pdf", b"plan");
    let wish = files(vec![file], Vec::new());
    let seen = world.seen("Design review", None);
    let outcome = world.change(seen.clone(), wish.clone(), Telling::People);
    let outcome = outcome.await.unwrap();
    assert!(matches!(outcome, EventOutcome::ChangedElsewhere(_)));
    assert_eq!(on(&world, "Moved review"), [""; 0]);
    // The user wants it nevertheless.
    done(
        world
            .change(seen.clone(), wish.clone(), Telling::People)
            .await
            .unwrap(),
    );
    assert_eq!(on(&world, "Moved review"), ["Plan.pdf"]);
    world.delete_elsewhere(&id).await;
    let outcome = world.change(seen, wish, Telling::People).await;
    assert_eq!(outcome.unwrap(), EventOutcome::Gone);
}

#[tokio::test]
async fn a_file_the_server_never_takes_leaves_nothing_behind() {
    let dir = tempfile::tempdir().unwrap();
    for (status, code, why) in [
        (413, "ErrorMessageSizeExceeded", Refusal::TooLarge),
        (507, "ErrorQuotaExceeded", Refusal::QuotaExceeded),
        (403, "ErrorAccessDenied", Refusal::FileRefused),
    ] {
        // The small one is attached by then.
        let refuse = |world: &World| {
            let mut mailbox = graph(world).mailbox();
            mailbox.write_fails("createUploadSession", 1, Trouble::Refused(status, code));
        };
        let mut world = World::microsoft().await;
        let small = copy(&mut world, &dir, "Plan.pdf", b"plan");
        let large = copy(&mut world, &dir, "Photos.zip", &vec![7_u8; LARGE]);
        refuse(&world);
        let says = with_ben(review(vec![small.clone(), large.clone()]));
        let made = world.create(hour(3, 16, 13), says, Telling::People).await;
        assert_eq!(refusal(made), why);
        assert_eq!((world.count(), world.told()), (0, 0), "{why:?}");

        let id = world.put_review(true);
        // One of the same name that was there before stays.
        attached(&world, id.as_str(), "Plan.pdf", b"theirs");
        world.read().await;
        refuse(&world);
        let seen = world.seen("Design review", None);
        let wish = files(vec![small, large], Vec::new());
        let changed = world.change(seen, wish, Telling::People).await;
        assert_eq!(refusal(changed), why);
        assert_eq!(on(&world, "Design review"), ["Plan.pdf"]);
        assert_eq!(world.told(), 0);
    }
}

/// The names of the files of an event or a series, whatever it is called by now.
fn on_id(world: &World, id: &RemoteId) -> Vec<String> {
    let mut names = graph(world).mailbox().calendar().files_on(id.as_str());
    names.sort();
    names
}

/// The server never does what has `part` in its method and path.
fn never_does(world: &World, part: &str, code: &'static str) {
    let status = if code == "ErrorAccessDenied" {
        403
    } else {
        400
    };
    let trouble = Trouble::Refused(status, code);
    graph(world).mailbox().write_fails(part, 99, trouble);
}

/// Where the requests with this in their method and path stand among those that write.
fn nth(world: &World, method: &str, part: &str) -> Vec<usize> {
    let writes = graph(world).mailbox().writes.clone();
    let all = writes.iter().enumerate();
    all.filter(|(_, one)| one.starts_with(method) && one.contains(part))
        .map(|(at, _)| at)
        .collect()
}

/// An event with Ben and a file, and the file's id.
async fn with_old_file(world: &mut World) -> (RemoteId, RemoteId) {
    let id = world.put_review(true);
    let old = attached(world, id.as_str(), "Old.pdf", b"old");
    world.read().await;
    (id, old)
}

#[tokio::test]
async fn a_new_event_whose_guests_are_refused_is_not_left_behind() {
    let dir = tempfile::tempdir().unwrap();
    for (code, why) in [
        ("ErrorInvalidRecipients", ErrorKind::InvalidRecipients),
        ("ErrorAccessDenied", ErrorKind::AccessDenied),
        ("ErrorInvalidArgument", ErrorKind::Other),
    ] {
        let mut world = World::microsoft().await;
        never_does(&world, "PATCH", code);
        let file = copy(&mut world, &dir, "Plan.pdf", b"plan");
        let says = with_ben(review(vec![file]));
        let made = world.create(hour(3, 16, 13), says, Telling::People).await;
        assert_eq!(made.unwrap_err().kind(), why);
        assert_eq!((world.count(), world.told()), (0, 0), "{why:?}");
    }
}

/// A new event with a file, and with Ben when `has_ben`.
fn creation(world: &mut World, dir: &TempDir, has_ben: bool) -> EventCall {
    let says = review(vec![copy(world, dir, "Plan.pdf", b"plan")]);
    let (says, telling) = if has_ben {
        (with_ben(says), Telling::People)
    } else {
        (says, Telling::Nobody)
    };
    let draft = Box::new(EventDraft {
        time: hour(3, 16, 13),
        says,
    });
    let key = NewItemKey::random(at("2027-03-01T08:00:00Z"));
    world.call(EventWork::Create { key, draft }, telling)
}

/// The same after a first try that was cut off right after the server did what `is_done` looks for: nobody heard of that.
async fn unheard(
    dir: &TempDir,
    has_ben: bool,
    is_done: impl Fn(&World) -> bool,
) -> (World, EventCall) {
    for request in 0..50 {
        let mut world = World::gated(0).await;
        let call = creation(&mut world, dir, has_ben);
        world.cut_after(request, Mishap::LostAnswer);
        let first = world.send(&call, None, Attempt::First).await;
        world.recover();
        if is_done(&world) {
            assert!(first.is_err(), "its answer was lost");
            return (world, call);
        }
    }
    panic!("it was never done");
}

fn review_id(world: &World) -> RemoteId {
    let mut mailbox = graph(world).mailbox();
    let id = mailbox.calendar().event_named("c-main", "Design review");
    id.unwrap().parse().unwrap()
}

/// Whether anything was deleted or anybody got a cancellation.
fn is_untouched(world: &World) -> bool {
    nth(world, "DELETE", "").is_empty() && mailed(world, "cancellation") == 0
}

fn guest(name: &str, address: &str) -> serde_json::Value {
    let guest = json!({"emailAddress": {"name": name, "address": address}, "type": "required"});
    json!({"attendees": [guest]})
}

/// Ben has his invitation, but nobody can read that he is the one in the event: it must not be called off for that.
#[tokio::test]
async fn a_new_event_whose_guests_may_have_been_invited_stays() {
    let dir = tempfile::tempdir().unwrap();
    let (mut world, call) = unheard(&dir, true, |world| mailed(world, "invitation") == 1).await;
    let id = review_id(&world);
    world.set_elsewhere(&id, &guest("", ""));
    let again = world.send(&call, None, Attempt::Again).await;
    let saved = done(again.unwrap());
    assert_eq!(saved.told, Told::Unknown);
    assert!(saved.is_as_wished, "nothing else is missing");
    assert!(is_untouched(&world));
    assert_eq!((world.count(), world.told()), (1, 1));
    assert_eq!(on(&world, "Design review"), ["Plan.pdf"]);
    world.read().await;
    assert!(world.shelf.has("Design review"));
}

/// Somebody works with the event since the first try made it: whatever is refused afterwards, it stays.
#[tokio::test]
async fn a_new_event_that_was_changed_elsewhere_stays_when_the_rest_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let invites_lena = guest("Lena", LENA);
    let renames = json!({"subject": "Offsite"});
    for (part, code) in [
        ("/attachments", "ErrorInvalidArgument"),
        ("PATCH", "ErrorInvalidRecipients"),
    ] {
        for (changes, title) in [(&invites_lena, "Design review"), (&renames, "Offsite")] {
            let what = format!("{part} {title}");
            let (world, call) = unheard(&dir, true, |world| world.count() == 1).await;
            world.set_elsewhere(&review_id(&world), changes);
            never_does(&world, part, code);
            let again = world.send(&call, None, Attempt::Again).await;
            let saved = done(again.unwrap());
            assert_eq!(saved.told, Told::Unknown, "{what}");
            // Its files are there when it was a guest who was refused. Another title is somebody else's word.
            let is_as_wished = part == "PATCH" && title == "Design review";
            assert_eq!(saved.is_as_wished, is_as_wished, "{what}");
            assert!(is_untouched(&world), "{what}");
            assert_eq!((world.count(), world.told()), (1, 0), "{what}");
            let mut mailbox = graph(&world).mailbox();
            assert!(
                mailbox.calendar().event_named("c-main", title).is_some(),
                "{what}"
            );
        }
    }
}

/// One of its files is refused, and the other can't be taken off again: the event has half of them, which is not what was wished.
#[tokio::test]
async fn a_new_event_with_half_of_its_files_is_not_as_wished() {
    let dir = tempfile::tempdir().unwrap();
    let mut world = World::gated(0).await;
    let small = copy(&mut world, &dir, "Plan.pdf", b"plan");
    let large = copy(&mut world, &dir, "Photos.zip", &vec![7_u8; LARGE]);
    let draft = Box::new(EventDraft {
        time: hour(3, 16, 13),
        says: with_ben(review(vec![small, large])),
    });
    let key = NewItemKey::random(at("2027-03-01T08:00:00Z"));
    let call = world.call(EventWork::Create { key, draft }, Telling::People);
    for request in 0..50 {
        world.cut_after(request, Mishap::LostAnswer);
        let sent = world.send(&call, None, Attempt::First).await;
        sent.unwrap_err();
        world.recover();
        if world.count() == 1 {
            break;
        }
    }
    world.set_elsewhere(&review_id(&world), &guest("Lena", LENA));
    never_does(&world, "createUploadSession", "ErrorInvalidArgument");
    never_does(&world, "DELETE", "ErrorAccessDenied");
    let again = world.send(&call, None, Attempt::Again).await;
    let saved = done(again.unwrap());
    assert_eq!((saved.told, saved.is_as_wished), (Told::Unknown, false));
    assert_eq!((world.count(), world.told()), (1, 0));
    assert_eq!(on(&world, "Design review"), ["Plan.pdf"]);
}

/// The same without guests: then it is certain that nobody was told.
#[tokio::test]
async fn a_new_event_without_guests_that_was_changed_elsewhere_stays_too() {
    let dir = tempfile::tempdir().unwrap();
    let (world, call) = unheard(&dir, false, |world| world.count() == 1).await;
    world.set_elsewhere(&review_id(&world), &json!({"subject": "Offsite"}));
    never_does(&world, "/attachments", "ErrorInvalidArgument");
    let again = world.send(&call, None, Attempt::Again).await;
    let saved = done(again.unwrap());
    assert_eq!((saved.told, saved.is_as_wished), (Told::Nobody, false));
    assert!(is_untouched(&world));
    assert_eq!(world.count(), 1);
}

/// Nobody touched it and nobody was invited: also when an earlier try made it, it goes again.
#[tokio::test]
async fn a_new_event_of_an_earlier_try_is_not_left_behind_either() {
    let dir = tempfile::tempdir().unwrap();
    for (part, code) in [
        ("/attachments", "ErrorInvalidArgument"),
        ("PATCH", "ErrorInvalidRecipients"),
    ] {
        let (world, call) = unheard(&dir, true, |world| world.count() == 1).await;
        never_does(&world, part, code);
        let again = world.send(&call, None, Attempt::Again).await;
        again.unwrap_err();
        assert_eq!((world.count(), world.told()), (0, 0), "{part}");
    }
}

/// Whichever answer is missing when the event is to go again: it is either gone, or nobody says that it is. The next try sees to it.
#[tokio::test]
async fn a_new_event_that_cannot_be_looked_at_is_not_called_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut left = 0;
    for request in 0.. {
        let mut world = World::gated(0).await;
        never_does(&world, "PATCH", "ErrorInvalidRecipients");
        let call = creation(&mut world, &dir, true);
        let before = world.requests();
        world.fail_after(request, Mishap::Denied);
        let first = world.send(&call, None, Attempt::First).await;
        let asked = world.requests() - before;
        world.recover();
        let error = first.unwrap_err();
        if world.count() == 1 {
            left += 1;
            assert_eq!(
                error.kind(),
                ErrorKind::OutcomeUnknown,
                "{request}: {error}"
            );
            assert!(
                matches!(error, CalendarError::NotSeen),
                "{request}: {error}"
            );
            assert!(is_untouched(&world), "{request}");
            let again = world.send(&call, None, Attempt::Again).await;
            assert_eq!(
                again.unwrap_err().kind(),
                ErrorKind::InvalidRecipients,
                "{request}"
            );
        }
        assert_eq!((world.count(), world.told()), (0, 0), "{request}");
        if asked <= request {
            break;
        }
    }
    // The look before the deletion, the one the deletion makes, and the deletion itself.
    assert!(left >= 3, "{left}");
}

/// A busy server says nothing about the guests: the event stays, and they are invited as soon as it can.
#[tokio::test]
async fn a_new_event_waits_for_a_busy_server_to_invite_its_guests() {
    let dir = tempfile::tempdir().unwrap();
    let mut world = World::microsoft().await;
    let trouble = Trouble::Refused(503, "ServiceUnavailable");
    graph(&world).mailbox().write_fails("PATCH", 2, trouble);
    let file = copy(&mut world, &dir, "Plan.pdf", b"plan");
    let says = with_ben(review(vec![file]));
    let made = world.create(hour(3, 16, 13), says, Telling::People).await;
    assert!(done(made.unwrap()).is_as_wished);
    assert_eq!(nth(&world, "DELETE", ""), [0_usize; 0]);
    assert_eq!((world.count(), mailed(&world, "invitation")), (1, 1));
    assert_eq!(on(&world, "Design review"), ["Plan.pdf"]);
}

/// The new series is made and gets its guests before the old one is ended: when they are refused, only the old one is there.
#[tokio::test]
async fn a_cut_whose_guests_are_refused_leaves_the_old_series_alone() {
    let dir = tempfile::tempdir().unwrap();
    for with_file in [false, true] {
        let mut world = World::microsoft().await;
        let says = with_ben(EventWish {
            repeats: Some(Some(crate::weekly())),
            ..titled("Stand-up")
        });
        let made = world.create(hour(3, 15, 9), says, Telling::People).await;
        done(made.unwrap());
        let agenda = world.agenda_anew().await;
        let told = world.told();
        let mut wish = titled("Short stand-up");
        if with_file {
            let file = copy(&mut world, &dir, "Plan.pdf", b"plan");
            wish.files = files(vec![file], Vec::new()).files;
        }
        never_does(&world, "PATCH", "ErrorInvalidRecipients");
        let cut = world.cut("Stand-up", key(4, 5, 9), wish, Telling::People);
        let error = cut.await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidRecipients, "{with_file}");
        assert_eq!((world.count(), world.told()), (1, told), "{with_file}");
        assert_eq!(world.agenda_anew().await, agenda, "{with_file}");
    }
}

/// The new series can't be taken back either: then nobody says that there is none.
#[tokio::test]
async fn a_cut_that_cannot_be_taken_back_is_not_called_refused() {
    let mut world = World::microsoft().await;
    let says = with_ben(EventWish {
        repeats: Some(Some(crate::weekly())),
        ..titled("Stand-up")
    });
    let made = world.create(hour(3, 15, 9), says, Telling::People).await;
    done(made.unwrap());
    world.agenda_anew().await;
    let told = world.told();
    never_does(&world, "PATCH", "ErrorInvalidRecipients");
    never_does(&world, "DELETE", "ErrorAccessDenied");
    let cut = world.cut("Stand-up", key(4, 5, 9), titled(SHORT), Telling::People);
    let error = cut.await.unwrap_err();
    assert!(matches!(error, CalendarError::NotSeen), "{error}");
    assert_eq!((world.count(), world.told()), (2, told));
}

const SHORT: &str = "Short stand-up";

/// The cut of Ben's stand-up with a new file, after a first try whose invitations went out unheard; and what it was agreed with.
async fn unheard_cut(dir: &TempDir) -> (World, EventCall, Kept) {
    for request in 0..100 {
        let mut world = World::gated(0).await;
        let says = with_ben(EventWish {
            repeats: Some(Some(crate::weekly())),
            ..titled("Stand-up")
        });
        let made = world.create(hour(3, 15, 9), says, Telling::People).await;
        done(made.unwrap());
        world.agenda_anew().await;
        let wish = EventWish {
            files: files(vec![copy(&mut world, dir, "Plan.pdf", b"plan")], Vec::new()).files,
            ..titled(SHORT)
        };
        let from = key(4, 5, 9);
        let plan = world.plan("Stand-up", from, Some(&wish)).await;
        let CutStart::Cut(plan) = plan.unwrap() else {
            panic!("nothing to cut");
        };
        let work = EventWork::Cut {
            seen: world.seen("Stand-up", Some(from)),
            wish: Box::new(wish),
            key: NewItemKey::random(at("2027-03-01T08:00:00Z")),
        };
        let call = world.call(work, Telling::People);
        world.cut_after(request, Mishap::LostAnswer);
        let first = world.send(&call, Some(&plan.kept), Attempt::First).await;
        world.recover();
        if mailed(&world, "invitation") == 2 {
            assert!(first.is_err(), "its answer was lost");
            assert_eq!(mailed(&world, "update"), 0, "the old one goes on");
            return (world, call, plan.kept);
        }
    }
    panic!("nobody was ever invited");
}

fn short_id(world: &World) -> RemoteId {
    let mut mailbox = graph(world).mailbox();
    let id = mailbox.calendar().event_named("c-main", SHORT);
    id.unwrap().parse().unwrap()
}

fn cut_saved(outcome: Result<EventOutcome, CalendarError>) -> EventSaved {
    match outcome {
        Ok(EventOutcome::Cut { saved, .. }) => saved,
        other => panic!("not cut: {other:?}"),
    }
}

/// Everybody has the invitation to the new series, so there is nothing left that a refused file could stop.
#[tokio::test]
async fn a_cut_whose_guests_were_invited_unheard_goes_on_without_its_files() {
    let dir = tempfile::tempdir().unwrap();
    let (world, call, kept) = unheard_cut(&dir).await;
    let id = short_id(&world);
    graph(&world).mailbox().calendar().remove_files(id.as_str());
    never_does(&world, "/attachments", "ErrorInvalidArgument");
    let again = world.send(&call, Some(&kept), Attempt::Again).await;
    let everybody = Told::ByServer {
        not_reached: Vec::new(),
    };
    assert_eq!(cut_saved(again).told, everybody);
    assert!(is_untouched(&world));
    assert_eq!((world.count(), mailed(&world, "invitation")), (2, 2));
    assert_eq!(mailed(&world, "update"), 1, "the old one ends");
}

/// Ben is most likely the one who can't be read. Both series would stay for good otherwise, each with all later meetings.
#[tokio::test]
async fn a_cut_whose_guest_cannot_be_read_any_more_goes_on_in_doubt() {
    let dir = tempfile::tempdir().unwrap();
    let (world, call, kept) = unheard_cut(&dir).await;
    world.set_elsewhere(&short_id(&world), &guest("", ""));
    // And once more, as when that answer was lost too: the old one has ended by then.
    for _ in 0..2 {
        let again = world.send(&call, Some(&kept), Attempt::Again).await;
        let saved = cut_saved(again);
        assert_eq!((saved.told, saved.is_as_wished), (Told::Unknown, true));
        assert!(is_untouched(&world));
        assert_eq!((world.count(), mailed(&world, "invitation")), (2, 2));
        assert_eq!(mailed(&world, "update"), 1, "the old one ends");
        assert_eq!(on(&world, SHORT), ["Plan.pdf"]);
    }
}

/// Somebody changed the new series: who can't be read need not be Ben, and he would lose his meetings with the old one.
#[tokio::test]
async fn a_cut_with_other_guests_than_wished_ends_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut both = guest("", "");
    let lena = guest("Lena", LENA)["attendees"][0].clone();
    both["attendees"].as_array_mut().unwrap().push(lena);
    let mut renamed = guest("", "");
    renamed["subject"] = json!("Offsite");
    for changes in [both, renamed] {
        let (world, call, kept) = unheard_cut(&dir).await;
        world.set_elsewhere(&short_id(&world), &changes);
        let again = world.send(&call, Some(&kept), Attempt::Again).await;
        // Both are there, so it is not told as if nothing had been done.
        let error = again.unwrap_err();
        assert!(
            matches!(error, CalendarError::NotSeen),
            "{changes}: {error}"
        );
        assert!(is_untouched(&world), "{changes}");
        assert_eq!(world.count(), 2, "{changes}");
        assert_eq!(mailed(&world, "update"), 0, "{changes}");
    }
}

/// The old series can't be ended, and somebody works with the new one since the first try made it: it stays, and that is not hidden.
#[tokio::test]
async fn a_new_series_somebody_changed_stays_when_the_old_one_cannot_end() {
    let dir = tempfile::tempdir().unwrap();
    let (world, call, kept) = unheard_cut(&dir).await;
    world.set_elsewhere(&short_id(&world), &json!({"subject": "Offsite"}));
    never_does(&world, "PATCH", "ErrorAccessDenied");
    for _ in 0..2 {
        let again = world.send(&call, Some(&kept), Attempt::Again).await;
        let error = again.unwrap_err();
        assert!(matches!(error, CalendarError::NotSeen), "{error}");
        assert!(is_untouched(&world));
        assert_eq!((world.count(), mailed(&world, "invitation")), (2, 2));
    }
}

#[tokio::test]
async fn a_change_that_is_refused_leaves_the_files_there_were() {
    let dir = tempfile::tempdir().unwrap();
    for beside in [EventWish::default(), titled("Final review")] {
        let is_only_files = beside.is_empty();
        let mut world = World::microsoft().await;
        let (id, old) = with_old_file(&mut world).await;
        let file = copy(&mut world, &dir, "Plan.pdf", b"plan");
        // Without anything else to write it is the file that can't go.
        let part = if is_only_files {
            format!("/attachments/{}", old.as_str())
        } else {
            "PATCH".to_owned()
        };
        never_does(&world, &part, "ErrorAccessDenied");
        let wish = EventWish {
            files: files(vec![file], vec![old]).files,
            ..beside
        };
        let seen = world.seen("Design review", None);
        let changed = world.change(seen, wish, Telling::People).await;
        assert_eq!(changed.unwrap_err().kind(), ErrorKind::AccessDenied);
        assert_eq!(on_id(&world, &id), ["Old.pdf"], "{is_only_files}");
        assert_eq!(world.told(), 0, "{is_only_files}");
    }
}

/// The change is in the event by then: it is no failure, and that a file stayed is said.
#[tokio::test]
async fn a_file_that_cannot_go_after_the_change_is_not_as_wished() {
    let mut world = World::microsoft().await;
    let (id, old) = with_old_file(&mut world).await;
    let part = format!("/attachments/{}", old.as_str());
    never_does(&world, &part, "ErrorAccessDenied");
    let wish = EventWish {
        files: files(Vec::new(), vec![old]).files,
        ..titled("Final review")
    };
    let seen = world.seen("Design review", None);
    let saved = world.change(seen, wish, Telling::People).await;
    assert!(!done(saved.unwrap()).is_as_wished);
    assert!(world.shelf.has("Final review"));
    assert_eq!(on_id(&world, &id), ["Old.pdf"]);
    assert_eq!(mailed(&world, "update"), 1);
}

#[tokio::test]
async fn new_files_come_first_and_old_ones_go_last() {
    let dir = tempfile::tempdir().unwrap();
    let mut world = World::microsoft().await;
    let (id, old) = with_old_file(&mut world).await;
    let file = copy(&mut world, &dir, "Plan.pdf", b"plan");
    let wish = EventWish {
        files: files(vec![file], vec![old]).files,
        ..titled("Final review")
    };
    let seen = world.seen("Design review", None);
    let saved = world.change(seen, wish, Telling::People).await;
    assert!(done(saved.unwrap()).is_as_wished);
    assert_eq!(on_id(&world, &id), ["Plan.pdf"]);
    let (came, went) = (
        nth(&world, "POST", "/attachments"),
        nth(&world, "DELETE", "/attachments/"),
    );
    let written = nth(&world, "PATCH", "");
    // The last update is for the guests, who still have the old file until then.
    let ([came], [went], [first, last]) = (came.as_slice(), went.as_slice(), written.as_slice())
    else {
        panic!("{came:?} {went:?} {written:?}")
    };
    assert!(came < first && first < went && went < last);
    assert_eq!(mailed(&world, "update"), 2);
}

/// Nothing but the files changed, and the guests cannot be told of them.
#[tokio::test]
async fn files_nobody_can_be_told_of_go_again_or_are_said_not_to_be_as_wished() {
    let dir = tempfile::tempdir().unwrap();
    let mut world = World::microsoft().await;
    let (id, old) = with_old_file(&mut world).await;
    never_does(&world, "PATCH", "ErrorAccessDenied");
    let file = copy(&mut world, &dir, "Plan.pdf", b"plan");
    let seen = world.seen("Design review", None);
    let wish = files(vec![file], Vec::new());
    let changed = world.change(seen.clone(), wish, Telling::People).await;
    assert_eq!(changed.unwrap_err().kind(), ErrorKind::AccessDenied);
    assert_eq!(on_id(&world, &id), ["Old.pdf"]);
    // What is taken off cannot be put back.
    let wish = files(Vec::new(), vec![old]);
    let saved = world.change(seen, wish, Telling::People).await;
    let saved = done(saved.unwrap());
    assert_eq!((saved.is_as_wished, saved.told), (false, Told::Nobody));
    assert_eq!((on_id(&world, &id).len(), world.told()), (0, 0));
}

/// Whenever somebody renames the event, it has either all the user wanted or the files it had.
#[tokio::test]
async fn a_change_overtaken_at_any_moment_has_the_files_its_outcome_says() {
    let mut taken_off = 0;
    for moment in 0.. {
        let dir = tempfile::tempdir().unwrap();
        let mut world = World::gated(0).await;
        let (id, old) = with_old_file(&mut world).await;
        let file = copy(&mut world, &dir, "Plan.pdf", b"plan");
        let seen = world.seen("Design review", None);
        let kept = world.kept(&seen);
        let work = EventWork::Change {
            seen,
            wish: Box::new(EventWish {
                place: Some("Room 9".to_owned()),
                ..files(vec![file], vec![old])
            }),
            loses: Box::default(),
        };
        let call = world.call(work, Telling::People);
        let (mut had, mut is_past) = (0, true);
        let sent = world.send_among(&call, &kept, async |world: &World, step| {
            if step == moment {
                is_past = false;
                had = on_id(world, &id).len();
                world.rename_elsewhere(&id, "Moved review");
            }
        });
        let mut outcome = sent.await;
        if is_past {
            break;
        }
        if outcome.is_err() {
            // The guests were not told yet.
            outcome = world.send(&call, Some(&kept), Attempt::Again).await;
        }
        let there = on_id(&world, &id);
        match outcome.unwrap() {
            EventOutcome::ChangedElsewhere(_) => {
                assert_eq!(there, ["Old.pdf"], "at {moment}");
                taken_off += usize::from(had == 2);
            }
            EventOutcome::Done(saved) => {
                assert!(saved.is_as_wished, "at {moment}");
                assert_eq!(there, ["Plan.pdf"], "at {moment}");
            }
            other => panic!("at {moment}: {other:?}"),
        }
    }
    assert!(taken_off > 0);
}

/// The files of one meeting of "Stand-up", as a form opened from it shows them.
async fn at_meeting(world: &World, key: OccurrenceKey) -> Vec<EventFile> {
    let kept = world.kept(&world.seen("Stand-up", None));
    let seen = world.seen("Stand-up", Some(key));
    let all = world
        .client
        .event_files(&world.calendar, &seen, Some(&kept));
    all.await.unwrap()
}

/// The whole series is to lose those of the meeting's files that stand at these places.
fn without(all: &[EventFile], at: &[usize], key: OccurrenceKey) -> EventWish {
    let remove: Vec<RemoteId> = at.iter().map(|&at| all[at].id.clone()).collect();
    let known = remove.iter().map(|id| SeenFile::among(all, id).unwrap());
    EventWish {
        files: Some(FilesWish {
            known: known.collect(),
            remove,
            seen_at: Some(key),
            ..FilesWish::default()
        }),
        ..EventWish::default()
    }
}

/// "Stand-up" with these files, each with other bytes.
async fn series_with(world: &mut World, names: &[&str]) -> RemoteId {
    crate::with_series(world).await;
    let series = world.shelf.event("Stand-up").event.id.clone();
    for (at, name) in names.iter().enumerate() {
        let bytes = [u8::try_from(at).unwrap(); 4];
        attached(world, series.as_str(), name, &bytes);
    }
    world.agenda_anew().await;
    series
}

#[tokio::test]
async fn a_file_seen_at_one_meeting_goes_from_the_whole_series() {
    let mut world = World::microsoft().await;
    let series = series_with(&mut world, &["Rules.pdf", "Old.pdf", "Old.pdf"]).await;
    let key = key(3, 22, 9);
    let there = at_meeting(&world, key).await;
    let own = || {
        let mut mailbox = graph(&world).mailbox();
        mailbox.calendar().files_with_ids(series.as_str())
    };
    let before = own();
    let is_own = |file: &EventFile| before.iter().any(|(id, _)| id == file.id.as_str());
    assert!(!there.iter().any(is_own));
    // The second of two that look the same.
    let wish = without(&there, &[2], key);
    let seen = world.seen("Stand-up", None);
    let saved = world.change(seen, wish, Telling::Nobody).await;
    assert!(done(saved.unwrap()).is_as_wished);
    let mut mailbox = graph(&world).mailbox();
    let left = mailbox.calendar().files_with_ids(series.as_str());
    assert_eq!(left, before[..2]);
}

#[tokio::test]
async fn a_file_only_one_meeting_has_is_not_said_to_be_gone_from_all() {
    let mut world = World::microsoft().await;
    let series = series_with(&mut world, &["Rules.pdf"]).await;
    let key = key(3, 22, 9);
    let meeting = format!("{}_2027-03-22", series.as_str());
    attached(&world, &meeting, "Plan.pdf", b"plan");
    world.agenda_anew().await;
    let there = at_meeting(&world, key).await;
    assert_eq!(there.len(), 2);
    let seen = world.seen("Stand-up", None);
    let wish = EventWish {
        files: without(&there, &[1], key).files,
        ..titled("Daily")
    };
    let saved = world.change(seen, wish, Telling::Nobody).await;
    assert!(!done(saved.unwrap()).is_as_wished);
    assert_eq!(on_id(&world, &series), ["Rules.pdf"]);
    assert_eq!(on_id(&world, &meeting.parse().unwrap()).len(), 2);
}

/// Also where the series gets another time, and its meetings other names with that.
#[tokio::test]
async fn a_file_goes_from_the_series_whichever_request_fails() {
    for is_moved in [false, true] {
        whichever_request_fails(
            async |world, _| {
                series_with(world, &["Rules.pdf", "Old.pdf"]).await;
                let key = key(3, 22, 9);
                let there = at_meeting(world, key).await;
                let mut wish = without(&there, &[1], key);
                wish.time = is_moved.then(|| hour(3, 15, 10));
                EventWork::Change {
                    seen: world.seen("Stand-up", None),
                    wish: Box::new(wish),
                    loses: Box::default(),
                }
            },
            |world, what| {
                assert_eq!(on(world, "Stand-up"), ["Rules.pdf"], "{is_moved}: {what}");
            },
        )
        .await;
    }
}

#[tokio::test]
async fn one_occurrence_has_files_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let mut world = World::microsoft().await;
    crate::with_series(&mut world).await;
    let series = world.shelf.event("Stand-up").event.id.clone();
    attached(&world, series.as_str(), "Rules.pdf", b"rules");
    world.agenda_anew().await;
    let file = copy(&mut world, &dir, "Plan.pdf", b"plan");
    let seen = world.seen("Stand-up", Some(key(3, 22, 9)));
    let wish = files(vec![file], Vec::new());
    done(
        world
            .change(seen.clone(), wish, Telling::Nobody)
            .await
            .unwrap(),
    );
    let names = async |seen: &EventSeen| {
        let kept = world.kept(&world.seen("Stand-up", None));
        let all = world
            .client
            .event_files(&world.calendar, seen, Some(&kept))
            .await;
        let mut names: Vec<String> = all
            .unwrap()
            .iter()
            .map(|one| one.name.as_str().to_owned())
            .collect();
        names.sort();
        names
    };
    assert_eq!(names(&seen).await, ["Plan.pdf", "Rules.pdf"]);
    assert_eq!(names(&world.seen("Stand-up", None)).await, ["Rules.pdf"]);
    let other = world.seen("Stand-up", Some(key(3, 29, 9)));
    assert_eq!(names(&other).await, ["Rules.pdf"]);
    // Never one of the series.
    let none = world.seen("Stand-up", Some(key(3, 23, 9)));
    assert_eq!(names(&none).await, [""; 0]);
}

#[tokio::test]
async fn a_cut_takes_new_files_along_and_leaves_the_old_ones() {
    let dir = tempfile::tempdir().unwrap();
    for refused in [false, true] {
        let mut world = World::microsoft().await;
        let says = with_ben(EventWish {
            repeats: Some(Some(crate::weekly())),
            ..titled("Stand-up")
        });
        let made = world.create(hour(3, 15, 9), says, Telling::People).await;
        done(made.unwrap());
        let series = world.shelf.event("Stand-up").event.id.clone();
        attached(&world, series.as_str(), "Rules.pdf", b"rules");
        world.agenda_anew().await;
        let told = world.told();
        let file = copy(&mut world, &dir, "Plan.pdf", b"plan");
        let wish = EventWish {
            files: files(vec![file], Vec::new()).files,
            ..titled("Short stand-up")
        };
        if refused {
            let mut mailbox = graph(&world).mailbox();
            let trouble = Trouble::Refused(413, "ErrorMessageSizeExceeded");
            mailbox.write_fails("/attachments", 1, trouble);
        }
        let cut = world.cut("Stand-up", key(4, 5, 9), wish, Telling::People);
        let cut = cut.await;
        if refused {
            // The new series was there by then, and is deleted again.
            let Err(CalendarError::TakenBack(why)) = cut else {
                panic!("{cut:?}")
            };
            assert_eq!(why.refusal(), Some(Refusal::TooLarge));
            assert_eq!((world.count(), world.told()), (1, told));
            continue;
        }
        assert!(matches!(cut, Ok(EventOutcome::Cut { .. })), "{cut:?}");
        assert_eq!(on(&world, "Short stand-up"), ["Plan.pdf"]);
        assert_eq!(on(&world, "Stand-up"), ["Rules.pdf"]);
        let writes = graph(&world).mailbox().writes.clone();
        let file = writes.iter().rposition(|one| one.contains("/attachments"));
        let invited = writes.iter().position(|one| one.starts_with("PATCH"));
        assert!(file.unwrap() < invited.unwrap(), "{writes:?}");
    }
}

/// What is there, and the bytes of the first.
async fn read(world: &World, title: &str) -> (Vec<(String, Option<u64>, FileAt)>, Option<Vec<u8>>) {
    let seen = world.seen(title, None);
    let kept = world.kept(&seen);
    let (calendar, client) = (&world.calendar, &world.client);
    let all = client.event_files(calendar, &seen, Some(&kept)).await;
    let all = all.unwrap();
    let mut content = Vec::new();
    let mut heard = 0;
    let id = &all[0].id;
    let saved = client
        .save_event_file(calendar, &seen, Some(&kept), id, &mut content, 100, |now| {
            heard = now.received;
        })
        .await
        .unwrap();
    assert_eq!(saved.unwrap_or_default(), heard, "{}", world.name);
    let none = "77".parse().unwrap();
    let none = client
        .save_event_file(
            calendar,
            &seen,
            Some(&kept),
            &none,
            &mut Vec::new(),
            100,
            |_| {},
        )
        .await;
    assert!(matches!(none, Ok(None)), "{}: {none:?}", world.name);
    if saved.is_some() {
        let small = client
            .save_event_file(calendar, &seen, Some(&kept), id, &mut Vec::new(), 2, |_| {})
            .await;
        assert!(
            matches!(small, Err(DownloadError::TooLarge { limit: 2 })),
            "{}: {small:?}",
            world.name
        );
    }
    let all = all
        .into_iter()
        .map(|one| (one.name.as_str().to_owned(), one.size, one.at));
    (all.collect(), saved.map(|_| content))
}

#[tokio::test]
async fn the_files_of_an_event_are_listed_and_read() {
    let link = || FileAt::Link("https://drive.example.com/plan".to_owned());
    for mut world in World::all().await {
        let id = world.put_review(false);
        match &world.fake {
            Fake::Microsoft(_) => {
                attached(&world, id.as_str(), "Plan.pdf", b"plan");
                // A picture in its text is none of its files.
                let picture = FileOn {
                    id: String::new(),
                    name: "logo.png".to_owned(),
                    media: "image/png".to_owned(),
                    content_id: Some("logo".to_owned()),
                    bytes: b"logo".to_vec(),
                };
                graph(&world).mailbox().add_file(id.as_str(), picture);
            }
            Fake::Google(_) => world.set_elsewhere(
                &id,
                &json!({"attachments": [
                    {"title": "Plan", "fileUrl": "https://drive.example.com/plan"},
                    {"title": "", "fileUrl": "https://drive.example.com/plan"},
                ]}),
            ),
            Fake::Dav(_) => {
                for line in [
                    "ATTACH;ENCODING=BASE64;VALUE=BINARY;FILENAME=Plan.pdf:cGxhbg==",
                    "ATTACH:https://drive.example.com/plan",
                    "ATTACH:file:///home/lena/plan.pdf",
                ] {
                    world.add_line_elsewhere(&id, line);
                }
            }
        }
        world.read().await;
        let (all, content) = read(&world, "Design review").await;
        let inside = Some(b"plan".to_vec());
        match &world.fake {
            Fake::Microsoft(_) => {
                let [(name, Some(size), FileAt::There)] = all.as_slice() else {
                    panic!("{all:?}")
                };
                assert!(name == "Plan.pdf" && *size >= 4);
                assert_eq!(content, inside);
            }
            Fake::Google(_) => {
                let expected = [
                    ("Plan".to_owned(), None, link()),
                    ("Attachment".to_owned(), None, link()),
                ];
                assert_eq!(all, expected);
                assert_eq!(content, None);
            }
            Fake::Dav(_) => {
                let nameless = "Attachment".to_owned();
                let expected = [
                    ("Plan.pdf".to_owned(), Some(4), FileAt::There),
                    (nameless.clone(), None, link()),
                    (nameless, None, FileAt::Elsewhere),
                ];
                assert_eq!(all, expected, "{}", world.name);
                assert_eq!(content, inside);
            }
        }
    }
}

#[tokio::test]
async fn files_of_what_is_gone_or_unknown_are_an_error() {
    for mut world in World::all().await {
        let id = world.put_review(false);
        world.read().await;
        let seen = world.seen("Design review", None);
        if world.is_microsoft() {
            world.delete_elsewhere(&id).await;
            let gone = world.client.event_files(&world.calendar, &seen, None).await;
            assert_eq!(gone.unwrap_err().kind(), ErrorKind::NotFound);
        } else {
            let unknown = world.client.event_files(&world.calendar, &seen, None).await;
            assert_eq!(unknown.unwrap_err().refusal(), Some(Refusal::Kept));
        }
    }
}
