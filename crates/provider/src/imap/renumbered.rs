//! A folder the server numbered anew: what is in it now, so that the store finds its messages again
//! ([`Store::match_renumbered`](my_mail_store::Store::match_renumbered)).

use my_mail_imap::{FolderRef, Uid, UidSet};
use my_mail_model::ServerId;
use my_mail_store::Renumbered;

use super::pages::read_all;
use super::{ImapMailbox, ids, map, validity_of};
use crate::error::ProviderError;
use crate::sync::RenumberedPart;

/// How many messages a part has. The store takes a thousand at most.
const PART: u64 = 500;

impl ImapMailbox {
    /// A part of what is in the folder under its numbers of now, the newest first; those below `before`, when it is given.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`].
    pub async fn renumbered(
        &self,
        folder: &ServerId,
        before: Option<u32>,
    ) -> Result<RenumberedPart, ProviderError> {
        let place = self.place(folder)?;
        if !place.holds_messages {
            return Ok(RenumberedPart::default());
        }
        let mut connection = self.connection_for(&place.name).await?;
        let validity = validity_of(&mut connection, &place.name).await?;
        let at = FolderRef {
            name: &place.name,
            validity,
        };
        let mut uids = connection.list_uids(at).await?;
        if let Some(before) = before {
            uids = match (Uid::new(1), before.checked_sub(1).and_then(Uid::new)) {
                (Some(first), Some(last)) => uids.intersection(&UidSet::range(first, last)),
                _ => UidSet::new(),
            };
        }
        let (part, older) = uids.split_newest(PART);
        let next = part.first().filter(|_| !older.is_empty()).map(Uid::get);
        let (records, _) = read_all(&mut connection, at, part).await?;
        let found = records
            .iter()
            .filter(|record| !record.flags.deleted)
            .filter_map(|record| {
                let placed = map::placed(folder, validity, record, None);
                Some(Renumbered {
                    server_id: placed.message.server_id,
                    internet_id: placed.internet_id?,
                    received_at: placed.message.received_at,
                    size: placed.message.size?,
                })
            })
            .collect();
        Ok(RenumberedPart {
            every: ids::every(folder),
            numbering: ids::numbering(folder, validity),
            found,
            next,
        })
    }
}
