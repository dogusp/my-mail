//! Reading messages as mail programs write them, and refusing what none of them writes.
#![allow(clippy::unwrap_used)]

mod common;

use common::{
    AUTHENTICATED, CONTENT, DATA, ENVELOPED, Form, MARA, OSKAR, Person, SIGNED, cbc, curve, der,
    enveloped, gcm, message, open, point, rsa,
};
use my_mail_cms_envelope::{Cipher, Envelope, KeyHeader, Owner, Refused, Way, wrapped_key};
use proptest::prelude::*;

const FORMS: [Form; 2] = [Form::Whole, Form::Streamed];

fn owner(person: &Person) -> Owner {
    Owner::of_certificate(&person.certificate()).unwrap()
}

fn header(message: &[u8], person: &Person) -> Result<Option<KeyHeader>, Refused> {
    Envelope::read(message)?.for_owner(&owner(person))
}

/// The encrypted key of an entry.
fn key(header: &KeyHeader) -> &[u8] {
    match &header.way {
        Way::Rsa { key, .. } | Way::Curve { key, .. } => key,
    }
}

/// The one a header names when it is written again.
const ONCE: Person = Person {
    issuer: b"",
    serial: &[0],
    key_id: Some(b"once"),
};

#[test]
fn a_message_is_the_same_however_it_was_written() {
    let entries = [
        rsa(&OSKAR.by_number(), &[1; 256]),
        rsa(&MARA.by_number(), &[2; 256]),
    ];
    let [whole, streamed] = FORMS.map(|form| enveloped(form, &entries));
    for bytes in [&whole, &streamed] {
        let envelope = Envelope::read(bytes).unwrap();
        assert_eq!(envelope.content().joined(), CONTENT);
        // As often as one likes.
        assert_eq!(envelope.content().flatten().count(), CONTENT.len());
        assert_eq!(envelope.content_header().cipher, Cipher::Aes256Cbc);
        assert_eq!(envelope.content_header().start, [7; 16]);
        assert_eq!(envelope.content_header().seal, None);
    }
    assert_eq!(header(&whole, &MARA), header(&streamed, &MARA));
    assert_eq!(key(&header(&whole, &MARA).unwrap().unwrap()), [2; 256]);
    assert_eq!(key(&header(&whole, &OSKAR).unwrap().unwrap()), [1; 256]);
}

/// Two bytes of mail for each empty piece: somebody could fill a message with millions of them.
#[test]
fn a_content_in_more_pieces_than_any_program_writes_is_refused() {
    let with = |empty: usize| {
        let pieces = [[4, 0].repeat(empty), der(4, &[CONTENT])].concat();
        let content = open(0xa0, &[&pieces]);
        let content = open(0x30, &[&der(6, &[DATA]), &cbc(), &content]);
        let entries = der(0x31, &[&rsa(&MARA.by_number(), &[2; 256])]);
        let inner = open(0x30, &[&[2, 1, 2], &entries, &content]);
        open(0x30, &[&der(6, &[ENVELOPED]), &open(0xa0, &[&inner])])
    };
    let most = with(999_999);
    assert_eq!(Envelope::read(&most).unwrap().content().joined(), CONTENT);
    let more = with(1_000_000);
    assert_eq!(Envelope::read(&more).map(|_| ()), Err(Refused::TooLarge));
}

#[test]
fn a_reader_is_found_by_number_and_by_key_in_both_kinds_of_entry() {
    let wrapped = [3; 40];
    for entry in [
        rsa(&MARA.by_number(), &[2; 256]),
        rsa(&MARA.by_key(0x80), &[2; 256]),
        curve(&[OSKAR.by_number(), MARA.by_number()], &wrapped, &point()),
        curve(&[OSKAR.by_number(), MARA.by_key(0xa0)], &wrapped, &point()),
    ] {
        let found = header(&enveloped(Form::Whole, std::slice::from_ref(&entry)), &MARA);
        let found = found.unwrap().unwrap();
        // Written again and read again it is the same, and has nobody's name in it.
        let again = found.to_der().unwrap();
        assert_eq!(header(&again, &ONCE).unwrap(), Some(found));
        for name in [MARA.issuer, MARA.key_id.unwrap(), CONTENT] {
            assert!(!again.windows(name.len()).any(|part| part == name));
        }
    }
}

