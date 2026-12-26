use my_mail_core::keys::OwnKeyId;
use my_mail_core::protection::{ProtectionDetails, Signer};
use my_mail_core::{AccountId, FolderRole, TextBody};
use my_mail_store::{KeyName, KeyRef};

use super::super::message_text::tests::{message, who};
use super::super::when::tests::{NOW, calendar};
use super::*;

/// 1 December 2026, noon.
const FIRST: i64 = 1_796_126_400;
const DAY: i64 = 86_400;

fn from(name: &str, address: &str) -> ReadMessage {
    let mut message = message(1, AccountId::random(), 0);
    message.from = Some(who(name, address));
    ReadMessage {
        message,
        to: vec![
            who("Alex Morgan", "alex@example.com"),
            who("Lena Fischer", "lena@example.org"),
        ],
        cc: Vec::new(),
        folder_role: FolderRole::Inbox,
        open: true,
        own: vec!["alex@example.com".to_owned()],
        name_claims: None,
        pictures_allowed: false,
        can_always_show_pictures: true,
    }
}

fn mateo() -> ReadMessage {
    from("Mateo Ruiz", "mateo@example.org")
}

#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
struct Case {
    read: ReadMessage,
    view: ProtectionView,
    has_pictures: bool,
    is_later: bool,
    is_still_locked: bool,
    offline: bool,
}

impl Case {
    fn new(view: ProtectionView) -> Self {
        Self {
            read: mateo(),
            view,
            has_pictures: false,
            is_later: false,
            is_still_locked: false,
            offline: false,
        }
    }

    fn said(&self) -> Protected {
        let accounts = [
            ("Club".to_owned(), "alex@example.net".to_owned()),
            ("Work".to_owned(), "alex@example.com".to_owned()),
        ];
        protected(
            &self.view,
            &Around {
                read: &self.read,
                calendar: &calendar(NOW),
                has_pictures: self.has_pictures,
                is_later: self.is_later,
                is_still_locked: self.is_still_locked,
                offline: self.offline,
                accounts: &accounts,
            },
        )
    }
}

fn signed(mark: SignatureMark, notice: Option<ProtectionNotice>) -> ProtectionView {
    ProtectionView {
        signature: Some(mark),
        notice,
        details: ProtectionDetails {
            kind: Some(KeyKind::OpenPgp),
            ..ProtectionDetails::default()
        },
        ..ProtectionView::default()
    }
}

fn closed(notice: ProtectionNotice) -> ProtectionView {
    ProtectionView {
        encryption: Some(EncryptionMark::Whole),
        notice: Some(notice),
        is_closed: true,
        ..ProtectionView::default()
    }
}

fn good(who: &str, how: HowKnown, looked_up: LookedUp) -> SignatureMark {
    SignatureMark::SignedBy {
        who: who.to_owned(),
        how,
        looked_up,
    }
}

fn certificate(name: &str) -> Signer {
    Signer {
        key: KeyRef::smime(b"key", b"certificate"),
        fingerprint: String::new(),
        name: name.to_owned(),
        addresses: vec!["mateo@example.org".to_owned()],
        issuer: "Example Ltd".to_owned(),
        until: Some(1_835_784_000),
    }
}

fn open_pgp(address: &str) -> Signer {
    Signer {
        key: KeyRef::openpgp(KeyName::new(&[7; 20]).expect("a name")),
        fingerprint: "7C4109AED2F855B3E6102B9D84CAF13760DEA952".to_owned(),
        name: String::new(),
        addresses: vec![address.to_owned()],
        issuer: String::new(),
        until: None,
    }
}

fn with_certificate(mark: SignatureMark, notice: Option<ProtectionNotice>) -> ProtectionView {
    let mut view = signed(mark, notice);
    view.details.kind = Some(KeyKind::Smime);
    view.details.signer = Some(certificate("Mateo Ruiz García"));
    view
}

fn texts(said: &Protected) -> Vec<&str> {
    said.lines.iter().map(|line| line.text.as_str()).collect()
}

fn buttons(notice: &NoticeFace) -> Vec<&str> {
    notice
        .buttons
        .iter()
        .map(|button| button.text.as_str())
        .collect()
}

