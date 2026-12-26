use super::super::when::tests::{NOW, calendar};
use super::*;

const DAY: i64 = 24 * 60 * 60;

fn person(name: &str, address: &str) -> Recipient {
    let list = {
        let mut list = my_mail_core::writing::RecipientList::new();
        let text = if name.is_empty() {
            address.to_owned()
        } else {
            format!("{name} <{address}>")
        };
        list.add_text(&text);
        list
    };
    let person = list.recipients().next().cloned();
    person.expect("a person")
}

fn priya() -> Recipient {
    person("Priya Raman", "priya.raman@example.com")
}

fn lena() -> Recipient {
    person("Lena Fischer", "lena.fischer@example.com")
}

fn mateo() -> Recipient {
    person("Mateo Ortiz", "mateo.ortiz@example.net")
}

fn paul() -> Recipient {
    person("Paul Novak", "paul.novak@example.com")
}

fn new(person: Recipient, key: &str) -> NewKey {
    NewKey {
        person,
        key: key.to_owned(),
    }
}

fn shown(bar: ProtectionBar) -> WritingProtection {
    WritingProtection {
        can: true,
        wanted: MailProtection::Encrypted,
        bar,
        ..WritingProtection::default()
    }
}

fn around() -> Around<'static> {
    Around {
        place: "Microsoft",
        is_microsoft: true,
        ..Around::default()
    }
}

fn of(shown: &WritingProtection, around: &Around<'_>) -> Face {
    let sender = mateo();
    face(shown, shown.wanted, Some(&sender), around, &calendar(NOW))
}

fn bar(what: ProtectionBar) -> Said {
    of(&shown(what), &around()).bar
}

fn acts(said: &Said) -> Vec<(&'static str, &'static str)> {
    let acts = said.actions.iter();
    acts.map(|(act, words)| (act.name(), *words)).collect()
}

fn everybody(readers: Vec<Recipient>, separate: Vec<Recipient>, is_subject_readable: bool) -> Said {
    bar(ProtectionBar::Everybody {
        readers,
        separate,
        is_subject_readable,
    })
}

#[test]
fn it_says_who_can_read_it() {
    let said = everybody(vec![priya(), lena()], vec![], true);
    assert_eq!(
        said.text,
        "Only Priya, Lena and you can read the text and files. The subject stays readable on the way."
    );
    assert_eq!((said.icon, acts(&said)), ("lock", vec![]));
    let said = everybody(vec![mateo()], vec![], false);
    assert_eq!(said.text, "Only Mateo and you can read the text and files.");

    let many: Vec<_> = (0..7)
        .map(|no| person("", &format!("a{no}@example.com")))
        .collect();
    let said = everybody(many.clone(), vec![priya()], false);
    assert_eq!(
        said.text,
        "All 8 can read it. Priya gets a separate copy, so nobody sees that Priya got it."
    );
    let said = everybody(vec![mateo()], vec![priya(), lena()], false);
    assert_eq!(
        said.text,
        "Only Mateo, Priya, Lena and you can read the text and files. Priya and Lena get separate copies, so nobody sees that they \
         got it."
    );
    // Two of the same first name are told apart.
    let other = person("Priya Shah", "priya.shah@example.org");
    let said = everybody(vec![priya(), other], vec![], false);
    assert_eq!(
        said.text,
        "Only Priya Raman, Priya Shah and you can read the text and files."
    );
}

#[test]
fn it_is_offered_with_a_way_to_be_left_alone() {
    let one = bar(ProtectionBar::Offer(vec![mateo()]));
    assert_eq!(one.text, "Mateo can read encrypted mail.");
    assert_eq!(acts(&one), [("encrypt", "Encrypt")]);
    assert_eq!(one.dismiss, "Don't encrypt this message");
    let text = |who| bar(ProtectionBar::Offer(who)).text;
    assert_eq!(
        text(vec![mateo(), lena()]),
        "Mateo and Lena can both read encrypted mail."
    );
    assert_eq!(
        text(vec![mateo(), lena(), priya()]),
        "Mateo, Lena and Priya can all read encrypted mail."
    );
    assert_eq!(
        text(vec![mateo(), lena(), priya(), paul()]),
        "All 4 can read encrypted mail."
    );
}

