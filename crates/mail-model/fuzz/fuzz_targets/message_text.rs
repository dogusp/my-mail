//! Any text a server sends as a subject, a preview, a folder's name or an address a message
//! claims: each is cleaned into one line within its limit with no invisible character, cleaning
//! again changes nothing, and the keys the list sorts and matches by never panic and are stable.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_model::{
    ClaimedAddress, FolderName, MAX_CLAIMED_ADDRESS_CHARS, MAX_FOLDER_NAME_CHARS,
    MAX_PREVIEW_CHARS, MAX_SUBJECT_CHARS, Preview, Subject, is_default_ignorable,
};

fn one_clean_line(text: &str, max: usize) {
    assert!(text.chars().count() <= max);
    assert!(!text.chars().any(|c| c.is_control() || is_default_ignorable(c)));
    assert!(!text.chars().any(|c| c.is_whitespace() && c != ' '));
    assert!(!text.contains("  "));
    assert_eq!(text.trim(), text);
}

fuzz_target!(|text: &str| {
    let subject = Subject::new(text);
    one_clean_line(subject.as_str(), MAX_SUBJECT_CHARS);
    assert_eq!(Subject::new(subject.as_str()), subject);
    let key = subject.sort_key();
    assert_eq!(key, key.trim());

    let preview = Preview::new(text);
    one_clean_line(preview.as_str(), MAX_PREVIEW_CHARS);
    assert_eq!(Preview::new(preview.as_str()), preview);

    let name = FolderName::new(text);
    one_clean_line(name.as_str(), MAX_FOLDER_NAME_CHARS);
    assert_eq!(FolderName::new(name.as_str()), name);

    let address = ClaimedAddress::new(text);
    one_clean_line(address.as_str(), MAX_CLAIMED_ADDRESS_CHARS);
    let compared = address.key();
    assert_eq!(compared, compared.to_ascii_lowercase());
    assert_eq!(compared.len(), address.as_str().len());
    if let Some(parsed) = address.parsed() {
        assert_eq!(ClaimedAddress::from(&parsed).key(), parsed.as_str().to_ascii_lowercase());
    }
});