fn marks(said: &Protected) -> Vec<(&str, Tone, &str)> {
    let marks = said.marks.iter();
    marks
        .map(|mark| (mark.icon, mark.tone, mark.text.as_str()))
        .collect()
}

#[test]
fn an_ordinary_message_says_nothing() {
    assert_eq!(
        Case::new(ProtectionView::default()).said(),
        Protected::default()
    );
}

#[test]
fn encrypted_and_signed_by_a_certificate() {
    let mark = good("mateo@example.org", HowKnown::Certified, LookedUp::NotYet);
    let mut view = with_certificate(mark, None);
    view.encryption = Some(EncryptionMark::Whole);
    view.details.can_look_up = true;
    let mut case = Case::new(view);
    let said = case.said();
    assert_eq!(
        marks(&said),
        [
            ("lock", Tone::Plain, "Encrypted"),
            ("check", Tone::Plain, "Signed by Mateo Ruiz García"),
        ]
    );
    // Not everything was looked up: "in order" is not said.
    assert_eq!(said.marks[1].spoken, "Signed by Mateo Ruiz García");
    assert_eq!(said.title, "Encrypted, and signed by Mateo Ruiz García");
    assert_eq!(
        texts(&said),
        [
            "Only you, Lena Fischer and Mateo can read the text and the files.",
            "Who wrote to whom, and when, can still be seen by the mail servers.",
            "It comes from mateo@example.org and wasn't changed on the way.",
            "Whether the certificate was withdrawn wasn't looked up, because opening a message asks nobody.",
        ]
    );
    let look = said.lines[3].button.clone().expect("a button");
    assert_eq!((look.act, look.text.as_str()), (Act::LookUp, "Look it up"));
    assert_eq!(look.tip, "Asks Example Ltd's authority over the internet.");
    assert_eq!(
        said.foot,
        "Certificate from Example Ltd, until 4 March 2028 · S/MIME"
    );
    assert_eq!(said.notice, None);

    // It was asked, and nobody answered.
    case.view.details.is_look_up_failed = true;
    let failed = |case: &Case| case.said().lines[3].text.clone();
    assert_eq!(
        failed(&case),
        "Couldn't check whether the certificate was withdrawn."
    );
    case.offline = true;
    assert_eq!(
        failed(&case),
        "Couldn't check whether the certificate was withdrawn: offline."
    );

    // It was asked, and it is in order.
    let mark = good(
        "mateo@example.org",
        HowKnown::Certified,
        LookedUp::NotWithdrawn,
    );
    case.view.signature = Some(mark);
    case.view.details.looked_up_at = Some(Timestamp::from_unix_millis(NOW - 1_140_000));
    let said = case.said();
    assert_eq!(
        said.marks[1].spoken,
        "Signed by Mateo Ruiz García, in order"
    );
    assert_eq!(
        said.lines[3].text,
        "Not withdrawn, looked up today at 09:41."
    );
}

#[test]
fn who_signed_is_never_the_name_the_message_gives() {
    let mark = good("mateo@example.org", HowKnown::Compared, LookedUp::Nowhere);
    let mut case = Case::new(signed(mark, None));
    case.read = from("Your Bank", "mateo@example.org");
    assert_eq!(case.said().marks[0].text, "Signed by mateo@example.org");
    // A certificate without a name says the address too.
    let mark = good("mateo@example.org", HowKnown::Certified, LookedUp::Nowhere);
    case.view = with_certificate(mark, None);
    case.view.details.signer = Some(certificate(" "));
    assert_eq!(case.said().marks[0].text, "Signed by mateo@example.org");
}

#[test]
fn a_name_that_is_another_address_is_not_used() {
    let mut case = Case::new(signed(
        SignatureMark::NewKey,
        Some(ProtectionNotice::KeyChanged { until: None }),
    ));
    case.read = from("pay@bank.example", "mateo@example.org");
    case.read.name_claims = Some("pay@bank.example".to_owned());
    let title = case.said().notice.expect("a notice").title;
    assert_eq!(title, "mateo@example.org's key has changed");
    case.read.message.from = None;
    let title = case.said().notice.expect("a notice").title;
    assert_eq!(title, "The sender's key has changed");
}

