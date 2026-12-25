//! Whether a contact holds something that my-mail doesn't show, asked before two contacts become one: it stays with the one that is
//! deleted then.

use my_mail_model::{ContactField, Kept, Seen};

use super::{files, google};

/// Whether something is kept of a contact that a [`ContactCard`](my_mail_model::ContactCard) has no place for: a picture, a spouse, how a
/// name is spoken. `None` when the server was never asked for everything it has, so that it can't be said: Microsoft always, and Google when
/// nothing of what it was asked for is of that kind.
#[must_use]
pub fn holds_more(kept: &Kept) -> Option<bool> {
    let seen: Seen<ContactField> = Seen::read(kept).ok()?;
    files::holds_more(&seen.first).or_else(|| google::holds_more(&seen.first))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_file_says_all_there_is() {
        let card = |more: &str| {
            format!(
                "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:x\r\nFN:Ann Lee\r\nN:Lee;Ann;;;\r\nitem1.TEL:1\r\nitem1.X-ABLabel:Boat\r\n{more}END:VCARD\r\n"
            )
        };
        let photo = card("PHOTO;ENCODING=b;TYPE=PNG:AAAA\r\n");
        for (text, is_whole, expected) in [
            (card(""), true, Some(false)),
            (photo.clone(), true, Some(true)),
            (photo, false, Some(true)),
            // What wasn't read can be anything.
            (card(""), false, None),
        ] {
            let kept = files::kept_text(&text, is_whole);
            assert_eq!(holds_more(&kept), expected);
            let mut seen = Seen::new(kept);
            seen.unseen.push(ContactField::Notes);
            let changed = seen.to_kept().unwrap();
            assert_eq!(holds_more(&changed), expected, "beside a change of ours");
        }
    }

    #[test]
    fn what_was_never_asked_for_is_not_known() {
        let google = |more: serde_json::Value| {
            let mut person = json!({"resourceName": "people/c1", "metadata": {"sources": [{"type": "CONTACT", "etag": "e"}]}});
            person["relations"] = more;
            Kept::new(json!({"in_part": false, "person": person}).to_string())
        };
        let spouse = json!([{"person": "Ben", "type": "spouse", "metadata": {"source": {"type": "CONTACT"}}}]);
        assert_eq!(holds_more(&google(spouse)), Some(true));
        assert_eq!(holds_more(&google(json!([]))), None);
        assert_eq!(holds_more(&Kept::new("{}".to_owned())), None);
    }
}