#[test]
fn a_message_for_somebody_else_has_no_entry() {
    let stranger = Person {
        issuer: b"Another issuer",
        key_id: Some(b"Another key"),
        ..MARA
    };
    let entries = [
        rsa(&MARA.by_number(), &[2; 256]),
        rsa(&MARA.by_key(0x80), &[2; 256]),
        curve(&[MARA.by_number(), MARA.by_key(0xa0)], &[3; 40], &point()),
        // By a password and by something newer: passed over, whatever is in it.
        der(0xa3, &[b"what is this"]),
        der(0xa4, &[]),
    ];
    let message = enveloped(Form::Whole, &entries);
    assert_eq!(header(&message, &stranger), Ok(None));
    assert_eq!(header(&enveloped(Form::Whole, &[]), &MARA), Ok(None));
}

#[test]
fn of_several_entries_for_us_only_the_first_is_given() {
    // The second could be from a message somebody recorded: it is not there for a second attempt.
    let entries = [
        rsa(&MARA.by_number(), &[1; 256]),
        rsa(&MARA.by_number(), &[2; 256]),
    ];
    let message = enveloped(Form::Whole, &entries);
    assert_eq!(key(&header(&message, &MARA).unwrap().unwrap()), [1; 256]);
    // Nor if the first is of no use.
    let entries = [
        rsa(&MARA.by_number(), &[1; 10]),
        rsa(&MARA.by_number(), &[2; 256]),
    ];
    let message = enveloped(Form::Whole, &entries);
    assert_eq!(header(&message, &MARA), Err(Refused::TooLarge));
}

#[test]
fn what_was_made_is_written_anew_for_its_readers_alone() {
    let people = [owner(&MARA), owner(&OSKAR)];
    let with = |message: &[u8], cipher, length| {
        Envelope::read(message)
            .unwrap()
            .for_readers(&people, cipher, length)
    };
    let for_mara = rsa(&MARA.by_number(), &[2; 256]);
    let for_oskar = |mixed: &[u8]| {
        // `curve` mixes something in, which nobody asked our helper for.
        let whole = curve(&[OSKAR.by_number()], &[3; 40], &point());
        let shared = der(0xa1, &[&der(4, &[b"mixed in"])]);
        let at = whole.windows(shared.len()).position(|part| part == shared);
        let at = at.unwrap();
        let body = [&whole[3..at], mixed, &whole[at + shared.len()..]].concat();
        der(0xa1, &[&body])
    };
    let entries = [for_mara.clone(), for_oskar(&[])];
    // 32 bytes with CBC are 16 to 31 that were filled up.
    let [cbc_kind, gcm_kind] = [Cipher::Aes256Cbc, Cipher::Aes256Gcm];
    let good = with(&enveloped(Form::Whole, &entries), cbc_kind, 31).unwrap();
    for person in [&MARA, &OSKAR] {
        let found = header(&good, person).unwrap().unwrap();
        let before = header(&enveloped(Form::Whole, &entries), person);
        assert_eq!(Some(found), before.unwrap());
    }
    let read = Envelope::read(&good).unwrap();
    assert_eq!(read.content().joined(), CONTENT);
    assert_eq!(with(&good, cbc_kind, 16).unwrap(), good);

    // However it was written, and whatever stood beside: nothing of that is left.
    let streamed = enveloped(Form::Streamed, &[entries[1].clone(), for_mara.clone()]);
    assert_eq!(with(&streamed, cbc_kind, 31).unwrap(), good);
    let beside = der(0xa1, &[b"the text"]);
    let more = message(ENVELOPED, Form::Whole, &entries, &cbc(), &beside);
    let more = [&more[..], b"the text"].concat();
    assert_eq!(with(&more, cbc_kind, 31).unwrap(), good);

    let seal = der(4, &[&[5; 16]]);
    let sealed = message(AUTHENTICATED, Form::Whole, &entries, &gcm(), &seal);
    let again = with(&sealed, gcm_kind, 32).unwrap();
    let read = Envelope::read(&again).unwrap();
    assert_eq!(read.content_header().seal.as_ref().unwrap().bytes, [5; 16]);

    let stranger = Person {
        serial: &[9],
        ..OSKAR
    };
    let whole = |entries: &[Vec<u8>]| enveloped(Form::Whole, entries);
    let third = rsa(&stranger.by_number(), &[1; 256]);
    let by_password = der(0xa3, &[b"the text"]);
    for (entries, why) in [
        (vec![for_mara.clone()], Refused::OtherReaders),
        ([&entries[..], &[third]].concat(), Refused::OtherReaders),
        (
            [&entries[..], &[by_password]].concat(),
            Refused::OtherReaders,
        ),
        (
            vec![
                for_mara.clone(),
                curve(&[OSKAR.by_number()], &[3; 40], &point()),
            ],
            Refused::Unsupported,
        ),
        (
            vec![for_mara, rsa(&OSKAR.by_number(), &[2; 10])],
            Refused::TooLarge,
        ),
    ] {
        assert_eq!(with(&whole(&entries), cbc_kind, 31), Err(why));
    }
    let attributes = [der(0xa1, &[&der(0x30, &[])]), seal].concat();
    let marked = message(AUTHENTICATED, Form::Whole, &entries, &gcm(), &attributes);
    let short = message(
        AUTHENTICATED,
        Form::Whole,
        &entries,
        &gcm(),
        &der(4, &[&[5; 12]]),
    );
    assert!(Envelope::read(&marked).is_ok());
    // Another cipher, more or less than there should be, and what is sealed beside the content.
    for (message, cipher, length) in [
        (&good, Cipher::Aes128Cbc, 31),
        (&good, gcm_kind, 32),
        (&good, cbc_kind, 15),
        (&good, cbc_kind, 32),
        (&sealed, gcm_kind, 31),
        (&marked, gcm_kind, 32),
    ] {
        assert_eq!(with(message, cipher, length), Err(Refused::Unsupported));
    }
    assert!(!short.is_empty() && Envelope::read(&short).is_err());
}