#[test]
fn names_can_t_break_a_line_or_turn_it_round() {
    let mut view = with_certificate(
        good("m@example.org", HowKnown::Certified, LookedUp::Nowhere),
        None,
    );
    view.details.signer = Some(certificate("Mateo\u{202e}\nRuiz"));
    view.other_sender = Some("p\u{202e}\r\nq@example.net".to_owned());
    let said = Case::new(view).said();
    assert_eq!(said.marks[0].text, "Signed by Mateo Ruiz");
    assert_eq!(
        said.other_sender,
        "Inside, this message names another sender: p  q@example.net."
    );
}

#[test]
fn a_signed_message_with_pictures_from_the_internet() {
    let mark = good("mateo@example.org", HowKnown::Compared, LookedUp::Nowhere);
    let mut case = Case::new(signed(mark, None));
    case.has_pictures = true;
    let said = case.said();
    assert_eq!(
        marks(&said),
        [("info", Tone::Plain, "Signed, without the pictures")]
    );
    assert_eq!(
        said.lines[1].text,
        "Mateo signed the text. The pictures came from the internet just now and aren't part of it, so anybody could have changed them."
    );
    // The worse mark stays.
    case.view.signature = Some(SignatureMark::DoesNotMatch);
    assert_eq!(case.said().marks[0].text, "Signature doesn't match");
}

#[test]
fn every_doubtful_signature_has_its_mark_and_its_reason() {
    use SignatureMark as S;
    let alike = "Treat it like a message without a signature.";
    let plain = Tone::Plain;
    let warning = Tone::Warning;
    let cases = [
        (S::NotCompared { is_first: true }, "key", plain, "Signed, key not checked", "Nobody has compared this key yet.".to_owned()),
        (S::NotCompared { is_first: false }, "key", plain, "Signed, key not checked",
         "The same key as in earlier messages from Mateo. That it is Mateo's only comparing shows.".to_owned()),
        (S::KeyNotKnown, "key", plain, "Signed, key not known",
         format!("my-mail doesn't have the key this was signed with, so it can't tell who signed it. {alike}")),
        (S::NotTheirKey, "warning", Tone::Negative, "Not Mateo's key", "You found that this key isn't Mateo's.".to_owned()),
        (S::ForSomebodyElse, "warning", warning, "Signed for somebody else",
         "The signature fits, but it names the keys it was made for, and none of them is yours.".to_owned()),
        (S::PerhapsWithdrawn, "warning", warning, "Key may be withdrawn", "Withdrawn in somebody else's name, not checked.".to_owned()),
        (S::Doubtful(Doubt::Untrusted), "key", plain, "Signed, key not checked", "Nobody known vouches for this certificate.".to_owned()),
        (S::Doubtful(Doubt::Ended), "warning", warning, "Signed with a key that had ended",
         "Mateo's key had ended before this was signed. If it matters, ask Mateo, by phone and not by answering.".to_owned()),
        (S::Doubtful(Doubt::WithdrawnUnsafe(Some(FIRST + DAY))), "warning", warning, "Signed with a withdrawn key",
         "It was withdrawn on 2 December. Somebody else may have it, so this signature doesn't count. Ask Mateo, by phone and not by \
          answering.".to_owned()),
        (S::Doubtful(Doubt::WithdrawnUnsafe(None)), "warning", warning, "Signed with a withdrawn key",
         "Mateo has withdrawn it. Somebody else may have it, so this signature doesn't count. Ask Mateo, by phone and not by \
          answering.".to_owned()),
        (S::Doubtful(Doubt::WithdrawnRetired(Some(FIRST + DAY))), "warning", warning, "Signed with a withdrawn key",
         "It was withdrawn on 2 December, because Mateo no longer uses it, and this was signed after that. Ask Mateo, by phone and not \
          by answering.".to_owned()),
        (S::Doubtful(Doubt::WithdrawnRetired(None)), "warning", warning, "Signed with a withdrawn key",
         "It was withdrawn, because Mateo no longer uses it, and this was signed after that. Ask Mateo, by phone and not by \
          answering.".to_owned()),
        (S::NotChecked(NotKnown::TooWeak), "warning", warning, "Signature can't be checked",
         format!("It was signed in an old way that can be forged today. {alike}")),
        (S::NotChecked(NotKnown::NotSupported), "warning", warning, "Signature can't be checked",
         format!("It was signed in a way my-mail doesn't know. {alike}")),
        (S::NotChecked(NotKnown::Damaged), "warning", warning, "Signature can't be checked",
         format!("The signature is damaged. {alike}")),
        (S::NotChecked(NotKnown::TooLarge), "warning", warning, "Signature can't be checked",
         format!("The message is too large for my-mail to check its signature. {alike}")),
        (S::NotChecked(NotKnown::NotHere), "warning", warning, "Signature can't be checked",
         format!("Encryption doesn't work on this computer, and without it no signature can be checked. {alike}")),
    ];
    for (mark, icon, tone, words, reason) in cases {
        let said = Case::new(signed(mark.clone(), None)).said();
        assert_eq!(marks(&said), [(icon, tone, words)], "{mark:?}");
        assert_eq!(said.lines[0].text, reason, "{mark:?}");
        assert!(!said.marks[0].spoken.contains("in order"), "{mark:?}");
        assert_eq!(said.title, words);
    }
}