#[test]
fn a_missing_key_offers_to_look_or_to_send_it_readable() {
    let said = bar(ProtectionBar::Missing(vec![paul()]));
    assert_eq!(
        said.text,
        "my-mail has no key for Paul Novak, so Paul couldn't read this."
    );
    assert_eq!(
        acts(&said),
        [
            ("find", "Find a key…"),
            ("readable", "Send without encryption")
        ]
    );
    let nameless = person("", "paul.novak@example.com");
    assert_eq!(
        bar(ProtectionBar::Missing(vec![nameless])).text,
        "my-mail has no key for paul.novak@example.com, so they couldn't read this."
    );
    assert_eq!(
        bar(ProtectionBar::Missing(vec![
            paul(),
            lena(),
            mateo(),
            priya()
        ]))
        .text,
        "my-mail has no key for Paul Novak, Lena Fischer and 2 more, so they couldn't read this."
    );
}

#[test]
fn a_new_key_is_compared_or_taken_as_it_is() {
    let said = bar(ProtectionBar::AskFirst(vec![new(mateo(), "a1")]));
    assert_eq!(
        said.text,
        "Mateo has a new key that nobody has compared. If it isn't Mateo's, somebody else could read this."
    );
    assert_eq!(
        acts(&said),
        [
            ("compare", "Compare the key…"),
            ("new-keys", "Encrypt with it anyway")
        ]
    );
    let both = ProtectionBar::AskFirst(vec![new(mateo(), "a1"), new(lena(), "b2")]);
    assert_eq!(about(&both), Some(&mateo()));
    assert_eq!(new_keys(&both), ["a1", "b2"]);
    assert_eq!(new_keys(&ProtectionBar::Missing(vec![lena()])), [""; 0]);
    let said = bar(both);
    assert!(said.text.starts_with("Mateo and Lena have new keys"));
    assert_eq!(said.actions[1].1, "Encrypt with them anyway");
}

#[test]
fn the_side_with_fewer_people_is_named() {
    let both = |certificate, key| ProtectionBar::NoCommonWay { certificate, key };
    let what = both(vec![priya()], vec![mateo()]);
    assert_eq!(about(&what), Some(&priya()));
    assert_eq!(
        bar(what).text,
        "Priya has a certificate and Mateo a key. One message can't be encrypted for both, so write to them separately, or find a key \
         for Priya."
    );
    let what = both(vec![priya(), lena()], vec![mateo()]);
    assert_eq!(about(&what), Some(&mateo()));
    assert_eq!(
        bar(what).text,
        "Priya and Lena have certificates, Mateo has a key. One message can't be encrypted for both, so write to them separately, or \
         find a key for Mateo."
    );
    let what = both(vec![priya()], vec![]);
    assert_eq!(about(&what), Some(&priya()));
    assert_eq!(
        bar(what).text,
        "Priya has a certificate, and your account has a key. One message can't be encrypted for both."
    );
    let what = both(vec![], vec![mateo()]);
    assert_eq!(about(&what), Some(&mateo()));
    assert_eq!(
        bar(what).text,
        "Mateo has a key, and your account has a certificate. One message can't be encrypted for both."
    );
}