#[test]
fn a_thousand_readers_are_enough() {
    let many = |count| vec![rsa(&OSKAR.by_number(), &[1; 256]); count];
    let mut entries = many(999);
    entries.push(rsa(&MARA.by_number(), &[2; 256]));
    let message = enveloped(Form::Whole, &entries);
    assert!(header(&message, &MARA).unwrap().is_some());
    let result = Envelope::read(&enveloped(Form::Whole, &many(1001))).map(|_| ());
    assert_eq!(result, Err(Refused::TooLarge));

    let names = |count| vec![OSKAR.by_number(); count];
    for (count, expected) in [(1000, Ok(None)), (1001, Err(Refused::TooLarge))] {
        let entry = curve(&names(count), &[3; 40], &point());
        assert_eq!(header(&enveloped(Form::Whole, &[entry]), &MARA), expected);
    }
}

#[test]
fn sizes_no_key_has_are_refused() {
    let name = MARA.by_number();
    let mut wrong_kind = point();
    wrong_kind[0] = 5;
    for entry in [
        rsa(&name, &[1; 127]),
        rsa(&name, &[1; 1025]),
        curve(std::slice::from_ref(&name), &[1; 24], &point()),
        curve(std::slice::from_ref(&name), &[1; 41], &point()),
        curve(std::slice::from_ref(&name), &[1; 40], &[4; 134]),
        curve(std::slice::from_ref(&name), &[1; 40], &[4; 32]),
        curve(std::slice::from_ref(&name), &[1; 40], &wrong_kind),
    ] {
        let result = header(&enveloped(Form::Whole, &[entry]), &MARA);
        assert_eq!(result, Err(Refused::TooLarge));
    }
}

#[test]
fn a_seal_and_what_is_sealed_with_it_are_kept() {
    let entries = [rsa(&MARA.by_number(), &[2; 256])];
    let attribute = der(
        0x30,
        &[&der(6, &[&[42, 3]]), &der(0x31, &[&der(4, &[b"sealed"])])],
    );
    let seal = der(4, &[&[5; 16]]);
    let sealed = |form, attributes: &[u8]| {
        let after = [attributes, &seal].concat();
        message(AUTHENTICATED, form, &entries, &gcm(), &after)
    };
    for form in FORMS {
        let bytes = sealed(form, &der(0xa1, &[&attribute]));
        let envelope = Envelope::read(&bytes).unwrap();
        let header = envelope.content_header();
        let kept = header.seal.as_ref().unwrap();
        assert_eq!(header.cipher, Cipher::Aes256Gcm);
        assert_eq!(
            (&kept.bytes[..], &kept.attributes),
            (&[5; 16][..], &Some(attribute.clone()))
        );
        // It is written with them, and with the key it is given.
        let again = header.to_der(&[8; 40]).unwrap();
        assert!(again.windows(attribute.len()).any(|part| part == attribute));
        assert_eq!(wrapped_key(&again), Some(&[8; 40][..]));
        assert_eq!(header.to_der(&[8; 24]), Err(Refused::TooLarge));

        let bytes = sealed(form, b"");
        let envelope = Envelope::read(&bytes).unwrap();
        let kept = envelope.content_header().seal.clone().unwrap();
        assert_eq!(kept.attributes, None);
    }
    // OpenSSL would seal them as it writes them itself, so another way of writing cannot be right.
    let loose = open(0x30, &[&attribute]);
    let large = der(4, &[&[0; 4096]]);
    for (attributes, expected) in [
        (der(0xa1, &[&loose]), Refused::Damaged),
        (der(0xa1, &[]), Refused::Damaged),
        (der(0xa1, &[&large]), Refused::TooLarge),
    ] {
        let result = Envelope::read(&sealed(Form::Whole, &attributes)).map(|_| ());
        assert_eq!(result, Err(expected));
    }
}