#[test]
fn what_a_doubtful_signature_leads_to() {
    let first = |mark: SignatureMark| Case::new(signed(mark, None)).said().lines[0].button.clone();
    let trust = first(SignatureMark::Doubtful(Doubt::Untrusted)).expect("a button");
    assert_eq!(
        (trust.act, trust.text.as_str()),
        (Act::TrustCompany, "Trust your company's certificate…")
    );
    assert_eq!(first(SignatureMark::Doubtful(Doubt::Ended)), None);
    let find = first(SignatureMark::KeyNotKnown).expect("a button");
    assert_eq!(
        (find.act, find.text.as_str()),
        (Act::FindKey, "Find a key…")
    );
    let settings = first(SignatureMark::NotChecked(NotKnown::NotHere)).expect("a button");
    assert_eq!(settings.act, Act::Settings);
    assert_eq!(first(SignatureMark::NotChecked(NotKnown::Damaged)), None);
}

#[test]
fn a_key_that_ended_or_was_withdrawn_names_the_day_and_with_a_certificate_who_withdrew_it() {
    let mut view = with_certificate(SignatureMark::Doubtful(Doubt::Ended), None);
    view.details.signer.as_mut().expect("a signer").until = Some(FIRST);
    assert_eq!(
        Case::new(view).said().lines[0].text,
        "Mateo's certificate ended on 1 December, and this was signed after that. If it matters, ask Mateo, by phone and not by \
         answering."
    );
    let since = Some(FIRST + DAY);
    let mark = SignatureMark::Doubtful(Doubt::WithdrawnUnsafe(since));
    let notice = ProtectionNotice::Withdrawn {
        since,
        is_retired: false,
    };
    let said = Case::new(with_certificate(mark, Some(notice))).said();
    let notice = said.notice.expect("a notice");
    assert_eq!(notice.title, "Mateo's certificate was withdrawn");
    assert!(notice.text.starts_with(
        "The certificate was withdrawn by Example Ltd on 2 December. Somebody else may have it"
    ));
}

#[test]
fn a_key_nobody_compared_says_so_in_the_details() {
    let not_compared = "Nobody has compared this key yet.";
    for mark in [
        SignatureMark::ForSomebodyElse,
        SignatureMark::PerhapsWithdrawn,
    ] {
        let mut case = Case::new(signed(mark, None));
        assert_eq!(texts(&case.said())[1..], [not_compared]);
        case.view.details.is_compared = true;
        assert_eq!(case.said().lines.len(), 1);
    }
}

