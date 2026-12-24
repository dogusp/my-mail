//! Real dictionaries: those in `MY_MAIL_DICTIONARIES`, with the measurements a long mail needs.
//!
//! `MY_MAIL_DICTIONARIES=/usr/share/hunspell cargo test -p my-mail-spell --release --test installed
//! -- --ignored --nocapture`

// A test reports what it measured, and stops at what fails.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use my_mail_spell::{
    Choice, Dictionary, Event, HunspellFiles, PersonalWords, Source as _, Speller,
};

fn folders() -> Vec<PathBuf> {
    let paths = std::env::var_os("MY_MAIL_DICTIONARIES").expect("MY_MAIL_DICTIONARIES is set");
    std::env::split_paths(&paths).collect()
}

fn dictionary(name: &str) -> Dictionary {
    let mut files = HunspellFiles::new(folders());
    files.find();
    files.read(name).expect(name)
}

#[test]
#[ignore = "needs real dictionaries: MY_MAIL_DICTIONARIES"]
fn the_real_turkish_dictionary_works() {
    let turkish = dictionary("tr_TR");
    for word in "merhaba toplantıya katılabileceğinizi çalışmalarımızdan gönderdiğiniz görüşmek \
                 İstanbul Işık İyi değerlendirilmesi evlerimizdeki teşekkürler Ankara"
        .split_whitespace()
    {
        assert!(turkish.knows(word), "{word}");
    }
    for (wrong, right) in [
        ("toplanti", "toplantı"),
        ("degil", "değil"),
        ("calisiyorum", "çalışıyorum"),
        ("Istanbul", "İstanbul"),
        ("herkez", "herkes"),
        ("yalnış", "yanlış"),
        ("Tesekkurler", "Teşekkürler"),
    ] {
        assert!(!turkish.knows(wrong), "{wrong}");
        let suggestions = turkish.suggestions(wrong);
        println!("{wrong}: {suggestions:?}");
        assert!(
            suggestions.iter().any(|word| word == right),
            "{wrong}: {suggestions:?}"
        );
    }
}

#[test]
#[ignore = "needs real dictionaries: MY_MAIL_DICTIONARIES"]
fn the_real_english_dictionary_works() {
    let english = dictionary("en_US");
    for word in
        "Hello meeting tomorrow don't attached received colleagues' London's".split_whitespace()
    {
        assert!(english.knows(word.trim_end_matches('\'')), "{word}");
    }
    for (wrong, right) in [
        ("recieve", "receive"),
        ("teh", "the"),
        ("tommorow", "tomorrow"),
        ("alot", "a lot"),
    ] {
        assert!(!english.knows(wrong));
        let suggestions = english.suggestions(wrong);
        println!("{wrong}: {suggestions:?}");
        assert!(suggestions.iter().any(|word| word == right));
    }
}

/// Turkish and English, as somebody who writes both has them.
fn both() -> (Speller, mpsc::Receiver<Event>) {
    let (sender, events) = mpsc::channel();
    let speller = Speller::start(
        HunspellFiles::new(folders()),
        vec!["tr_TR".into()],
        PersonalWords::default(),
        move |event| {
            let _ = sender.send(event);
        },
    )
    .unwrap();
    speller.choose(Choice {
        on: true,
        languages: Some(vec!["tr_TR".into(), "en_US".into()]),
    });
    (speller, events)
}

#[test]
#[ignore = "needs real dictionaries: MY_MAIL_DICTIONARIES"]
fn with_two_languages_the_right_word_is_still_first() {
    let (speller, events) = both();
    let mixed = "Dün toplantida konuştuğumuz gibi planlari gönderiyorum, I will recieve them";
    let mut wrong = Vec::new();
    for (word, paragraph, right) in [
        ("recieve", mixed, "receive"),
        ("toplantida", mixed, "toplantıda"),
        ("planlari", mixed, "planları"),
        ("Toplanti", "Toplanti notes, the plan", "Toplantı"),
        ("mistke", "that is a mistke in it", "mistake"),
        ("agian", "thanks agian", "again"),
        ("hapens", "nothing else hapens", "happens"),
        ("deploiy", "deploiy at 22:00", "deploy"),
        ("alot", "thanks alot", "a lot"),
        (
            "degerlendirdik",
            "belgeleri degerlendirdik",
            "değerlendirdik",
        ),
    ] {
        let asked = speller.suggest(word, paragraph);
        let words = loop {
            match events.recv_timeout(Duration::from_secs(60)).unwrap() {
                Event::Suggested(ticket, words) if ticket == asked => break words,
                _ => {}
            }
        };
        println!("{word}: {words:?}");
        if words.first().is_none_or(|first| first != right) {
            wrong.push((word, words));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
#[ignore = "needs real dictionaries: MY_MAIL_DICTIONARIES"]
fn a_long_mail_is_checked_while_nobody_waits() {
    let (speller, events) = both();
    let line = "Merhaba, yarınki toplantıya katılabileceğinizi umuyoruz; the agenda is attached, please \
                raed it. Gönderdiğiniz belgeleri degerlendirdik ve İstanbul'daki ekibe ilettik.";
    let long: Vec<String> = (0..2000).map(|_| line.to_owned()).collect();
    for round in ["first, with the dictionaries read", "again"] {
        let started = Instant::now();
        let asked = speller.check(long.clone());
        let sent = started.elapsed();
        let wrong = loop {
            match events.recv_timeout(Duration::from_secs(60)).unwrap() {
                Event::Checked(ticket, wrong) if ticket == asked => break wrong,
                _ => {}
            }
        };
        println!(
            "{round}: asked in {sent:?}, 2000 paragraphs in {:?}",
            started.elapsed()
        );
        assert_eq!(wrong[1999].len(), 2, "{:?}", wrong[1999]);
    }
}
