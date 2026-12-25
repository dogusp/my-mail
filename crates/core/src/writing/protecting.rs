//! Sealing a mail that is signed or encrypted: made whole here, once, for what is really sent.
//!
//! - **Nothing readable is made in the place of what can't be protected**: without a key, the program that encrypts or a passphrase there
//!   is no parcel, and so nothing to send ([`NotSealed::Protection`]).
//! - **What was found out while it was written counts for nothing here**: whose keys there are, and whether the user has to be asked
//!   about one, is asked anew ([`Protects::prepare`]).
//! - **Whoever is in Bcc gets a part of his own.** The keys an encrypted message can be opened with stand in it for everybody to see, so
//!   one for all would name him.
//! - The readable text and files are in memory alone, and never written to the disk.

use std::collections::HashMap;
use std::sync::Arc;

use my_mail_compose::{Recipient, Sender};
use my_mail_mime::{Attached, FileContent, Outgoing, Readers, Seed, SentTime};
use my_mail_model::{DraftId, EmailAddress, Subject};
use my_mail_store::{KeyKind, Protection, Store};

use super::closing::{self, Closer, NotClosed};
use super::record::Fields;
use super::seal::{Bytes, NotSealed, Sealed, addresses, body_of, can_be_told, look, read, refused};
use crate::mail::{At, Mailbox};
use crate::protection::{NotProtected, Protects, Wish};

/// How the provider of an account learns whom a message goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Takes {
    /// It is told beside the message.
    Envelope,
    /// It reads the message's header.
    Header {
        /// The largest message it takes.
        limit: Option<usize>,
    },
}

impl Takes {
    pub(super) fn of(mailbox: &impl Mailbox) -> Self {
        let at = mailbox.at();
        if at.is_microsoft() {
            Self::Header {
                limit: Some(my_mail_graph::LARGEST_WHOLE),
            }
        } else if matches!(at, At::Gmail(..)) {
            Self::Header { limit: None }
        } else {
            Self::Envelope
        }
    }
}

/// What it is made with.
pub(super) struct Sealing {
    /// `None` where nothing can be encrypted at all.
    pub(super) closer: Option<Closer>,
    pub(super) takes: Takes,
}

/// One part of a mail.
#[derive(Debug, PartialEq, Eq)]
struct Part {
    cover: Readers,
    /// Whom it goes to, and who can open it.
    people: Vec<Recipient>,
    /// Whether the copy for Sent names everybody in Bcc.
    names_bcc: bool,
}

/// The parts of a mail, the first of which is the one in Sent.
fn parts(protection: Protection, message: &Outgoing, takes: Takes) -> Vec<Part> {
    let open: Vec<_> = message.to.iter().chain(&message.cc).cloned().collect();
    let has_bcc = !message.bcc.is_empty();
    if protection != Protection::Encrypted {
        return vec![Part {
            cover: Readers::ToAndCc,
            people: open
                .into_iter()
                .chain(message.bcc.iter().cloned())
                .collect(),
            names_bcc: has_bcc,
        }];
    }
    let is_told = takes == Takes::Envelope;
    let first = (!open.is_empty()).then_some(Part {
        cover: Readers::ToAndCc,
        people: open,
        names_bcc: has_bcc && is_told,
    });
    let has_first = first.is_some();
    let hidden = message.bcc.iter().enumerate().map(|(place, one)| Part {
        cover: if is_told {
            Readers::ToAndCc
        } else {
            Readers::OneOfBcc(one.clone())
        },
        people: vec![one.clone()],
        names_bcc: is_told && !has_first && place == 0,
    });
    first.into_iter().chain(hidden).collect()
}