#[test]
#[allow(clippy::too_many_lines)] // One list of notices.
fn the_notices_over_a_signed_message() {
    use ProtectionNotice as N;
    let key = SignatureMark::NewKey;
    let since = Some(FIRST + DAY);
    let until = Some(Timestamp::from_unix_millis((FIRST + 2 * DAY) * 1000));
    let cases = [
        (
            N::FirstKey,
            "key",
            Tone::Plain,
            "",
            "This is the first signed message from Mateo. Compare the key once, and my-mail tells you if it ever changes.",
            vec!["Compare the key…", "Later"],
        ),
        (
            N::KeyChanged { until },
            "warning",
            Tone::Warning,
            "Mateo's key has changed",
            "Until 3 December Mateo used another key, which you had compared. Ask them, by phone and not by answering, before you trust \
          this message.",
            vec!["Compare the key…", "Show both keys"],
        ),
        (
            N::Changed { is_by_sender: true },
            "warning",
            Tone::Warning,
            "This is not exactly what was signed",
            "The message was changed after Mateo signed it. A mailing list that adds a footer does that, and so does somebody who tampers \
          with it.",
            vec!["What does this mean?"],
        ),
        (
            N::Changed {
                is_by_sender: false,
            },
            "warning",
            Tone::Warning,
            "This is not exactly what was signed",
            "The message was changed after it was signed. A mailing list that adds a footer does that, and so does somebody who tampers \
          with it.",
            vec!["What does this mean?"],
        ),
        (
            N::OtherSigner(vec!["p.raman@example.net".to_owned()]),
            "warning",
            Tone::Negative,
            "The sender and the signature don't match",
            "It says it is from Mateo Ruiz, but the signature belongs to p.raman@example.net. Don't answer, pay or open files before you \
          have asked Mateo.",
            vec!["Move to Junk", "Show the key"],
        ),
        (
            N::NotTheirKey,
            "warning",
            Tone::Negative,
            "This isn't Mateo's key",
            "You compared it, and it wasn't the one Mateo has. Somebody else may be writing in Mateo's name. Don't answer, pay or open \
          files before you have asked Mateo.",
            vec!["Move to Junk", "Compare again…"],
        ),
        (
            N::ForSomebodyElse,
            "warning",
            Tone::Warning,
            "",
            "This was signed for somebody else, not for you.",
            vec!["What does this mean?", "Show the key"],
        ),
        (
            N::PerhapsWithdrawn,
            "warning",
            Tone::Warning,
            "Mateo's key may have been withdrawn",
            "Somebody Mateo allowed to withdraw it seems to have done so. Their key isn't on this computer, so my-mail can't check it: it \
          may be true, or made up. Until then this signature doesn't count. Ask Mateo, by phone and not by answering.",
            vec!["Add a key from a file…", "Show the key"],
        ),
        (
            N::Withdrawn {
                since,
                is_retired: true,
            },
            "warning",
            Tone::Warning,
            "Mateo's key was withdrawn",
            "It was withdrawn on 2 December, because Mateo no longer uses it, and this was signed after that. Ask Mateo, by phone and not \
          by answering.",
            vec!["Show the key"],
        ),
    ];
    for (notice, icon, tone, title, text, words) in cases {
        let mut case = Case::new(signed(key.clone(), Some(notice.clone())));
        // Of a key that isn't at hand nothing is offered.
        let without = case.said().notice.expect("a notice");
        let about_the_key = ["Compare", "Show"];
        assert!(!buttons(&without).iter().any(|words| {
            let mut starts = about_the_key.iter();
            starts.any(|start| words.starts_with(start))
        }));
        case.view.details.signer = Some(open_pgp("p.raman@example.net"));
        let said = case.said().notice.expect("a notice");
        assert_eq!((said.icon, said.tone), (icon, tone), "{notice:?}");
        assert_eq!(said.title, title);
        assert_eq!(said.text, text);
        assert_eq!(buttons(&said), words);
    }
}

/// The link beside the kind at the foot names whoever the key says it belongs to.
#[test]
fn the_key_is_named_as_whose_it_says_it_is() {
    let mut case = Case::new(with_certificate(SignatureMark::SomebodyElse, None));
    let link = |case: &Case| {
        let link = case.said().link.expect("a link");
        assert_eq!(link.act, Act::ShowKey);
        link.text
    };
    assert_eq!(link(&case), "Mateo's certificate", "it bears his address");
    case.read = from("Mateo Ruiz", "mateo@example.net");
    assert_eq!(link(&case), "Mateo Ruiz García's certificate");
    let key = signed_key(&case.view, &case.read).expect("a key");
    assert_eq!(key.address, "mateo@example.net", "compared for the sender");
    case.view.details.signer = Some(open_pgp("p.raman@example.net"));
    assert_eq!(link(&case), "p.raman@example.net's key");
    case.view.details.signer = Some(open_pgp(" "));
    assert_eq!(link(&case), "Key");
    // A key has the domain as the network writes it.
    case.view.details.signer = Some(open_pgp("mateo@xn--mnchen-3ya.example"));
    case.read = from("Mateo Ruiz", "Mateo@m\u{fc}nchen.example");
    assert_eq!(link(&case), "Mateo's key");
    case.read = from("Mateo Ruiz", "mateo@munchen.example");
    assert_eq!(link(&case), "mateo@xn--mnchen-3ya.example's key");
    case.view.details.signer = None;
    assert_eq!(case.said().link, None);
}

