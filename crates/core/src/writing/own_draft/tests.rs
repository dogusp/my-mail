use super::*;

const ID: &str = "<theirs@example.org>";

fn id(text: &str) -> InternetId {
    InternetId::new(text).unwrap()
}

fn kept() -> Kept {
    Kept {
        is_decided: true,
        is_secret: true,
        secret_files: vec![4, 9],
        is_answer: true,
        answers_smime: Some(true),
        agreed_keys: vec!["a key".to_owned()],
        ..Kept::default()
    }
}

fn as_header(note: &Note) -> String {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;

    STANDARD.encode(serde_json::to_vec(note).unwrap())
}

#[test]
fn a_note_finds_its_files_again_under_other_numbers() {
    let sums = HashMap::from([(3, [3; 32]), (4, [4; 32]), (9, [9; 32])]);
    let text = as_header(&Note::of(kept(), &sums, 3));
    // Numbers of files, and which keys were agreed to, are of one computer.
    let json = serde_json::to_string(&Note::of(kept(), &sums, 3)).unwrap();
    assert!(!json.contains("a key"), "{json}");

    // A server may fold the line anywhere.
    let folded = format!("{}\r\n {}", &text[..10], &text[10..]);
    let note = Note::read(&folded).unwrap();
    assert_eq!(note.files, Some(3));
    let files = [(4_u8, 70), (3, 71), (9, 72)];
    let files = files.map(|(sum, file)| (hex(&[sum; 32]), file));
    let again = note.into_kept(files.into_iter());
    let expected = Kept {
        secret_files: vec![70, 72],
        agreed_keys: Vec::new(),
        ..kept()
    };
    assert_eq!(again, expected);
}

/// Two files with the same content are both of the encrypted message: rather one too many than one that goes out readable.
#[test]
fn every_file_with_that_content_counts_as_secret() {
    let sums = HashMap::from([(4, [4; 32]), (5, [4; 32])]);
    let note = Note::of(kept(), &sums, 2);
    let files = [(hex(&[4; 32]), 1), (hex(&[4; 32]), 2)];
    assert_eq!(note.into_kept(files.into_iter()).secret_files, [1, 2]);
}

#[test]
fn what_is_no_note_is_none_and_then_it_counts_as_secret() {
    for text in ["", "no base64!", "bm8ganNvbg=="] {
        assert!(Note::read(text).is_none(), "{text}");
    }
    let unknown = Note::unknown();
    assert!(unknown.files.is_none());
    let kept = unknown.into_kept(std::iter::empty());
    assert!(kept.is_secret && kept.is_decided);
}

/// A later my-mail may note more.
#[test]
fn a_note_of_another_version_is_read_as_far_as_it_is_known() {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;

    let text = STANDARD.encode(r#"{"files":2,"something_new":{"a":1}}"#);
    assert_eq!(Note::read(&text).unwrap().files, Some(2));
}

#[test]
fn a_mark_belongs_to_one_message() {
    assert_eq!(mark_of(&id(ID)), mark_of(&id(ID)));
    assert_ne!(mark_of(&id(ID)), mark_of(&id("<other@example.org>")));
    // It says nothing of the name it was made of.
    let mark = hex(&mark_of(&id(ID)));
    assert_eq!(mark.len(), 32);
}

fn pgp(armor: &str) -> Vec<u8> {
    format!(
        "Message-ID: {ID}\r\nX-My-Mail-Draft:  abc \r\nMIME-Version: 1.0\r\n\
         Content-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=b\r\n\r\n\
         --b\r\nContent-Type: application/pgp-encrypted\r\n\r\nVersion: 1\r\n\
         --b\r\nContent-Type: application/octet-stream\r\n\r\n{armor}\r\n--b--\r\n"
    )
    .into_bytes()
}

fn smime(kind: &str, data: &str) -> Vec<u8> {
    format!(
        "Message-ID: {ID}\r\nMIME-Version: 1.0\r\n\
         Content-Type: application/pkcs7-mime; smime-type={kind}\r\n\
         Content-Transfer-Encoding: base64\r\n\r\n{data}\r\n"
    )
    .into_bytes()
}

#[test]
fn what_is_encrypted_is_the_same_however_it_was_written_down_again() {
    let first = payload(pgp(
        "-----BEGIN PGP MESSAGE-----\r\n\r\nwx4=\r\n-----END PGP MESSAGE-----",
    ));
    let again = payload(pgp(
        "-----BEGIN PGP MESSAGE-----\r\n\r\nwx4=  \r\n\r\n-----END PGP MESSAGE-----\r\n",
    ));
    let other = payload(pgp(
        "-----BEGIN PGP MESSAGE-----\r\n\r\nwx5=\r\n-----END PGP MESSAGE-----",
    ));
    assert!(first.is_some() && first == again && first != other);
    let (first, again) = (
        smime("enveloped-data", "MIAGCSqGSIb3"),
        smime("enveloped-data", "MIAG\r\nCSqG\r\nSIb3"),
    );
    assert_eq!(payload(first), payload(again));
}

#[test]
fn only_what_is_encrypted_as_a_whole_is_read() {
    let closed = Closed::read(pgp("x")).unwrap();
    assert_eq!(closed.mark.as_deref(), Some("abc"));
    assert_eq!(closed.internet_id(), Some(&id(ID)));
    let closed = Closed::read(smime("authEnveloped-data", "MIAG")).unwrap();
    assert!(closed.mark.is_none());
    for other in [
        smime("signed-data", "MIAG"),
        b"Subject: Lunch\r\n\r\nThe vault opens at midnight".to_vec(),
        Vec::new(),
    ] {
        assert!(Closed::read(other.clone()).is_none());
        assert!(payload(other).is_none());
    }
}