/// Why the text or a file of a draft can't be read.
pub(super) fn not_opened(error: NotClosed, file: Option<i64>) -> NotSealed {
    match error {
        NotClosed::Keys(error) => NotSealed::Protection(error),
        NotClosed::Store(error) => error.into(),
        NotClosed::Damaged => {
            file.map_or(NotSealed::Unreadable, |file| NotSealed::Damaged(vec![file]))
        }
        NotClosed::File(_) => NotSealed::File,
        NotClosed::Stopped => NotSealed::Stopped,
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, NotSealed> + Send + 'static,
) -> Result<T, NotSealed> {
    let done = tokio::task::spawn_blocking(work).await;
    done.map_err(|_| NotSealed::Stopped)?
}

/// Seals the mail `draft`, which is in the outbox, as it is stored, in as many parts as it needs.
pub(super) async fn seal(
    store: &Store,
    draft: DraftId,
    from: Sender,
    with: &Sealing,
) -> Result<Vec<Sealed>, NotSealed> {
    let closer = with.closer.as_ref().ok_or(NotProtected::NotHere)?;
    let (row, text) = store
        .draft_and_text(draft)
        .await?
        .ok_or(NotSealed::NotAgreed)?;
    let order = row.outbox.clone().ok_or(NotSealed::NotAgreed)?;
    if row.dropped || order.agreed != row.as_it_is() || from.account != row.account {
        return Err(NotSealed::NotAgreed);
    }
    let text = closing::text(Some(&closer.protects), text).await;
    let text = text
        .map_err(|error| not_opened(error, None))?
        .ok_or(NotSealed::Unreadable)?;
    let mut contents = HashMap::new();
    for file in row.files.iter().filter(|file| !file.dropped) {
        if file.stored.is_none() {
            return Err(NotSealed::File);
        }
        let bytes = closer.read(file).await;
        let bytes = bytes.map_err(|error| not_opened(error, Some(file.id)))?;
        contents.insert(file.id, bytes);
    }
    let kept = Fields::read(&row.fields).protection;
    let offset_minutes = super::open::offset_minutes(order.queued_at);
    let time = SentTime::new(order.queued_at, offset_minutes);
    let mut message = blocking(move || {
        let draft = read(&row, &text, from)?;
        let text = body_of(&draft)?;
        let seed = Seed::random().map_err(refused)?;
        let made = Outgoing::from_draft(&draft, text, time, seed, |file| {
            // Every file of the draft is one of the row's, so it was read.
            Attached::File(FileContent::Bytes(
                contents.remove(&file.id.0).unwrap_or_default(),
            ))
        });
        made.map_err(refused)
    })
    .await?;
    let protection = order.agreed.protection;
    let everybody = message.to.iter().chain(&message.cc).chain(&message.bcc);
    let everybody = addresses(everybody);
    let sender = message.from.address().clone();
    can_be_told(&sender, &everybody)?;
    let asked = Wish {
        account: closer.account.clone(),
        people: everybody.iter().map(EmailAddress::to_string).collect(),
        answers: kept.answers_smime.map(kind_of),
    };
    let agreed_keys = kept.agreed_keys.clone();
    let ready = closer.protects.prepare(asked, protection, agreed_keys);
    let ready = ready.await?;
    if protection != Protection::Encrypted || ready.way == KeyKind::Smime {
        // The subject can be read on the way. Since it was written the keys may have changed, and the way with them.
        let subject = message.subject.to_string();
        message.subject = Subject::new(kept.subject_outside(&subject));
    }
    let bcc_line = message.bcc_line().map_err(refused)?;
    let mut sealed = Vec::new();
    for part in parts(protection, &message, with.takes) {
        // Each is a message of its own: two with the same number would be taken for one by whoever is in both.
        let seed = Seed::random().map_err(refused)?;
        let own = message.clone().with_seed(seed);
        let internet_id = own.message_id().map_err(|_| NotSealed::Sender)?;
        let recipients = addresses(part.people.iter());
        let readers = recipients.iter().map(EmailAddress::to_string).collect();
        let made = closer.protects.protect(&ready, own, part.cover, readers);
        let made = made.await?;
        if let Takes::Header { limit: Some(limit) } = with.takes
            && made.len() + bcc_line.len() > limit
        {
            return Err(NotProtected::TooLarge.into());
        }
        let for_sent = part
            .names_bcc
            .then(|| [bcc_line.as_bytes(), &made[..]].concat());
        sealed.push(Sealed {
            agreed: order.agreed.clone(),
            internet_id,
            written_at: order.queued_at,
            offset_minutes,
            sender: sender.clone(),
            recipients,
            bytes: kept_bytes(store, made).await?,
            for_sent: match for_sent {
                Some(bytes) => Some(kept_bytes(store, bytes).await?),
                None => None,
            },
        });
    }
    Ok(sealed)
}

pub(super) const fn kind_of(is_smime: bool) -> KeyKind {
    if is_smime {
        KeyKind::Smime
    } else {
        KeyKind::OpenPgp
    }
}

/// Writes a message to a file of its own, and reads it again from there.
pub(super) async fn kept_bytes(store: &Store, bytes: Vec<u8>) -> Result<Bytes, NotSealed> {
    let store = store.clone();
    blocking(move || {
        let (copy, mut file) = store.begin_draft_copy()?;
        std::io::Write::write_all(&mut file, &bytes).map_err(NotSealed::Disk)?;
        let file = store.seal_draft_copy(copy, &file)?;
        Ok(Bytes {
            look: look(store.open_draft_copy(&file)?)?,
            file,
        })
    })
    .await
}

/// What encrypts, for the drafts of an account.
pub(super) fn closer_of(
    store: &Store,
    protects: Option<&Arc<dyn Protects>>,
    account: String,
) -> Option<Closer> {
    Some(Closer {
        store: store.clone(),
        protects: Arc::clone(protects?),
        account,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(address: &str) -> Recipient {
        Recipient::from(address.parse::<EmailAddress>().unwrap())
    }

    fn message(to: &[&str], bcc: &[&str]) -> Outgoing {
        let people = |all: &[&str]| all.iter().copied().map(person).collect();
        let time = SentTime::new(my_mail_model::Timestamp::from_unix_millis(0), 0);
        let mut message = Outgoing::new(person("me@example.com"), time, Seed::random().unwrap());
        (message.to, message.bcc) = (people(to), people(bcc));
        message
    }

    fn of(
        protection: Protection,
        to: &[&str],
        bcc: &[&str],
        takes: Takes,
    ) -> Vec<(bool, String, bool)> {
        let parts = parts(protection, &message(to, bcc), takes);
        let people = |part: &Part| {
            let all: Vec<_> = part
                .people
                .iter()
                .map(|one| one.address().to_string())
                .collect();
            all.join(" ")
        };
        parts
            .iter()
            .map(|part| (part.cover == Readers::ToAndCc, people(part), part.names_bcc))
            .collect()
    }

    const HEADER: Takes = Takes::Header { limit: None };

    /// The keys a message can be opened with stand in it, so nobody in Bcc is among those of another's part.
    #[test]
    fn everybody_in_bcc_gets_a_part_of_his_own() {
        let (to, bcc) = (
            ["a@example.com", "b@example.com"],
            ["c@example.com", "d@example.com"],
        );
        let everybody = "a@example.com b@example.com".to_owned();
        assert_eq!(
            of(Protection::Encrypted, &to, &bcc, Takes::Envelope),
            [
                (true, everybody.clone(), true),
                (true, "c@example.com".into(), false),
                (true, "d@example.com".into(), false)
            ]
        );
        // One that reads the header would send a part to everybody it names, so that names him alone.
        assert_eq!(
            of(Protection::Encrypted, &to, &bcc, HEADER),
            [
                (true, everybody, false),
                (false, "c@example.com".into(), false),
                (false, "d@example.com".into(), false)
            ]
        );
    }

    #[test]
    fn a_mail_to_people_in_bcc_alone_has_no_part_for_nobody() {
        let bcc = ["c@example.com", "d@example.com"];
        assert_eq!(
            of(Protection::Encrypted, &[], &bcc, Takes::Envelope),
            [
                (true, "c@example.com".into(), true),
                (true, "d@example.com".into(), false)
            ]
        );
        assert_eq!(of(Protection::Encrypted, &[], &bcc, HEADER).len(), 2);
    }

    /// A signature names nobody but its writer.
    #[test]
    fn a_mail_that_is_only_signed_is_one() {
        for takes in [Takes::Envelope, HEADER] {
            let made = of(
                Protection::Signed,
                &["a@example.com"],
                &["c@example.com"],
                takes,
            );
            assert_eq!(made, [(true, "a@example.com c@example.com".into(), true)]);
        }
    }
}