#[test]
fn a_key_that_was_seen_before_can_be_compared_from_the_details() {
    let mark = SignatureMark::NotCompared { is_first: false };
    let said = Case::new(with_certificate(mark, None)).said();
    let button = said.lines[0].button.as_ref().expect("a button");
    assert_eq!(
        (button.act, button.text.as_str()),
        (Act::Compare, "Compare the certificate…")
    );
}

#[test]
fn signed_for_somebody_else_names_the_sender_only_when_the_key_is_his() {
    let notice = Some(ProtectionNotice::ForSomebodyElse);
    let mut case = Case::new(with_certificate(SignatureMark::ForSomebodyElse, notice));
    let text = |case: &Case| case.said().notice.expect("a notice").text;
    assert!(
        text(&case).starts_with("Mateo signed this for somebody else, not for you. Somebody may")
    );
    case.read = from("Mateo Ruiz", "mateo@example.net");
    assert_eq!(
        text(&case),
        "This was signed for somebody else, not for you."
    );
    case.view.details.signer = Some(open_pgp("mateo@xn--mnchen-3ya.example"));
    case.read = from("Mateo Ruiz", "mateo@m\u{fc}nchen.example");
    assert!(text(&case).starts_with("Mateo signed this for somebody else"));
}

#[test]
fn a_notice_that_was_put_off_is_gone_and_the_mark_stays() {
    let mut case = Case::new(signed(
        SignatureMark::NotCompared { is_first: true },
        Some(ProtectionNotice::FirstKey),
    ));
    case.is_later = true;
    let said = case.said();
    assert_eq!((said.notice, said.marks.len()), (None, 1));
}

#[test]
#[allow(clippy::too_many_lines)] // One list of notices.
fn why_a_message_stays_closed() {
    use CannotOpen as C;
    use ProtectionNotice as N;
    let info = ("info", Tone::Plain);
    let warning = ("warning", Tone::Warning);
    let ask = "Ask Mateo to send it again";
    let shut = "This message can't be opened";
    let cases = [
        (
            N::KeyringLocked,
            ("lock", Tone::Plain),
            "Unlock your keyring to read this",
            "Your system's keyring keeps",
            vec!["Unlock…"],
        ),
        (
            N::KeyringMissing,
            info,
            "This message can't be opened now",
            "The passphrase of your key is in",
            vec!["Try again"],
        ),
        (
            N::PassphraseGone,
            warning,
            "Your key can't be unlocked",
            "Its passphrase is no longer",
            vec!["Bring in a key…"],
        ),
        (
            N::NoKey,
            info,
            "This message can't be read here",
            "It was encrypted for a key that isn't",
            vec!["Bring in a key…", ask],
        ),
        (
            N::PartElsewhere,
            info,
            "This message can't be read here",
            "It was encrypted for a part of",
            vec!["Bring in a key…"],
        ),
        (
            N::Damaged,
            warning,
            "",
            "The message is damaged and can't be opened.",
            vec!["Save as file…", ask],
        ),
        (
            N::CannotOpen(C::NoIntegrity),
            warning,
            shut,
            "It was encrypted in an old way",
            vec![ask],
        ),
        (
            N::CannotOpen(C::SharedPassphrase),
            info,
            shut,
            "It was encrypted with a passphrase",
            vec![ask],
        ),
        (
            N::CannotOpen(C::OnlyGnuPg),
            info,
            shut,
            "It was made in a way only GnuPG",
            vec!["Save as file…", ask],
        ),
        (
            N::CannotOpen(C::Unsupported),
            info,
            shut,
            "It was encrypted in a way",
            vec!["Save as file…", ask],
        ),
        (
            N::CannotOpen(C::TooLarge),
            info,
            shut,
            "It is too large",
            vec!["Save as file…", ask],
        ),
        (
            N::CannotOpen(C::TooDeep),
            warning,
            shut,
            "It is encrypted many times over",
            vec![],
        ),
        (
            N::CannotOpen(C::NotHere),
            warning,
            "This message can't be opened now",
            "Encryption doesn't work on this computer.",
            vec!["Try again", "Encryption settings…"],
        ),
    ];
    for (notice, sign, title, start, words) in cases {
        let said = Case::new(closed(notice.clone())).said();
        assert_eq!(marks(&said), [("lock", Tone::Plain, "Encrypted")]);
        let said = said.notice.expect("a notice");
        assert_eq!((said.icon, said.tone), sign, "{notice:?}");
        assert_eq!(said.title, title);
        assert!(said.text.starts_with(start), "{}", said.text);
        assert_eq!(buttons(&said), words);
        assert!(!words.iter().any(|word| word.contains("anyway")));
    }
    let mut case = Case::new(closed(N::KeyringLocked));
    case.is_still_locked = true;
    let text = case.said().notice.expect("a notice").text;
    assert_eq!(
        text,
        "Still locked. The message stays closed until you unlock the keyring."
    );
}