#[test]
fn our_own_key_says_what_it_needs() {
    let key = |why| bar(ProtectionBar::OwnKey(why));
    let locked = key(OwnKeyTrouble::StoreLocked);
    assert_eq!(
        locked.text,
        "To encrypt, my-mail needs your system's keyring, and it is locked."
    );
    assert_eq!(acts(&locked)[0], ("unlock-keyring", "Unlock…"));
    let none = key(OwnKeyTrouble::NoStore);
    assert_eq!(acts(&none)[0], ("again", "Try again"));
    assert_eq!(key(OwnKeyTrouble::Broken).text, PASSPHRASE_GONE);
    assert_eq!(
        key(OwnKeyTrouble::None).text,
        "This account has no key, so this can't be encrypted."
    );
    let over = |over, is_certificate| {
        key(OwnKeyTrouble::Over {
            over,
            is_certificate,
        })
        .text
    };
    let at = NOW / 1000 - 17 * DAY;
    let day = near_day(&calendar(NOW), at);
    assert_eq!(
        over(KeyOver::Ended(at), true),
        format!("Your certificate ended on {day}, so this can't be encrypted.")
    );
    let withdrawn = |when, is_unchecked| KeyOver::Withdrawn {
        when,
        is_retired: false,
        is_unchecked,
    };
    let text = over(withdrawn(Some(at), false), false);
    assert!(text.starts_with(&format!("Your key was withdrawn on {day}")));
    assert!(over(withdrawn(None, false), false).starts_with("Your key was withdrawn, so"));
    assert!(over(withdrawn(Some(at), true), false).contains("may have been withdrawn"));
    assert!(over(KeyOver::NotForMail, true).contains("isn't for mail"));

    // Only signed, it says so.
    let signed = WritingProtection {
        wanted: MailProtection::Signed,
        ..shown(ProtectionBar::OwnKey(OwnKeyTrouble::StoreLocked))
    };
    let said = of(&signed, &around()).bar;
    assert!(said.text.starts_with("To sign, "));
    assert_eq!(acts(&said)[1], ("readable", "Send without signing"));
    let not_here = WritingProtection {
        wanted: MailProtection::Signed,
        ..shown(ProtectionBar::NotHere)
    };
    let said = of(&not_here, &around()).bar;
    assert_eq!(
        said.text,
        "Encryption doesn't work on this computer, so this can't be signed."
    );
    assert_eq!(acts(&said)[1], ("readable", "Send without signing"));
    let silent = bar(ProtectionBar::KeysSilent);
    assert!(silent.text.ends_with("so this can't be signed."));
    assert_eq!(
        acts(&silent),
        [("again", "Try again"), ("readable", "Send without signing")]
    );
}

#[test]
fn a_mail_that_is_signed_by_itself_says_so() {
    let signs = WritingProtection {
        signs: true,
        wanted: MailProtection::Signed,
        ..shown(ProtectionBar::Nothing)
    };
    let face = of(&signs, &around());
    assert_eq!((face.mode, face.signs), ("signed", true));
    assert!(!of(&shown(ProtectionBar::Nothing), &around()).signs);
}

#[test]
fn a_wrong_passphrase_is_said_once_it_was_tried() {
    let ask = shown(ProtectionBar::OwnKey(OwnKeyTrouble::Ask(
        my_mail_core::keys::OwnKeyId::from_bytes([1; 16]),
    )));
    let with = |unlocking, attempts| {
        let around = Around {
            unlocking,
            attempts,
            ..around()
        };
        of(&ask, &around).bar
    };
    let before = with(Unlocking::Nothing, 0);
    assert!(before.asks && !before.busy && before.problem.is_empty());
    let tried = with(Unlocking::Waits, 1);
    assert!(tried.busy && tried.piece != before.piece);
    let refused = with(Unlocking::Refused, 1);
    assert_eq!(
        (refused.busy, refused.problem),
        (false, "That isn't the passphrase of this key.")
    );
}

#[test]
fn what_stops_it_says_why() {
    let large = bar(ProtectionBar::TooLarge);
    assert!(large.text.contains("Microsoft takes about 2 MB"));
    assert_eq!(acts(&large)[0], ("files", "Remove a file"));
    let elsewhere = Around {
        place: "iCloud",
        is_microsoft: false,
        ..Around::default()
    };
    let large = of(&shown(ProtectionBar::TooLarge), &elsewhere).bar;
    assert_eq!(large.text, "Too large to encrypt.");
    let there = of(&shown(ProtectionBar::ReadableStillThere), &elsewhere).bar;
    assert!(there.text.contains("still in Drafts at iCloud."));
    assert_eq!(acts(&there), []);
    assert_eq!(
        acts(&bar(ProtectionBar::AnswerGoesReadable)),
        [("encrypt", "Encrypt"), ("remove-quote", "Remove the quote")]
    );
    assert_eq!(
        bar(ProtectionBar::NotHere).text,
        "Encryption doesn't work on this computer, so this can't be encrypted."
    );
    assert_eq!(
        acts(&bar(ProtectionBar::NotSaved)),
        [("again", "Try again")]
    );
    assert_eq!(bar(ProtectionBar::Nothing), Said::default());
}

