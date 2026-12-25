//! How a mail gets to the server and out: the **way** its account's server has for that ([`Way`]), and one step on
//! it for one draft ([`Courier`]).
//!
//! The rest of the writing core never asks which provider an account is at. What differs is which way a mail goes,
//! and that decides here what is done for it and when one of its files is where it has to be. Drafts whose mail leaves from
//! this computer have a courier of their own ([`super::versions`]).

use std::future::Future;

use my_mail_graph::{AttachmentUpload, MessageId};
use my_mail_store::{DraftFile, DraftRow, Protection};

use super::record::graph_id;
use super::server_draft::{self, Cleared, Contents, End, Found, Leave};
use crate::mail::{At, Mailbox};

/// How a mail leaves its account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Way {
    /// The server has the draft with its files, and is told to send it.
    ServerDraft,
    /// The message is made here, whole, and its bytes are handed over.
    Parcel,
}

impl Way {
    /// The way of an account whose mail is there. One that cannot be reached for now is at a mail server: Microsoft can
    /// always be asked.
    pub(super) const fn from(at: &At) -> Self {
        if at.is_microsoft() {
            Self::ServerDraft
        } else {
            Self::Parcel
        }
    }

    /// The way of this draft, when its account's is `self`. What is signed or encrypted is made here, wherever it is from, and never saved
    /// readable at a server; and so is a mail about a meeting, which is no draft anywhere. A version of it that was laid there as a message is
    /// so removed as one, also when the draft is not encrypted any more.
    pub(super) fn of(self, row: &DraftRow) -> Self {
        if row.protection == Protection::None && row.copies.is_empty() && row.meeting.is_none() {
            self
        } else {
            Self::Parcel
        }
    }

    /// Whether this file of a draft is where it has to be for the mail to go: with the server, or here with its content.
    pub(super) const fn is_there(self, file: &DraftFile) -> bool {
        match self {
            Self::ServerDraft => file.server_id.is_some(),
            Self::Parcel => file.stored.is_some(),
        }
    }

    /// Whether nothing is left to do for any of these files: each is there, and none waits to be taken out.
    pub(super) fn has_all(self, files: &[DraftFile]) -> bool {
        files
            .iter()
            .all(|file| !file.dropped && self.is_there(file))
    }
}

/// One step of a draft's way.
pub(super) enum Errand<M> {
    /// The server gets the newest text.
    Text(Leave),
    /// It is looked whether what goes out is what is here.
    Check,
    /// It goes out, just as it was compared.
    Send(Box<Cleared<M>>, my_mail_compose::AttemptId),
    /// It is looked whether it went out.
    Look,
    /// The server's copy is thrown away, and then the draft. `is_last`: one that was asked for and is still not there is
    /// waited for no more.
    Discard { is_last: bool },
}

/// One draft's way to the server and out.
pub(super) enum Courier<M> {
    ServerDraft(server_draft::Courier<M>),
}

impl<M: Mailbox> Courier<M> {
    /// Does it for the draft as it is in `row`.
    pub(super) async fn run(self, errand: Errand<M>, row: DraftRow) -> End<M> {
        match self {
            Self::ServerDraft(courier) => match errand {
                Errand::Text(leave) => End::Text(courier.save(leave).await),
                Errand::Check => End::Checked(courier.check(&row).await),
                Errand::Send(cleared, attempt) => courier.send(*cleared, attempt).await,
                Errand::Look => {
                    let copy = row.server.as_ref();
                    match copy.and_then(|copy| graph_id(&copy.id)) {
                        Some(message) => courier.look(message).await,
                        // It was never saved, so it was never sent.
                        None => End::Looked(Ok(Found::Gone)),
                    }
                }
                Errand::Discard { is_last } => End::Discarded(courier.discard(&row, is_last).await),
            },
        }
    }

    /// Brings a file of the draft `row` there, or takes one out that the user removed. `upload` goes on where it
    /// stopped.
    pub(super) async fn file(
        self,
        row: DraftRow,
        file: DraftFile,
        upload: Option<Box<AttachmentUpload>>,
        progress: impl FnMut(u64) + Send,
        cancel: impl Future<Output = ()> + Send,
    ) -> End<M> {
        match self {
            Self::ServerDraft(courier) => courier.file(row, file, upload, progress, cancel).await,
        }
    }

    /// Whether something else went out than was there right before.
    pub(super) async fn went_otherwise(self, message: &MessageId, had: &Contents) -> bool {
        match self {
            Self::ServerDraft(courier) => courier.went_otherwise(message, had).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use my_mail_model::SafeFileName;

    use super::*;

    /// A file with these: the server's, its copy here, taken out by the user.
    fn file(on_server: bool, is_here: bool, dropped: bool) -> DraftFile {
        DraftFile {
            sealed_size: None,
            sealed_for: None,
            id: 1,
            name: SafeFileName::new("plan.pdf"),
            media_type: "application/pdf".to_owned(),
            size: 3,
            content_id: None,
            server_id: on_server.then(|| "a1".parse().unwrap()),
            asked: false,
            stored: is_here.then(|| "copy".to_owned()),
            sha256: None,
            origin: None,
            dropped,
            hidden: None,
        }
    }

    #[test]
    fn a_file_has_to_be_where_the_way_begins() {
        for (on_server, is_here) in [(false, false), (false, true), (true, false), (true, true)] {
            let file = file(on_server, is_here, false);
            assert_eq!(Way::ServerDraft.is_there(&file), on_server);
            assert_eq!(Way::Parcel.is_there(&file), is_here);
        }
    }

    #[test]
    fn a_file_that_is_missing_or_still_has_to_go_holds_the_mail() {
        for way in [Way::ServerDraft, Way::Parcel] {
            let there = || file(true, true, false);
            assert!(way.has_all(&[]));
            assert!(way.has_all(&[there(), there()]));
            assert!(!way.has_all(&[there(), file(false, false, false)]));
            assert!(!way.has_all(&[there(), file(true, true, true)]));
        }
    }

    #[test]
    fn only_microsoft_is_told_to_send_what_it_has() {
        assert_eq!(Way::from(&At::Microsoft), Way::ServerDraft);
        for at in [At::Paused, At::Over, At::Unknown] {
            assert_eq!(Way::from(&at), Way::Parcel);
        }
    }
}