#[test]
fn the_passphrase_is_asked_for() {
    let key = OwnKeyId::from_bytes([7; 16]);
    let of = |is_wrong| {
        let view = closed(ProtectionNotice::Unlock { key, is_wrong });
        Case::new(view).said().notice.expect("a notice")
    };
    let asked = of(false);
    assert!(asked.asks && asked.problem.is_empty());
    assert_eq!(asked.title, "Unlock your key to read this");
    assert_eq!(of(true).problem, "That isn't the passphrase of this key.");
}

fn choice(number: u8, address: &str, is_used: bool) -> KeyChoice {
    KeyChoice {
        key: OwnKeyId::from_bytes([number; 16]),
        address: Some(address.to_owned()),
        is_used,
        made: Some(FIRST + 2 * DAY),
        until: (!is_used).then_some(1_777_636_800),
        fingerprint: format!("{:0<36}{number:04}", "7C41"),
    }
}

#[test]
fn which_key_the_message_is_for() {
    let choices = vec![
        choice(1, "alex@example.net", true),
        choice(2, "alex@example.net", false),
        choice(3, "alex@example.org", true),
    ];
    let of = |choices: &[KeyChoice], tried: &[u8]| {
        let tried = tried
            .iter()
            .map(|one| OwnKeyId::from_bytes([*one; 16]))
            .collect();
        let choices = choices.to_vec();
        Case::new(closed(ProtectionNotice::WhichKey { choices, tried }))
            .said()
            .notice
            .expect("a notice")
    };
    let asked = of(&choices, &[]);
    assert_eq!(
        asked.text,
        "This message doesn't say which of your keys it is for. Which one should my-mail try?"
    );
    let lines: Vec<_> = asked
        .choices
        .iter()
        .map(|one| (one.name.as_str(), one.note.as_str(), one.groups.as_str()))
        .collect();
    assert_eq!(
        lines,
        [
            ("Club · alex@example.net", "Made on 3 December 2026", ""),
            ("Club · alex@example.net", "Older key, until 1 May 2026", ""),
            ("alex@example.org", "Made on 3 December 2026", ""),
        ]
    );
    assert_eq!((asked.chosen, asked.buttons.len()), (0, 0));

    let next = of(&choices, &[1]);
    assert_eq!(
        next.text,
        "It didn't open with this key. It may be for another one, or damaged."
    );
    assert_eq!(
        (next.chosen, next.choices[0].note.as_str()),
        (1, "Made on 3 December 2026 · Tried")
    );

    let none = of(&choices, &[1, 2, 3]);
    assert_eq!(
        none.text,
        "None of these keys opened it. It may be damaged."
    );
    assert_eq!(
        (buttons(&none), none.choices.len()),
        (vec!["Bring in a key…"], 3)
    );

    // Two that read alike have their letters too.
    let alike = of(
        &[
            choice(1, "alex@example.net", true),
            choice(4, "alex@example.net", true),
        ],
        &[],
    );
    assert_eq!(
        [&*alike.choices[0].groups, &*alike.choices[1].groups],
        ["0000 0001", "0000 0004"]
    );
}

