//! What the rows of drafts that only this computer has say in Drafts, read from what the writing hub
//! stored of them (ARCHITECTURE §5, "A draft that is only on this computer").

use my_mail_compose::{RecipientList, parse_address_list};
use my_mail_model::{ClaimedAddress, Importance, Mailbox, MessageId, Preview, Subject};
use my_mail_sanitize::Limits;
use my_mail_store::{DraftListing, DraftToList, ListedDraft, Store, StoreError, Touched};
use serde::Deserialize;

/// How much of the text is made plain for the preview, in bytes: enough for its characters, whatever their
/// length.
const PREVIEW_BYTES: usize = 4 * my_mail_model::MAX_PREVIEW_CHARS + 1024;

/// What a row needs of the fields the writing hub stores as JSON (`writing::record::Fields`).
#[derive(Deserialize, Default)]
#[serde(default)]
struct Fields {
    subject: String,
    to: Vec<String>,
    cc: Vec<String>,
    importance: i8,
    answers: Option<Answered>,
}

#[derive(Deserialize)]
struct Answered {
    message: i64,
}

/// The people of a line: what the user typed that is no address is not among them.
fn people(line: &[String]) -> Vec<Mailbox> {
    let list: RecipientList = line
        .iter()
        .flat_map(|text| parse_address_list(text).entries)
        .collect();
    list.recipients()
        .map(|person| Mailbox {
            name: person.name().clone(),
            address: ClaimedAddress::new(person.address().as_str()),
        })
        .collect()
}

fn listing(fields: &str, body: &str) -> DraftListing {
    let fields: Fields = serde_json::from_str(fields).unwrap_or_else(|error| {
        // It is listed all the same: its text is there, and it can be opened.
        tracing::error!(line = error.line(), "the fields of a draft cannot be read");
        Fields::default()
    });
    let limits = Limits {
        max_output_bytes: PREVIEW_BYTES,
        ..Limits::default()
    };
    DraftListing {
        to: people(&fields.to),
        cc: people(&fields.cc),
        subject: Subject::new(&fields.subject),
        preview: Preview::new(&my_mail_sanitize::plain_text(body, &limits)),
        importance: match fields.importance {
            ..=-1 => Importance::Low,
            0 => Importance::Normal,
            1.. => Importance::High,
        },
        answers: fields
            .answers
            .and_then(|answers| MessageId::from_raw(answers.message)),
    }
}

fn read(draft: DraftToList) -> ListedDraft {
    ListedDraft {
        draft: draft.draft,
        news: draft.news,
        listing: draft.written.map(|(fields, body)| listing(&fields, &body)),
    }
}

/// Lists some of the drafts that changed, and says what that touched; `None` when none are left.
pub(super) async fn list_some(store: &Store) -> Result<Option<Touched>, StoreError> {
    let drafts = store.drafts_to_list().await?;
    if drafts.is_empty() {
        return Ok(None);
    }
    let listed = tokio::task::spawn_blocking(|| drafts.into_iter().map(read).collect())
        .await
        .map_err(|_| StoreError::Interrupted)?;
    store.list_drafts(listed).await.map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_shows_what_was_written() {
        let fields = r#"{"subject":"Offsite","to":["Ann Lee <ann@example.com>","bob"],
            "cc":["carl@example.com"],"importance":1,"answers":{"kind":"reply","account":"a",
            "message":7,"server_id":"m"}}"#;
        let row = listing(fields, "<p>See <b>you</b></p><p>there &amp; then</p>");
        let to: Vec<_> = row.to.iter().map(|one| one.address.as_str()).collect();
        assert_eq!(to, ["ann@example.com"], "what is no address is left out");
        assert_eq!(row.to[0].name.as_str(), "Ann Lee");
        assert_eq!(row.cc.len(), 1);
        assert_eq!(row.subject.as_str(), "Offsite");
        assert_eq!(row.preview.as_str(), "See you there & then");
        assert_eq!(row.importance, Importance::High);
        assert_eq!(row.answers, MessageId::from_raw(7));
        assert_eq!(
            listing(r#"{"importance":-1}"#, "").importance,
            Importance::Low
        );
    }

    #[test]
    fn fields_nobody_can_read_leave_the_text() {
        let row = listing("not json", "<p>Still here</p>");
        assert_eq!(row.preview.as_str(), "Still here");
        assert_eq!(
            (row.subject.as_str(), row.to.len(), row.answers),
            ("", 0, None)
        );
        assert_eq!(row.importance, Importance::Normal);
    }

    #[test]
    fn a_long_text_is_cut_and_not_empty() {
        let row = listing("{}", &format!("<p>{}</p>", "ö".repeat(100_000)));
        assert_eq!(
            row.preview.as_str().chars().count(),
            my_mail_model::MAX_PREVIEW_CHARS
        );
    }
}
