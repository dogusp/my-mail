//! A message that lies in no mailbox: an `.eml` file, read here as a server's messages are.

use my_mail_mime::Mime;
use my_mail_model::ServerId;
use my_mail_store::AttachmentRecord;

use crate::imap::reading::{Shown, body_of, is_for_the_user};
use crate::reading::Body;

/// The text of `mime` and what goes with it.
///
/// Nobody knows how the message came here, so an invitation in it is a file and no more: nothing vouches for whoever sent it.
#[must_use]
pub fn read_loose(mime: &Mime) -> (Body, Vec<AttachmentRecord>) {
    let body = Body {
        invitation: None,
        ..body_of(mime, "")
    };
    let files = Shown::of(mime).files.into_iter();
    let files = files
        .filter(|file| is_for_the_user(file, None))
        .filter_map(crate::imap::reading::File::record)
        .collect();
    (body, files)
}

/// The content of one of its files, as [`read_loose`] calls it; `None` when it has none of that name.
#[must_use]
pub fn loose_file(mime: &Mime, file: &ServerId) -> Option<Vec<u8>> {
    let path = file.as_str().parse().ok()?;
    mime.part(&path).map(|part| part.decode())
}

#[cfg(test)]
mod tests {
    use my_mail_store::BodyKind;

    use super::*;

    const MAIL: &str = "From: ada@example.com\r\nSubject: Offer\r\nMIME-Version: 1.0\r\n\
        Content-Type: multipart/mixed; boundary=b\r\n\r\n\
        --b\r\nContent-Type: text/html\r\n\r\n<p>Hello</p>\r\n\
        --b\r\nContent-Type: application/pdf; name=offer.pdf\r\nContent-Transfer-Encoding: base64\r\n\r\nQUJD\r\n\
        --b\r\nContent-Type: text/calendar; method=REQUEST; name=lunch.ics\r\n\r\nBEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n\
        --b--\r\n";

    #[test]
    fn its_text_and_files_are_there_and_its_invitation_is_a_file() {
        let mime = Mime::read(MAIL.as_bytes().to_vec()).unwrap();
        let (body, files) = read_loose(&mime);
        assert_eq!(body.kind, BodyKind::Html);
        assert!(body.content.contains("<p>Hello</p>"));
        assert!(body.is_whole && body.invitation.is_none() && body.meeting.is_none());
        let names: Vec<_> = files.iter().map(|file| file.file_name.as_str()).collect();
        assert_eq!(names, ["offer.pdf", "lunch.ics"]);
        let content = loose_file(&mime, &files[0].server_id);
        assert_eq!(content.as_deref(), Some(&b"ABC"[..]));
        for none in ["9", "1.2.3", "file"] {
            assert_eq!(loose_file(&mime, &none.parse().unwrap()), None, "{none}");
        }
    }
}