#[test]
fn a_protected_part_says_what_it_is() {
    let body = TextBody {
        text: "The code".to_owned(),
        quotes: Vec::new(),
        links: Vec::new(),
    };
    let frame = |is_signed, state| ProtectedFrame {
        part: "2".to_owned(),
        is_signed,
        state,
        files: Vec::new(),
    };
    let mut view = ProtectionView {
        encryption: Some(EncryptionMark::Partly),
        ..ProtectionView::default()
    };
    view.frames = vec![
        frame(false, FrameState::Text(body.clone())),
        frame(true, FrameState::Text(body)),
        frame(false, FrameState::Asks),
        frame(false, FrameState::Closed(ProtectionNotice::NoKey)),
        frame(
            false,
            FrameState::Closed(ProtectionNotice::Unlock {
                key: OwnKeyId::from_bytes([1; 16]),
                is_wrong: false,
            }),
        ),
    ];
    let said = Case::new(view).said();
    assert_eq!(marks(&said), [("lock", Tone::Plain, "Partly encrypted")]);
    // What is outside isn't said to be protected.
    assert_eq!(texts(&said), Vec::<&str>::new());
    let headings: Vec<_> = said.frames.iter().map(|frame| frame.heading).collect();
    let part = "Encrypted part";
    assert_eq!(
        headings,
        ["Encrypted part · not signed", part, part, part, part]
    );
    assert_eq!(said.frames[0].text, "The code");
    let open = said.frames[2].button.clone().expect("a button");
    assert_eq!((open.act, open.text.as_str()), (Act::OpenPart, "Open it"));
    let shut = said.frames[3].notice.clone().expect("a notice");
    assert_eq!(shut.title, "");
    assert!(
        shut.text
            .starts_with("It was encrypted for a key that isn't on this computer.")
    );
    assert!(
        said.frames[4]
            .notice
            .as_ref()
            .is_some_and(|notice| notice.asks && !notice.title.is_empty())
    );
}

/// It is in no folder that it could be moved out of, and whose it is nobody knows but by the addresses.
#[test]
fn a_message_that_is_a_file_is_not_moved_and_may_be_to_any_account() {
    let mark = SignatureMark::SomebodyElse;
    let notice = ProtectionNotice::OtherSigner(vec!["p.raman@example.net".to_owned()]);
    let mut view = signed(mark, Some(notice));
    view.encryption = Some(EncryptionMark::Whole);
    view.details.signer = Some(open_pgp("p.raman@example.net"));
    let mut case = Case::new(view);
    case.read.own = Vec::new();
    // Above every number of the store.
    case.read.message.id = my_mail_core::MessageId::from_raw(i64::MAX - 1).expect("a number");
    assert!(is_from_file(case.read.message.id));
    let said = case.said();
    assert_eq!(buttons(&said.notice.expect("a notice")), ["Show the key"]);
    assert_eq!(
        said.lines[0].text,
        "Only you, Lena Fischer and Mateo can read the text and the files."
    );
    case.view.notice = Some(ProtectionNotice::NotTheirKey);
    let notice = case.said().notice.expect("a notice");
    assert_eq!(buttons(&notice), ["Compare again…"]);
}

#[test]
fn who_can_read_it_is_not_endless() {
    let mut view = closed(ProtectionNotice::NoKey);
    view.notice = None;
    let mut case = Case::new(view);
    case.read.cc = (0..9)
        .map(|no| who(&format!("Person {no}"), &format!("p{no}@example.org")))
        .collect();
    assert_eq!(
        case.said().lines[0].text,
        "Only you, Lena Fischer, Person 0, Person 1, Person 2 and 7 more can read the text and the files."
    );
    // One's own message to oneself.
    case.read = from("Alex Morgan", "alex@example.com");
    case.read.to.truncate(1);
    assert_eq!(
        case.said().lines[0].text,
        "Only you can read the text and the files."
    );
}

#[test]
fn every_button_has_a_name_of_its_own() {
    let mut ids: Vec<_> = Act::ALL.iter().map(|act| act.id()).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), Act::ALL.len());
}
