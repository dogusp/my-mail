//! Any text given to the parsers of server ids, conversation ids and delta links: they never
//! panic, what they accept is exactly the text given (visible ASCII within the limit), and what
//! they refuse breaks a rule.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_model::{
    ConversationId, DeltaLink, MAX_DELTA_LINK_LEN, MAX_SERVER_ID_LEN, ServerId,
};

fn visible_ascii(text: &str) -> bool {
    text.bytes().all(|byte| byte.is_ascii_graphic())
}

fuzz_target!(|text: &str| {
    let valid_id = !text.is_empty() && text.len() <= MAX_SERVER_ID_LEN && visible_ascii(text);
    match text.parse::<ServerId>() {
        Ok(id) => {
            assert!(valid_id);
            assert_eq!(id.as_str(), text);
            assert_eq!(id.to_string().parse::<ServerId>(), Ok(id));
        }
        Err(_) => assert!(!valid_id),
    }
    assert_eq!(text.parse::<ConversationId>().is_ok(), valid_id);
    let valid_link = !text.is_empty() && text.len() <= MAX_DELTA_LINK_LEN && visible_ascii(text);
    match text.parse::<DeltaLink>() {
        Ok(link) => {
            assert!(valid_link);
            assert_eq!(link.as_str(), text);
            assert_eq!(format!("{link:?}"), format!("DeltaLink(<{} bytes>)", text.len()));
        }
        Err(_) => assert!(!valid_link),
    }
});