#[test]
fn a_seal_belongs_to_gcm_and_to_nothing_else() {
    let entries = [rsa(&MARA.by_number(), &[2; 256])];
    let seal = der(4, &[&[5; 16]]);
    let short = der(4, &[&[5; 15]]);
    for (kind, cipher, after) in [
        // GCM without its seal would be opened without a check.
        (ENVELOPED, gcm(), &[][..]),
        (AUTHENTICATED, cbc(), &seal),
        (AUTHENTICATED, gcm(), &[]),
        (AUTHENTICATED, gcm(), &short),
    ] {
        assert!(Envelope::read(&message(kind, Form::Whole, &entries, &cipher, after)).is_err());
    }
}

#[test]
fn something_else_is_not_called_damaged() {
    let entries = [rsa(&MARA.by_number(), &[2; 256])];
    let signed = message(SIGNED, Form::Whole, &entries, &cbc(), &[]);
    let result = Envelope::read(&signed).map(|_| ());
    assert_eq!(result, Err(Refused::NotEncrypted));
}

#[test]
fn a_message_cut_off_anywhere_is_refused_and_a_line_break_after_it_is_not() {
    let entries = [rsa(&MARA.by_number(), &[2; 256])];
    for form in FORMS {
        let mut message = enveloped(form, &entries);
        for length in 0..message.len() {
            assert!(
                Envelope::read(&message[..length]).is_err(),
                "{form:?} {length}"
            );
        }
        message.extend_from_slice(b"\r\n");
        assert!(Envelope::read(&message).is_ok());
    }
}

#[test]
fn a_certificate_is_read_and_nothing_else_is_taken_for_one() {
    let certificate = MARA.certificate();
    for length in 0..certificate.len() {
        assert_eq!(
            Owner::of_certificate(&certificate[..length]),
            Err(Refused::Damaged)
        );
    }
    let longer = [&certificate[..], &[0]].concat();
    assert_eq!(Owner::of_certificate(&longer), Err(Refused::Damaged));
    assert_ne!(owner(&MARA), owner(&OSKAR));
}

#[test]
fn debug_output_shows_no_content_and_no_key() {
    let message = enveloped(Form::Whole, &[rsa(&MARA.by_number(), &[2; 256])]);
    let envelope = Envelope::read(&message).unwrap();
    let header = header(&message, &MARA).unwrap().unwrap();
    let shown = format!("{envelope:?} {:?} {header:?}", envelope.content());
    assert!(!shown.contains("2, 2") && !shown.contains("sixteen") && !shown.contains("115, 105"));
}

/// Whatever is read can be written again, and says the same then.
fn holds(bytes: &[u8]) {
    let Ok(envelope) = Envelope::read(bytes) else {
        return;
    };
    let length = envelope.content().map(<[u8]>::len).sum::<usize>();
    assert!(length <= bytes.len());
    let header = envelope.content_header();
    let wrapped = vec![1; header.cipher.key_length().bytes() + 8];
    assert_eq!(
        wrapped_key(&header.to_der(&wrapped).unwrap()),
        Some(&wrapped[..])
    );
    if let Ok(Some(found)) = envelope.for_owner(&owner(&MARA)) {
        let again = found.to_der().unwrap();
        assert!(again.len() < 1500);
        assert_eq!(written_again(&again), Some(found));
    }
}

fn written_again(bytes: &[u8]) -> Option<KeyHeader> {
    header(bytes, &ONCE).unwrap()
}

