//! The system's own spell checker. Without the usual harness: on macOS it answers only while the main thread runs its
//! loop, which a test's thread cannot do for it.

#![allow(clippy::print_stdout, clippy::unwrap_used)] // It reports like a test, and stops at what fails.

#[cfg(any(windows, target_os = "macos"))]
fn check() {
    use my_mail_system::speller::{NoSpeller, Speller, preferred_languages};

    assert_ne!(preferred_languages(), [""; 0]);
    println!("test the_users_languages_are_known ... ok");

    let words = {
        let speller = Speller::open().unwrap();
        let all = speller.languages().unwrap();
        println!("languages: {all:?}");
        let english = all.iter().find(|one| one.starts_with("en")).unwrap();
        assert!(matches!(
            speller.words("xx-XX"),
            Err(NoSpeller::NoSuchLanguage)
        ));
        // The words keep what they need.
        speller.words(english).unwrap()
    };
    for word in ["meeting", "London", "don't", "received"] {
        assert!(words.knows(word), "{word}");
    }
    for (wrong, right) in [("recieve", "receive"), ("teh", "the")] {
        assert!(!words.knows(wrong), "{wrong}");
        let meant = words.suggestions(wrong);
        assert!(meant.iter().any(|one| one == right), "{wrong}: {meant:?}");
    }
    println!("test the_systems_spell_checker_works ... ok");
}

#[cfg(target_os = "macos")]
fn main() {
    std::thread::spawn(|| {
        let failed = std::panic::catch_unwind(check).is_err();
        std::process::exit(i32::from(failed));
    });
    dispatch2::dispatch_main();
}

#[cfg(windows)]
fn main() {
    check();
}

#[cfg(not(any(windows, target_os = "macos")))]
fn main() {
    println!("this system has none; my-mail reads Hunspell's dictionaries here");
}