/// What the core said before the switch was pressed is not said of what it is now.
#[test]
fn the_switch_shows_what_was_pressed() {
    let before = WritingProtection {
        wanted: MailProtection::None,
        ..shown(ProtectionBar::Offer(vec![mateo()]))
    };
    let calendar = calendar(NOW);
    let next = face(
        &before,
        MailProtection::Encrypted,
        None,
        &around(),
        &calendar,
    );
    assert_eq!((next.mode, next.bar), ("encrypted", Said::default()));
}

#[test]
fn always_belongs_to_people_who_can_read_it() {
    let with = |people: &[(&str, bool)], always| {
        let people = people.iter().map(|(who, can)| ((*who).to_owned(), *can));
        let shown = WritingProtection {
            people: people.collect(),
            always,
            ..shown(ProtectionBar::Nothing)
        };
        of(&shown, &around()).can_always
    };
    assert!(!with(&[], false));
    assert!(with(&[("a@example.com", true)], false));
    assert!(!with(
        &[("a@example.com", true), ("b@example.com", false)],
        false
    ));
    // It can always be taken back.
    assert!(with(&[("b@example.com", false)], true));
}

#[test]
fn the_quote_says_what_became_of_it() {
    let quote = |notice| {
        let shown = WritingProtection {
            quote: notice,
            ..shown(ProtectionBar::Nothing)
        };
        of(&shown, &around()).quote
    };
    assert_eq!(quote(QuoteNotice::Nothing), Said::default());
    let asked = quote(QuoteNotice::IsItFrom);
    assert_eq!(asked.title, "Is this from Mateo?");
    assert_eq!(
        acts(&asked),
        [
            ("remove-quote", "Leave out the quote"),
            ("keep-quote", "Keep it")
        ]
    );
    let left_out = quote(QuoteNotice::LeftOutUncertain);
    assert!(
        left_out
            .text
            .contains("It isn't certain that Mateo wrote it")
    );
    assert_eq!(left_out.icon, "info");
    let closed = quote(QuoteNotice::LeftOutClosed);
    assert_eq!(
        closed.text,
        "The encrypted text was left out of your answer."
    );
    let readable = quote(QuoteNotice::LeftOutNoKey);
    assert!(readable.text.ends_with("this answer goes out readable."));
}

#[test]
fn chips_are_marked_only_when_it_is_to_be_encrypted() {
    let people = vec![
        ("priya.raman@example.com".to_owned(), true),
        ("paul.novak@example.com".to_owned(), false),
    ];
    let mut shown = WritingProtection {
        people,
        ..shown(ProtectionBar::Nothing)
    };
    let mark = |shown: &WritingProtection, who: &Recipient| Mark::of(shown, Some(who));
    assert_eq!(mark(&shown, &priya()).icon(), "lock");
    let missing = mark(&shown, &paul());
    assert_eq!(missing.icon(), "warning");
    assert_eq!(missing.spoken(), ", no key, can't read this encrypted");
    // Whom the core doesn't know yet, and what is no address.
    assert_eq!(mark(&shown, &lena()), Mark::None);
    assert_eq!(Mark::of(&shown, None), Mark::None);
    // A group is as good as the one who can't.
    assert_eq!(Mark::of_all(&shown, &[priya()]), Mark::CanRead);
    assert_eq!(Mark::of_all(&shown, &[priya(), lena()]), Mark::None);
    assert_eq!(
        Mark::of_all(&shown, &[lena(), paul(), priya()]),
        Mark::CanNot
    );
    assert_eq!(Mark::of_all(&shown, &[]), Mark::None);
    assert_eq!(
        Mark::CanNot.spoken_of_all(),
        ", somebody has no key and can't read this encrypted"
    );
    assert_eq!(
        Mark::CanRead.spoken_of_all(),
        ", everybody can read this encrypted"
    );
    assert_eq!(Mark::None.spoken_of_all(), "");
    shown.wanted = MailProtection::None;
    assert_eq!(mark(&shown, &paul()), Mark::None);
}

#[test]
fn every_button_has_a_name_of_its_own() {
    for act in Act::ALL {
        assert_eq!(Act::of(act.name()), Some(act));
    }
    assert_eq!(Act::of("send"), None);
    for mode_name in ["none", "signed", "encrypted"] {
        assert_eq!(mode_of(mode_name).map(mode), Some(mode_name));
    }
}