#[test]
fn something_encrypted_that_is_no_mail_is_refused() {
    let entries = [rsa(&MARA.by_number(), &[2; 256])];
    let good = enveloped(Form::Whole, &entries);
    // The name of the content is the only one of these; the last byte of it says which.
    let at = good
        .windows(DATA.len())
        .position(|part| part == DATA)
        .unwrap();
    let mut other = good.clone();
    other[at + DATA.len() - 1] = 2;
    assert!(Envelope::read(&good).is_ok());
    assert_eq!(
        Envelope::read(&other).map(|_| ()),
        Err(Refused::Unsupported)
    );
}

#[test]
fn the_purposes_of_a_certificate_are_read_or_refused() {
    use my_mail_cms_envelope::Purposes;
    assert!(Purposes::of_certificate(b"rubbish").is_err());
    let read = |bits: &[u8]| {
        let certificate = MARA.with_usage(bits);
        Purposes::of_certificate(&certificate).map(|one| {
            (
                one.signs(),
                one.wraps_keys(),
                one.agrees_on_keys(),
                one.for_mail(),
            )
        })
    };
    assert_eq!(read(&[3, 2, 7, 0x80]), Ok((true, false, false, true)));
    assert_eq!(read(&[3, 2, 5, 0xa0]), Ok((true, true, false, true)));
    assert_eq!(read(&[3, 2, 3, 0x08]), Ok((false, false, true, true)));
    assert_eq!(read(&[3, 1, 0]), Ok((false, false, false, true)));
    for wrong in [&[][..], &[4, 1, 0], &[3, 2, 0], &[3, 1, 0, 0]] {
        assert_eq!(read(wrong), Err(Refused::Damaged));
    }
}

#[test]
fn only_who_says_so_vouches_for_others() {
    use my_mail_cms_envelope::Purposes;
    let read = |usage: &[u8], constraints: &[u8]| {
        let certificate = MARA.with_usage_and(usage, constraints);
        Purposes::of_certificate(&certificate).map(Purposes::vouches_for_others)
    };
    let makes = [3, 2, 1, 0x06];
    let yes = [0x30, 3, 1, 1, 0xff];
    assert_eq!(read(&makes, &yes), Ok(true));
    // With how many may be between it and a person.
    assert_eq!(read(&makes, &[0x30, 6, 1, 1, 0xff, 2, 1, 0]), Ok(true));
    // Its key isn't for that, or it says no, or nothing.
    assert_eq!(read(&[3, 2, 5, 0xa0], &yes), Ok(false));
    for no in [&[][..], &[0x30, 0], &[0x30, 3, 1, 1, 0]] {
        assert_eq!(read(&makes, no), Ok(false));
    }
    for wrong in [&[4, 0][..], &[0x30, 4, 1, 2, 0xff, 0xff], &[0x30, 2, 1, 0]] {
        assert_eq!(read(&makes, wrong), Err(Refused::Damaged));
    }
}

proptest! {
    #[test]
    fn altered_messages_are_refused_or_read_and_never_more(
        streamed: bool,
        sealed: bool,
        kind in 0..3_usize,
        changes in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 0..4),
    ) {
        let entry = [
            rsa(&MARA.by_number(), &[2; 256]),
            curve(&[OSKAR.by_number(), MARA.by_number()], &[3; 40], &point()),
            curve(&[MARA.by_key(0xa0)], &[3; 40], &point()),
        ][kind].clone();
        let form = FORMS[usize::from(streamed)];
        let mut bytes = if sealed {
            message(AUTHENTICATED, form, &[entry], &gcm(), &der(4, &[&[5; 16]]))
        } else {
            enveloped(form, &[entry])
        };
        for (at, value) in changes {
            let at = at.index(bytes.len());
            bytes[at] = value;
        }
        holds(&bytes);
    }

    #[test]
    fn rubbish_is_refused(bytes in prop::collection::vec(any::<u8>(), 0..300)) {
        holds(&bytes);
        let _ = Owner::of_certificate(&bytes);
        let _ = wrapped_key(&bytes);
        let _ = my_mail_cms_envelope::Capabilities::read(&bytes);
        let _ = my_mail_cms_envelope::Purposes::of_certificate(&bytes);
        let _ = my_mail_cms_envelope::Signed::read(&bytes);
        let _ = my_mail_cms_envelope::check_key_file(&bytes);
        let _ = my_mail_cms_envelope::is_attributes(&bytes);
    }
}
