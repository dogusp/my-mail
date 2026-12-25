use super::*;

fn person(name: &str, address: &str) -> Person {
    Person::new(name, address.parse().expect("an address"))
}

fn mara() -> Person {
    person("Mara Lindqvist", "mara.lindqvist@example.com")
}

fn nameless() -> Person {
    person("", "paul.novak@example.com")
}

#[test]
fn the_words_are_the_designs() {
    let design = include_str!("../../../docs/DESIGN.md")
        .replace("\n  ", " ")
        .replace('\n', " ");
    for words in [
        OPEN,
        PERMISSION,
        IN_BROWSER.0,
        IN_BROWSER.1,
        WAITING,
        ONLY_BUSY,
        NOT_OPENED,
        NO_END,
        OFFLINE,
        SUBJECT,
        "Work has to be signed in again first.",
        "The keyring is locked. Unlock it and try again.",
        "Your organisation doesn't let my-mail open calendars of others.",
        "Microsoft doesn't answer. Try again in a moment.",
        NOT_WRITTEN,
        "Changes in Mara's calendar aren't saved online yet. Try again when they are.",
        "Mara shares only when they are busy. You would see blocks without titles or places.",
        "Mara Lindqvist's calendar is in your list. You can only read it.",
    ] {
        assert!(design.contains(words), "{words}");
    }
}

#[test]
fn a_person_goes_by_the_first_name() {
    for name in ["Mara Lindqvist", "Lindqvist, Mara"] {
        let mara = person(name, "mara.lindqvist@example.com");
        assert_eq!(ask_for_more(&mara), "Ask Mara for more…");
        assert_eq!(ask(&mara), "Ask Mara…");
        assert_eq!(write(&mara), "Write to Mara");
        assert_eq!(
            only_busy(&mara),
            "Mara shares only when they are busy. You would see blocks without titles or places."
        );
        assert_eq!(
            refused(&mara),
            "Microsoft says no for mara.lindqvist@example.com. Mara hasn't shared the calendar with you, or the address isn't \
             right."
        );
    }
}

#[test]
fn nobody_is_called_by_a_name_that_is_not_known() {
    let nameless = nameless();
    assert_eq!(ask_for_more(&nameless), "Ask them for more…");
    assert_eq!(ask(&nameless), "Ask them…");
    assert_eq!(write(&nameless), "Write to paul.novak@example.com");
    assert!(only_busy(&nameless).starts_with("They share only when they are busy. "));
    assert_eq!(
        refused(&nameless),
        "Microsoft says no for paul.novak@example.com. They haven't shared the calendar with you, or the address isn't right."
    );
    // A name that is an address could be taken for another one.
    for name in ["ceo@example.org", "PAUL.novak@example.com"] {
        assert_eq!(person(name, "paul.novak@example.com"), nameless);
    }
    let colleague = Colleague {
        who: "paul.novak@example.com".parse().expect("an address"),
        only_busy: true,
    };
    assert_eq!(Person::of(&colleague, "paul.novak@example.com"), nameless);
    assert_eq!(ask(&Person::of(&colleague, "Paul Novak")), "Ask Paul…");
}

#[test]
fn each_reason_has_its_sentence() {
    let said = |why| problem(why, "Work", &mara());
    assert_eq!(said(SharedCannot::Offline), OFFLINE);
    assert_eq!(
        said(SharedCannot::SignInAgain),
        "Work has to be signed in again first."
    );
    assert!(said(SharedCannot::KeyringLocked).starts_with("The keyring is locked."));
    for why in [SharedCannot::Forbidden, SharedCannot::NotOffered] {
        assert!(said(why).starts_with("Your organisation doesn't let"));
    }
    assert!(said(SharedCannot::NoAnswer).starts_with("Microsoft doesn't answer."));
    for why in [SharedCannot::Gone, SharedCannot::NotWritten] {
        assert_eq!(said(why), NOT_WRITTEN);
    }
    assert_eq!(
        said(SharedCannot::HasChanges),
        "Changes in Mara's calendar aren't saved online yet. Try again when they are."
    );
    assert_eq!(
        problem(SharedCannot::HasChanges, "Work", &nameless()),
        "Changes in that calendar aren't saved online yet. Try again when they are."
    );
}

#[test]
fn the_toast_says_whether_it_can_only_be_read() {
    assert_eq!(
        opened("Mara Lindqvist", true),
        "Mara Lindqvist's calendar is in your list."
    );
    assert_eq!(
        opened("Mara Lindqvist", false),
        "Mara Lindqvist's calendar is in your list. You can only read it."
    );
    let kept = not_taken_back(SharedCannot::HasChanges, &mara()).expect("a toast");
    assert!(kept.error && kept.offer.is_none());
    assert!(kept.text.starts_with("Changes in Mara's calendar"));
    assert_eq!(
        not_taken_back(SharedCannot::NotWritten, &mara()),
        Some(not_done())
    );
    assert_eq!(not_taken_back(SharedCannot::Gone, &mara()), None);
}

#[test]
fn a_mail_asks_and_the_user_sends_it() {
    let account = AccountId::random();
    let asks = Letter::asking(account, &mara());
    assert_eq!(asks.subject, "Could you share your calendar with me?");
    assert_eq!(
        asks.text,
        "Hi Mara, could you share your calendar with me? Reading is enough. Thank you."
    );
    assert_eq!(asks.to.name().as_str(), "Mara Lindqvist");
    assert_eq!(
        Letter::asking(account, &nameless()).text,
        "Hi, could you share your calendar with me? Reading is enough. Thank you."
    );
    let blank = Letter::blank(account, &nameless());
    assert_eq!((blank.subject, blank.text.as_str()), ("", ""));
    assert_eq!(blank.to.address().as_str(), "paul.novak@example.com");
}
