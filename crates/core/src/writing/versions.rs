//! Drafts at a mail server and at Gmail, where every version of a draft is another message, and encrypted drafts everywhere.
//!
//! - **Of an encrypted draft only what its writer alone can open goes up** ([`super::own_draft`]), at Microsoft too, whose own drafts are
//!   written by its server and so are readable. One that is only signed is saved nowhere: readable, it would be a mail with the same words
//!   and without the signature.
//! - **Nothing else puts a draft there**, and [`Courier::made`] alone says what goes up and whether whoever reads the mailbox can read it.
//! - **A version is noted before the server is asked to take it** ([`DraftCopyState::Asked`]). After a lost answer, or a start after
//!   my-mail was killed, it is looked for by its `Message-ID`; until it is found, or [`WritingConfig::late_patience`] is over, no other
//!   goes up beside it. So a draft is never there twice.
//! - **The version before goes only when the new one was seen**, and only when it is still ours. What another device made of it stays: at a
//!   mail server that is a message of its own, and at Gmail it is the same draft. Of both the user hears.
//! - **One that is gone without us was sent, changed or deleted elsewhere**, and nobody can say which. It is forgotten in the same step in
//!   which that is written down of the draft ([`DraftRow::was_gone`]), and nothing else is: other versions may be there. The hub says it of a
//!   mail that is open, and one on its way out waits for an answer.
//! - A file is in every version anew. So a draft is not saved with every pause of the writer, and a large one only when its window closes
//!   ([`super::parcels`]).
//!
//! [`WritingConfig::late_patience`]: crate::writing::WritingConfig::late_patience

use std::io::Read as _;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use my_mail_compose::Sender;
use my_mail_graph::{GraphError, LARGEST_WHOLE, MessageId};
use my_mail_mime::Seed;
use my_mail_model::{AccountId, DraftId, FolderRole, InternetId, ServerId, Timestamp};
use my_mail_provider::ErrorKind;
use my_mail_provider::gmail_post::{
    AtGmail, GmailPost, GmailPostError, GmailSaved, GmailStands, GmailTakenBack, GmailText,
};
use my_mail_provider::imap::{
    ImapMailbox, Kept, KeptDraft, OldDraft, OwnCopy, OwnLook, OwnMessage, StillThere,
};
use my_mail_provider::post::MarkError;
use my_mail_store::{
    DraftBefore, DraftCopy, DraftCopyState, DraftFile, DraftRow, NewDraftCopy, Protection,
    SeenDraftCopy, Store, StoreError,
};

use super::closing::Closer;
use super::mailing::{AtMicrosoft, Looks, Seen};
use super::own_draft;
use super::record::{Answered, Fields, graph_id, revive};
use super::seal::{self, Bytes, NotSealed, Wanted};
use super::server_draft::{Discarded, Left, Other, TextEnd, Trouble};

/// Where the versions of a draft are.
#[derive(Clone)]
pub(super) enum Place {
    /// In the folder for drafts of a mail server.
    Server(ImapMailbox),
    /// In a draft at Gmail.
    Gmail(GmailPost),
    /// A message in Drafts at Microsoft, which is only there for what is encrypted.
    Microsoft(Arc<dyn AtMicrosoft>),
}

/// How the draft at the server stands, right before its mail goes out from here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Stands {
    /// Nothing speaks against sending. At Gmail the mail is laid into this draft.
    Ours(Option<AtGmail>),
    /// It is not there any more: another device sent it, or deleted it.
    Gone,
    /// Another device made something else of it, which stays there.
    Changed {
        other: Other,
        /// Versions nobody answered for, which are in that one if they are anywhere.
        copies: Vec<i64>,
    },
}

/// A version, ready to go up.
pub(super) struct Made {
    /// Its `Message-ID`, which no other version has.
    pub(super) internet_id: InternetId,
    pub(super) bytes: Bytes,
    /// Whether whoever reads the mailbox can read it.
    pub(super) is_readable: bool,
}

/// The files that are in a version made now: those whose content is here, and of which the user hasn't to say something first
/// ([`DraftFile::asks`]).
pub(super) fn files_in(row: &DraftRow) -> Vec<i64> {
    let files = row.files.iter();
    files
        .filter(|file| !file.dropped && file.stored.is_some() && !file.asks())
        .map(|file| file.id)
        .collect()
}

/// Whether something of the draft is known here alone, so that the server's never takes its place and it is never tidied away: somebody who
/// is no address yet, or a question about a file that the user hasn't answered.
pub(super) fn has_more_here(row: &DraftRow) -> bool {
    Fields::read(&row.fields).has_loose_recipient() || row.files.iter().any(DraftFile::asks)
}

/// The version that is the draft at the server of its account.
pub(super) fn there(row: &DraftRow) -> Option<&DraftCopy> {
    let mut copies = row.copies.iter();
    copies.find(|copy| copy.state == DraftCopyState::There && copy.account == row.account)
}

/// Whether the server has the draft as it is here, as far as its files are here.
pub(super) fn is_saved(row: &DraftRow) -> bool {
    there(row).is_some_and(|copy| copy.revision == row.revision && copy.files == files_in(row))
}

/// Whether something of the draft is still to be found or removed there.
pub(super) fn is_untidy(row: &DraftRow) -> bool {
    let mut copies = row.copies.iter();
    copies.any(|copy| copy.state != DraftCopyState::There)
}

/// Whether the content of a file is in a version of the draft and not here: that version must stay until it is.
pub(super) fn is_only_there(row: &DraftRow, file: &DraftFile) -> bool {
    file.stored.is_none()
        && !file.dropped
        && file.origin.as_ref().is_some_and(|origin| {
            let mut copies = row.copies.iter();
            copies.any(|copy| {
                copy.account == origin.account && copy.server_id.as_ref() == Some(&origin.message)
            })
        })
}

/// The same of a file that only the draft at Microsoft has, which was left behind there.
pub(super) fn is_only_in_draft(row: &DraftRow, file: &DraftFile) -> bool {
    let copy = row.server.as_ref();
    file.stored.is_none()
        && !file.dropped
        && file
            .origin
            .as_ref()
            .zip(copy)
            .is_some_and(|(origin, copy)| {
                origin.account == row.account && origin.message == copy.id
            })
}

/// Whether a server may have this draft in a form that whoever reads the mailbox can read. Not one that goes out signed or encrypted, be it
/// in the outbox or only to be so: what is written in it is nobody else's to read, or there would be a mail there with the same words and
/// without the signature.
pub(super) fn may_be_readable(row: &DraftRow) -> bool {
    let order = row.outbox.as_ref();
    row.protection == Protection::None
        && order.is_none_or(|order| order.agreed.protection == Protection::None)
}

/// Makes the readable version of a draft that goes to its server. `None`: this draft [may not be readable](may_be_readable) there; then
/// the server is asked for nothing.
pub(super) async fn make(
    store: &Store,
    row: DraftRow,
    body: String,
    from: Sender,
) -> Result<Option<Made>, NotSealed> {
    if !may_be_readable(&row) {
        return Ok(None);
    }
    let (is_wanted, wanted) = Wanted::new();
    let store = store.clone();
    let made = tokio::task::spawn_blocking(move || readable(&store, &row, &body, from, &is_wanted));
    let made = made.await.map_err(|_| NotSealed::Stopped)?;
    drop(wanted);
    made.map(Some)
}

/// The draft as it is written, with everybody in Bcc. What is typed as a recipient and is no address, and a file that is not
/// among [`files_in`], are not in it. Blocks.
fn readable(
    store: &Store,
    row: &DraftRow,
    body: &str,
    from: Sender,
    is_wanted: &AtomicBool,
) -> Result<Made, NotSealed> {
    let fields = Fields::read(&row.fields);
    let read = revive(row, &fields, body, from, &[]);
    if read.is_cut || !read.embedded.is_empty() {
        return Err(NotSealed::Unreadable);
    }
    let mut draft = read.draft;
    seal::cover(&mut draft, &fields.protection);
    let files = files_in(row);
    draft.attachments.retain(|file| files.contains(&file.id.0));
    let seed = Seed::random().map_err(seal::refused)?;
    let (internet_id, bytes) = seal::draft_of(store, row, &mut draft, seed, is_wanted)?;
    Ok(Made {
        internet_id,
        bytes,
        is_readable: true,
    })
}

/// The folder of `account` with this role, whose name `mailbox` knows from then on.
pub(super) async fn folder_at(
    store: &Store,
    account: AccountId,
    mailbox: Option<&ImapMailbox>,
    role: FolderRole,
) -> Result<Option<ServerId>, StoreError> {
    let folders = store.folders(account).await?;
    let folder = folders.into_iter().find(|folder| folder.role == role);
    let Some(folder) = folder.map(|folder| folder.server_id) else {
        return Ok(None);
    };
    // The sync tells the mailbox where its folders are, and right after a start it did not yet. All of them, as a message of Gmail's lies in another
    // folder than the one that shows it.
    if let Some(mailbox) = mailbox
        && mailbox.paths().path(&folder).is_none()
    {
        for (folder, path) in &store.folder_addresses(account).await? {
            mailbox.paths().learn(folder, path);
        }
    }
    Ok(Some(folder))
}

/// One draft's way to its server.
pub(super) struct Courier {
    pub(super) store: Store,
    pub(super) place: Place,
    pub(super) draft: DraftId,
    pub(super) account: AccountId,
    /// Whom it is from. `None` when the account is not here any more: then nothing new goes up.
    pub(super) from: Option<Sender>,
    /// What encrypts for it. `None` where nothing can be encrypted: then no encrypted draft goes up.
    pub(super) closer: Option<Closer>,
    /// How long a version nobody answered for may still arrive.
    pub(super) patience: Duration,
    /// It was tried often enough to remove what is left of older versions: one the server does not show is not asked for any more.
    pub(super) is_last_tidy: bool,
    /// Where a test holds a save that is about to write down what the server has.
    #[cfg(test)]
    pub(super) save_gate: std::sync::Arc<super::tests::StepGate>,
}

fn is_asked(copy: &DraftCopy) -> bool {
    copy.state == DraftCopyState::Asked
}

fn own_copy(copy: &DraftCopy) -> Option<OwnCopy> {
    Some(OwnCopy {
        server_id: copy.server_id.clone()?,
        internet_id: copy.internet_id.clone(),
        size: copy.size,
    })
}

fn seen(copy: &OwnCopy) -> SeenDraftCopy {
    SeenDraftCopy {
        server_id: copy.server_id.clone(),
        size: copy.size,
        remote: None,
    }
}

/// What is noted of a version at a mail server that said it took it, and was not to be seen there after that.
const TAKEN: &str = "taken";

fn was_taken(copy: &DraftCopy) -> bool {
    copy.remote.as_deref() == Some(TAKEN)
}

/// Where a version stands at Gmail.
fn at_gmail(copy: &DraftCopy) -> Option<AtGmail> {
    let at = AtGmail::from_text(copy.remote.as_deref()?);
    if at.is_none() {
        tracing::error!("it cannot be read where a draft lies at Gmail");
    }
    at
}

/// Where to look for a draft at Gmail that was asked for, and has no number yet.
fn asked_anew(copy: &DraftCopy) -> Option<AtGmail> {
    let at = Some(copy).filter(|copy| copy.state == DraftCopyState::Asked);
    at.and_then(at_gmail).filter(|at| at.draft_id().is_none())
}

/// The versions of `row` that were laid into this draft at Gmail, or asked for with it.
fn laid_into(row: &DraftRow, at: &AtGmail) -> Vec<i64> {
    let is_in = |copy: &&DraftCopy| {
        at_gmail(copy).is_some_and(|one| match at.draft_id() {
            Some(number) => one.draft_id() == Some(number),
            None => one.to_text() == at.to_text(),
        })
    };
    row.copies
        .iter()
        .filter(is_in)
        .map(|copy| copy.id)
        .collect()
}

/// What is noted of a version at Microsoft.
struct AtOffice {
    /// The sum of what is encrypted in it: whatever its server makes of the rest, this is ours.
    payload: String,
    /// How it was seen there last ([`Seen::sum`], [`Seen::frame`]).
    seen: Option<(String, String)>,
}

impl AtOffice {
    fn to_text(&self) -> String {
        match &self.seen {
            Some((sum, frame)) => format!("{}:{sum}:{frame}", self.payload),
            None => self.payload.clone(),
        }
    }

    fn of(copy: &DraftCopy) -> Option<Self> {
        let mut parts = copy.remote.as_deref()?.split(':').map(str::to_owned);
        Some(Self {
            payload: parts.next()?,
            seen: parts.next().zip(parts.next()),
        })
    }
}

/// [`NewDraftCopy::remote`] of an encrypted draft that was opened from Microsoft, where it looked like this.
pub(super) fn remote_at_office(payload: String, seen: &Seen) -> String {
    let seen = Some((seen.sum.clone(), seen.frame.clone()));
    AtOffice { payload, seen }.to_text()
}

/// How a version at Microsoft stands.
enum Stand {
    /// As it was laid there.
    Ours(MessageId, Seen),
    Gone,
    Changed(Other),
}

fn names(row: &DraftRow) -> Vec<InternetId> {
    let copies = row.copies.iter();
    copies.map(|copy| copy.internet_id.clone()).collect()
}

/// Whether nobody knows what became of it: the request can still come through, or did. Every other error is a no.
fn is_unknown(error: &GmailPostError) -> bool {
    matches!(error, GmailPostError::Gmail(error) if matches!(error, my_mail_gmail::GmailError::OutcomeUnknown(_)))
}

impl Courier {
    async fn row(&self) -> Result<Option<DraftRow>, StoreError> {
        let row = self.store.draft(self.draft).await?;
        Ok(row.filter(|row| row.account == self.account))
    }

    async fn note(&self, row: &DraftRow, made: &Made, remote: Option<String>) -> Asked {
        let new = NewDraftCopy {
            internet_id: made.internet_id.clone(),
            size: made.bytes.look.facts.len,
            revision: row.revision,
            files: files_in(row),
            is_readable: made.is_readable,
            remote,
        };
        self.store
            .ask_draft_copy(self.draft, self.account, new)
            .await
    }

    /// Whether a version that was asked for then is waited for no more. A time that is still to come says nothing: the clock was set.
    fn is_over(&self, copy: &DraftCopy) -> bool {
        let passed = Timestamp::now()
            .unix_millis()
            .saturating_sub(copy.asked_at.unix_millis());
        u64::try_from(passed).map_or(true, |passed| {
            Duration::from_millis(passed) >= self.patience
        })
    }

    // ----- Saving -----

    /// Takes the draft there as it is now, unless it is there, and tidies up what was left there before.
    pub(super) async fn save(&self) -> Result<TextEnd, Trouble> {
        let Some(row) = self.row().await? else {
            return Ok(TextEnd::Gone);
        };
        if row.dropped || row.outbox.is_some() {
            // Somebody else decides what becomes of it now.
            return Ok(TextEnd::Saved);
        }
        match &self.place {
            Place::Server(mailbox) => self.save_at_server(mailbox, row).await,
            Place::Gmail(post) => self.save_at_gmail(post, row).await,
            Place::Microsoft(post) => self.save_at_microsoft(&**post, row).await,
        }
    }

    /// The draft as it is stored now, made ready. `None`: nothing goes up.
    async fn made(&self) -> Result<Option<(DraftRow, Made)>, Trouble> {
        let Some(row) = self.row().await? else {
            return Ok(None);
        };
        if row.protection == Protection::Encrypted {
            return self.made_sealed().await;
        }
        // At Microsoft a readable draft is not a message of ours.
        if !may_be_readable(&row) || matches!(self.place, Place::Microsoft(_)) {
            return Ok(None);
        }
        let (Some((row, body)), Some(from)) =
            (self.store.whole_draft(self.draft).await?, self.from.clone())
        else {
            return Ok(None);
        };
        if row.account != self.account || row.dropped {
            return Ok(None);
        }
        // What it is made of is in `row`, also when it is changed meanwhile.
        let made = make(&self.store, row.clone(), body, from).await;
        let made = made.map_err(Trouble::Unmade)?;
        Ok(made.map(|made| (row, made)))
    }

    /// The same of an encrypted draft. While its key can't be used it stays on this computer.
    async fn made_sealed(&self) -> Result<Option<(DraftRow, Made)>, Trouble> {
        let read = self.store.draft_and_text(self.draft).await?;
        let (Some((row, text)), Some(from), Some(closer)) = (read, self.from.clone(), &self.closer)
        else {
            return Ok(None);
        };
        // It may be another one by now.
        if row.account != self.account || row.dropped || row.protection != Protection::Encrypted {
            return Ok(None);
        }
        match own_draft::make(closer, &row, text, from).await {
            Ok(Some((internet_id, bytes))) => {
                let made = Made {
                    internet_id,
                    bytes,
                    is_readable: false,
                };
                Ok(Some((row, made)))
            }
            Ok(None) => Ok(None),
            Err(NotSealed::Protection(error)) => {
                tracing::info!(%error, "an encrypted draft stays on this computer for now");
                Ok(None)
            }
            Err(error) => Err(Trouble::Unmade(error)),
        }
    }

    async fn save_at_server(
        &self,
        mailbox: &ImapMailbox,
        row: DraftRow,
    ) -> Result<TextEnd, Trouble> {
        let folder = folder_at(&self.store, self.account, Some(mailbox), FolderRole::Drafts);
        let Some(folder) = folder.await? else {
            return Ok(TextEnd::OnlyHere);
        };
        self.find_asked(mailbox, &folder, &row).await?;
        let Some(row) = self.row().await? else {
            return Ok(TextEnd::Gone);
        };
        if is_saved(&row) {
            self.tidy_at_server(mailbox, &row).await?;
            return Ok(TextEnd::Saved);
        }
        let Some((row, made)) = self.made().await? else {
            return Ok(TextEnd::OnlyHere);
        };
        let Some(number) = self.note(&row, &made, None).await? else {
            return Ok(TextEnd::Gone);
        };
        let file = self.store.open_draft_copy(&made.bytes.file)?;
        let mut source = tokio::fs::File::from_std(file);
        let message = OwnMessage {
            internet_id: &made.internet_id,
            source: &mut source,
            size: made.bytes.look.facts.len,
            date: None,
            was_tried: false,
        };
        let old = there(&row).and_then(own_copy);
        match mailbox.save_draft(&folder, old.as_ref(), message).await {
            Ok(KeptDraft {
                new: Kept::There(copy),
                old: before,
            }) => {
                #[cfg(test)]
                self.save_gate.pass();
                let before = match before {
                    OldDraft::Left | OldDraft::Unseen => DraftBefore::Stays,
                    OldDraft::Gone => DraftBefore::Gone,
                    // One that is not ours is nobody's concern here any more.
                    OldDraft::None | OldDraft::Same | OldDraft::Removed | OldDraft::NotOurs => {
                        DraftBefore::Done
                    }
                };
                self.store
                    .draft_copy_there(number, seen(&copy), before)
                    .await?;
            }
            // It may be there: it is looked for before anything else goes up.
            Ok(KeptDraft { new, old: before }) => {
                if new == Kept::Unseen {
                    let noted = self.store.set_draft_copy_remote(number, TAKEN.to_owned());
                    noted.await?;
                }
                if before == OldDraft::Gone
                    && let Some(gone) = there(&row)
                {
                    let noted = self.store.draft_copies_gone(self.draft, vec![gone.id]);
                    noted.await?;
                }
                return Err(Trouble::NotMadeYet);
            }
            Err(error) => {
                if !matches!(
                    error.kind(),
                    ErrorKind::OutcomeUnknown | ErrorKind::Cancelled
                ) {
                    self.store.forget_draft_copy(number).await?;
                }
                return Err(Trouble::Server(error));
            }
        }
        if let Some(row) = self.row().await? {
            self.tidy_at_server(mailbox, &row).await?;
        }
        Ok(TextEnd::Saved)
    }

    /// Finds the versions nobody answered for. An error as long as one may still arrive: no other goes up beside it.
    async fn find_asked(
        &self,
        mailbox: &ImapMailbox,
        folder: &ServerId,
        row: &DraftRow,
    ) -> Result<(), Trouble> {
        let mut may_come = false;
        let asked = row.copies.iter();
        for copy in asked.filter(|copy| copy.state == DraftCopyState::Asked) {
            let look = mailbox.find_own(folder, &copy.internet_id, copy.size);
            match look.await.map_err(Trouble::Server)? {
                OwnLook::There(found) => {
                    let there =
                        self.store
                            .draft_copy_there(copy.id, seen(&found), DraftBefore::Stays);
                    there.await?;
                }
                // It was there: the server said so, or something else has the name that nobody but us gave. So another device took it
                // away, or made something else of it.
                look if self.is_over(copy) && (look == OwnLook::Unsure || was_taken(copy)) => {
                    let gone = self.store.draft_copies_gone(self.draft, vec![copy.id]);
                    gone.await?;
                }
                _ if self.is_over(copy) => {
                    tracing::info!("a version of a draft never arrived");
                    self.store.forget_draft_copy(copy.id).await?;
                }
                OwnLook::Unsure => {
                    self.has_our_name(copy).await?;
                    may_come = true;
                }
                OwnLook::Nothing => may_come = true,
            }
        }
        if may_come {
            Err(Trouble::NotMadeYet)
        } else {
            Ok(())
        }
    }

    /// Something at the server has the name of a version nobody answered for, and isn't that one: so ours arrived, and another device made
    /// something else of it. It is written down, for it may send that, and then nothing is there any more. A server that couldn't describe what it
    /// found counts too: then the user is asked once too often, and nothing goes twice.
    async fn has_our_name(&self, copy: &DraftCopy) -> Result<(), Trouble> {
        if !was_taken(copy) {
            let noted = self.store.set_draft_copy_remote(copy.id, TAKEN.to_owned());
            noted.await?;
        }
        Ok(())
    }

    /// Removes the versions another one took the place of. One that stays is tried again another time: the draft is saved.
    async fn tidy_at_server(&self, mailbox: &ImapMailbox, row: &DraftRow) -> Result<(), Trouble> {
        let new = there(row).and_then(own_copy);
        let leaving = row.copies.iter();
        for copy in leaving.filter(|copy| copy.state == DraftCopyState::Leaving) {
            let Some(old) = own_copy(copy) else {
                continue;
            };
            let removed = match &new {
                Some(new) => mailbox.remove_old(&old, new).await,
                // The one that took its place is somebody else's by now.
                None => mailbox.remove_draft(&old).await,
            };
            match removed {
                Ok(OldDraft::Left) => {}
                Ok(OldDraft::Unseen) if !self.is_last_tidy => {}
                Ok(_) => self.store.forget_draft_copy(copy.id).await?,
                Err(error) => {
                    tracing::debug!(%error, "an older version of a draft is still there");
                }
            }
        }
        Ok(())
    }

    async fn save_at_gmail(&self, post: &GmailPost, row: DraftRow) -> Result<TextEnd, Trouble> {
        if is_saved(&row) {
            return self.tidy_at_gmail(post, &row).await;
        }
        let Some((row, made)) = self.made().await? else {
            return Ok(TextEnd::OnlyHere);
        };
        // The number of the draft is in the newest version that has one; before there is any, what was asked for says how to look.
        let known =
            there(&row).or_else(|| row.copies.iter().rev().find(|one| one.remote.is_some()));
        let so_far = known.and_then(at_gmail);
        let Some(number) = self
            .note(&row, &made, so_far.as_ref().map(AtGmail::to_text))
            .await?
        else {
            return Ok(TextEnd::Gone);
        };
        let text = GmailText {
            internet_id: made.internet_id.clone(),
            bytes: self.read(&made.bytes).await?.into(),
        };
        let mut ours = names(&row);
        ours.push(made.internet_id.clone());
        let thread = conversation(&self.store, self.account, Fields::read(&row.fields).answers);
        let thread = thread.await;
        let note = async |at: AtGmail| -> Result<(), MarkError> {
            let noted = self
                .store
                .set_draft_copy_remote(number, at.to_text())
                .await?;
            // Without its row nobody would know of what is made now.
            noted
                .then_some(())
                .ok_or_else(|| "the draft is gone".into())
        };
        let mut so_far = so_far;
        let mut gone: Vec<i64> = Vec::new();
        loop {
            let saved = post.save(
                &text,
                thread.as_ref(),
                so_far.as_ref(),
                &ours,
                self.patience,
                &note,
            );
            match saved.await {
                Ok(GmailSaved::There { at, message }) => {
                    #[cfg(test)]
                    self.save_gate.pass();
                    let seen = SeenDraftCopy {
                        server_id: message,
                        size: made.bytes.look.facts.len,
                        remote: Some(at.to_text()),
                    };
                    let before = DraftBefore::Done;
                    self.store.draft_copy_there(number, seen, before).await?;
                    // A draft that was only asked for is this one, or never came.
                    for copy in &row.copies {
                        if asked_anew(copy).is_some() {
                            self.store.forget_draft_copy(copy.id).await?;
                        }
                    }
                    return Ok(TextEnd::Saved);
                }
                Ok(GmailSaved::NotYet) => {
                    self.store.forget_draft_copy(number).await?;
                    return Err(Trouble::NotMadeYet);
                }
                Err(GmailPostError::Gone) => {
                    let Some(at) = &so_far else {
                        return Err(GmailPostError::Gone.into());
                    };
                    // Sent or deleted elsewhere: nobody can say which. What is written here is a draft all the same, and a new one.
                    let copies = laid_into(&row, at);
                    gone.extend(&copies);
                    self.store.draft_copies_gone(self.draft, copies).await?;
                    // One without an answer, from the last time it was tried, is looked for first.
                    let mut others = row.copies.iter().rev();
                    so_far = others
                        .find_map(|copy| asked_anew(copy).filter(|_| !gone.contains(&copy.id)));
                }
                Err(GmailPostError::ChangedElsewhere) => {
                    let so_far = so_far.as_ref();
                    let other = self.other(post, so_far, &ours).await?;
                    self.forget_asked(&row, number).await?;
                    return Ok(TextEnd::Parted(other));
                }
                Err(error) => {
                    if !is_unknown(&error) {
                        self.store.forget_draft_copy(number).await?;
                    }
                    return Err(error.into());
                }
            }
        }
    }

    /// How this version at Microsoft stands.
    async fn stand(&self, post: &dyn AtMicrosoft, copy: &DraftCopy) -> Result<Stand, Trouble> {
        let Some(id) = copy.server_id.as_ref().and_then(graph_id) else {
            return Ok(Stand::Gone);
        };
        self.stand_of(post, copy, id).await
    }

    /// The same of the message `id`, which has its `Message-ID`.
    async fn stand_of(
        &self,
        post: &dyn AtMicrosoft,
        copy: &DraftCopy,
        id: MessageId,
    ) -> Result<Stand, Trouble> {
        let seen = match post.look(&self.store, self.account, &id).await? {
            // One in Deleted Items was deleted by another device.
            Looks::Draft(seen) if !seen.is_deleted => seen,
            Looks::Draft(_) | Looks::Sent | Looks::Gone => return Ok(Stand::Gone),
        };
        let known = AtOffice::of(copy);
        let before = known.as_ref().and_then(|known| known.seen.as_ref());
        let is_ours = if before.is_some_and(|(sum, _)| *sum == seen.sum) {
            true
        } else if seen.has_text || before.is_some_and(|(_, frame)| *frame != seen.frame) {
            // Somebody wrote into it, or changed whom it is to.
            false
        } else {
            // Its server may only say it in other words. What is encrypted in it tells.
            let payload = own_draft::payload_of(post.whole(&id).await?).await?;
            payload.is_some() && payload == known.map(|known| known.payload)
        };
        if is_ours {
            return Ok(Stand::Ours(id, seen));
        }
        Ok(Stand::Changed(Other {
            account: self.account,
            id: id.as_str().parse().ok(),
            changed_at: seen.changed_at,
            files: Some(seen.files),
        }))
    }

    /// Notes that a version is there, as it was seen.
    async fn is_at_office(
        &self,
        (number, size): (i64, u64),
        (id, seen): (&MessageId, &Seen),
        payload: String,
        before: DraftBefore,
    ) -> Result<(), Trouble> {
        let server_id = id.as_str().parse();
        let there = SeenDraftCopy {
            server_id: server_id
                .map_err(|_| GraphError::InvalidInput("the message's id is none"))?,
            size,
            remote: Some(remote_at_office(payload, seen)),
        };
        Ok(self.store.draft_copy_there(number, there, before).await?)
    }

    /// Finds a version at Microsoft that nobody answered for. `None`: it isn't there. One that another program made something else of is none
    /// of ours any more.
    async fn find_at_office(
        &self,
        post: &dyn AtMicrosoft,
        copy: &DraftCopy,
    ) -> Result<Option<(MessageId, Seen)>, Trouble> {
        let found = post.find(copy.internet_id.as_str().to_owned()).await?;
        let Some(id) = found else {
            return Ok(None);
        };
        Ok(match self.stand_of(post, copy, id).await? {
            Stand::Ours(id, seen) => Some((id, seen)),
            Stand::Gone | Stand::Changed(_) => None,
        })
    }

    async fn save_at_microsoft(
        &self,
        post: &dyn AtMicrosoft,
        row: DraftRow,
    ) -> Result<TextEnd, Trouble> {
        let mut may_come = false;
        for copy in row.copies.iter().filter(|copy| is_asked(copy)) {
            if let Some((id, seen)) = self.find_at_office(post, copy).await? {
                let payload = AtOffice::of(copy).map(|at| at.payload).unwrap_or_default();
                let which = (copy.id, copy.size);
                self.is_at_office(which, (&id, &seen), payload, DraftBefore::Stays)
                    .await?;
            } else if self.is_over(copy) {
                tracing::info!("a version of a draft never arrived");
                self.store.forget_draft_copy(copy.id).await?;
            } else {
                may_come = true;
            }
        }
        if may_come {
            return Err(Trouble::NotMadeYet);
        }
        let Some(row) = self.row().await? else {
            return Ok(TextEnd::Gone);
        };
        if is_saved(&row) {
            self.tidy_at_microsoft(post, &row).await;
            return Ok(TextEnd::Saved);
        }
        let files = files_in(&row);
        let files = row.files.iter().filter(|file| files.contains(&file.id));
        let size = files.fold(0_u64, |size, file| size.saturating_add(file.size));
        if size > LARGEST_WHOLE as u64 {
            return Ok(TextEnd::OnlyHere);
        }
        let Some((row, made)) = self.made().await? else {
            return Ok(TextEnd::OnlyHere);
        };
        let size = made.bytes.look.facts.len;
        if size > LARGEST_WHOLE as u64 {
            tracing::info!(size, "Microsoft takes no encrypted draft of this size");
            return Ok(TextEnd::OnlyHere);
        }
        let before = match there(&row) {
            None => DraftBefore::Done,
            Some(copy) => match self.stand(post, copy).await? {
                Stand::Ours(..) => DraftBefore::Stays,
                Stand::Gone => DraftBefore::Gone,
                Stand::Changed(other) => return Ok(TextEnd::Parted(other)),
            },
        };
        let bytes = self.read(&made.bytes).await?;
        let payload = own_draft::payload_of(bytes.clone()).await?;
        // What can't be read again is not what was to be made.
        let payload = payload.ok_or(Trouble::Unreadable)?;
        let at = AtOffice {
            payload: payload.clone(),
            seen: None,
        };
        let Some(number) = self.note(&row, &made, Some(at.to_text())).await? else {
            return Ok(TextEnd::Gone);
        };
        let id = match post.lay(bytes).await {
            Ok(id) => id,
            Err(error) => {
                if !matches!(error, GraphError::OutcomeUnknown(_)) {
                    self.store.forget_draft_copy(number).await?;
                }
                return Err(error.into());
            }
        };
        // Until it was seen it is only asked for, and is looked for before anything else goes up.
        let Looks::Draft(seen) = post.look(&self.store, self.account, &id).await? else {
            return Err(Trouble::NotMadeYet);
        };
        #[cfg(test)]
        self.save_gate.pass();
        self.is_at_office((number, size), (&id, &seen), payload, before)
            .await?;
        if let Some(row) = self.row().await? {
            self.tidy_at_microsoft(post, &row).await;
        }
        Ok(TextEnd::Saved)
    }

    /// Deletes the versions at Microsoft that another one took the place of, for good. One that stays is tried again another time: the draft
    /// is saved.
    async fn tidy_at_microsoft(&self, post: &dyn AtMicrosoft, row: &DraftRow) {
        let mut copies = row.copies.iter();
        while let Some(copy) = copies.find(|copy| copy.state == DraftCopyState::Leaving) {
            let gone = async {
                if let Stand::Ours(id, _) = self.stand(post, copy).await? {
                    post.erase(&id).await?;
                }
                Ok::<_, Trouble>(self.store.forget_draft_copy(copy.id).await?)
            };
            if let Err(error) = gone.await {
                tracing::debug!(%error, "an older version of a draft is still there");
            }
        }
    }

    async fn read(&self, bytes: &Bytes) -> Result<Vec<u8>, Trouble> {
        let mut file = self.store.open_draft_copy(&bytes.file)?;
        let read = tokio::task::spawn_blocking(move || {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).map(|_| bytes)
        });
        match read.await {
            Ok(read) => read.map_err(|error| Trouble::Unmade(NotSealed::Disk(error))),
            Err(_) => Err(Trouble::Unmade(NotSealed::Stopped)),
        }
    }

    /// What another device made of the draft.
    async fn other(
        &self,
        post: &GmailPost,
        so_far: Option<&AtGmail>,
        ours: &[InternetId],
    ) -> Result<Other, Trouble> {
        let message = match so_far {
            Some(at) => match post.saved(at, ours).await? {
                GmailStands::Changed { message } => Some(message),
                GmailStands::Ours { .. } | GmailStands::Gone => None,
            },
            None => None,
        };
        Ok(Other {
            account: self.account,
            id: message,
            changed_at: None,
            files: None,
        })
    }

    /// The draft at Gmail is somebody else's: what was asked for it is nothing of ours, `last` included. That it is not the one there
    /// any more is written down with the parting.
    async fn forget_asked(&self, row: &DraftRow, last: i64) -> Result<(), StoreError> {
        let asked = row.copies.iter();
        for copy in asked.filter(|copy| copy.state == DraftCopyState::Asked) {
            self.store.forget_draft_copy(copy.id).await?;
        }
        self.store.forget_draft_copy(last).await
    }

    /// A version without an answer was followed by a newer one. When the time is over in which it could still come, it is looked once
    /// whether it lies there in the place of the newer one, which is then saved once more.
    async fn tidy_at_gmail(&self, post: &GmailPost, row: &DraftRow) -> Result<TextEnd, Trouble> {
        let asked = row.copies.iter();
        let asked: Vec<_> = asked
            .filter(|copy| copy.state != DraftCopyState::There && self.is_over(copy))
            .collect();
        let Some(at) = there(row).and_then(at_gmail).filter(|_| !asked.is_empty()) else {
            return Ok(TextEnd::Saved);
        };
        let stands = match post.saved(&at, &names(row)).await {
            Ok(stands) => stands,
            Err(error) => {
                tracing::debug!(%error, "it is not known which version of a draft is there");
                return Ok(TextEnd::Saved);
            }
        };
        if let GmailStands::Ours {
            turned: Some(_), ..
        } = stands
        {
            // Its name has to be known until the newer one is there again.
            tracing::info!("an older version of a draft came late; the newer one is saved again");
            self.store.renew_draft(self.draft).await?;
            return Ok(TextEnd::Saved);
        }
        for copy in asked {
            self.store.forget_draft_copy(copy.id).await?;
        }
        Ok(TextEnd::Saved)
    }

    // ----- Sending -----

    /// How the draft there stands, whose mail is about to go. A version nobody answered for does not hold it, and one the server took and
    /// does not have is gone.
    pub(super) async fn stands(&self, row: &DraftRow) -> Result<Stands, Trouble> {
        match &self.place {
            Place::Server(mailbox) => {
                if let Some((copy, known)) =
                    there(row).and_then(|copy| Some((copy, own_copy(copy)?)))
                {
                    let look = mailbox.is_there(&known).await;
                    if look.map_err(Trouble::Server)? == StillThere::Gone {
                        return self.is_gone(vec![copy.id]).await;
                    }
                }
                let asked = |copy: &&DraftCopy| copy.state == DraftCopyState::Asked;
                if !row.copies.iter().any(|copy| asked(&copy)) {
                    return Ok(Stands::Ours(None));
                }
                let folder =
                    folder_at(&self.store, self.account, Some(mailbox), FolderRole::Drafts);
                let Some(folder) = folder.await? else {
                    return Ok(Stands::Ours(None));
                };
                let mut gone = Vec::new();
                for copy in row.copies.iter().filter(asked) {
                    let look = mailbox.find_own(&folder, &copy.internet_id, copy.size);
                    match look.await.map_err(Trouble::Server)? {
                        OwnLook::There(found) => {
                            let there = self.store.draft_copy_there(
                                copy.id,
                                seen(&found),
                                DraftBefore::Stays,
                            );
                            there.await?;
                        }
                        OwnLook::Nothing if was_taken(copy) => gone.push(copy.id),
                        OwnLook::Nothing | OwnLook::Unsure => {}
                    }
                }
                if gone.is_empty() {
                    Ok(Stands::Ours(None))
                } else {
                    self.is_gone(gone).await
                }
            }
            Place::Microsoft(post) => self.stands_at_microsoft(&**post, row).await,
            Place::Gmail(post) => {
                let known =
                    there(row).or_else(|| row.copies.iter().rev().find(|one| one.remote.is_some()));
                let Some(at) = known.and_then(at_gmail) else {
                    return Ok(Stands::Ours(None));
                };
                Ok(match post.saved(&at, &names(row)).await? {
                    GmailStands::Ours { at, .. } => Stands::Ours(Some(at)),
                    GmailStands::Gone => return self.is_gone(laid_into(row, &at)).await,
                    GmailStands::Changed { message } => Stands::Changed {
                        other: Other {
                            account: self.account,
                            id: Some(message),
                            changed_at: None,
                            files: None,
                        },
                        copies: laid_into(row, &at),
                    },
                })
            }
        }
    }

    async fn stands_at_microsoft(
        &self,
        post: &dyn AtMicrosoft,
        row: &DraftRow,
    ) -> Result<Stands, Trouble> {
        for copy in row.copies.iter().filter(|copy| is_asked(copy)) {
            if let Some((id, seen)) = self.find_at_office(post, copy).await? {
                let payload = AtOffice::of(copy).map(|at| at.payload).unwrap_or_default();
                let which = (copy.id, copy.size);
                self.is_at_office(which, (&id, &seen), payload, DraftBefore::Stays)
                    .await?;
            }
        }
        let Some(copy) = there(row) else {
            return Ok(Stands::Ours(None));
        };
        match self.stand(post, copy).await? {
            Stand::Ours(..) => Ok(Stands::Ours(None)),
            Stand::Gone => self.is_gone(vec![copy.id]).await,
            Stand::Changed(other) => Ok(Stands::Changed {
                other,
                copies: vec![copy.id],
            }),
        }
    }

    /// These versions are gone, which is written down before anybody is asked about it.
    async fn is_gone(&self, copies: Vec<i64>) -> Result<Stands, Trouble> {
        self.store.draft_copies_gone(self.draft, copies).await?;
        Ok(Stands::Gone)
    }

    // ----- Throwing away -----

    /// Removes every version of a draft that was thrown away or sent, of which nothing has to stay. Its row stays until the hub has said
    /// what there is to say. `is_last`: what was asked for and is still not there is waited for no more.
    pub(super) async fn discard(
        &self,
        row: &DraftRow,
        is_last: bool,
    ) -> Result<Discarded, Trouble> {
        let left = match &self.place {
            Place::Server(mailbox) => self.discard_at_server(mailbox, row, is_last).await?,
            Place::Gmail(post) => self.discard_at_gmail(post, row, is_last).await?,
            Place::Microsoft(post) => self.discard_at_microsoft(&**post, row, is_last).await?,
        };
        // The hub asks before the one that took its place goes.
        let left = match (left, row.left_for) {
            // `erase` stays when the one that took its place has gone from here, `left_for` doesn't.
            (Version::Gone, next) if row.erase => Left::GoneBefore(next),
            (Version::Other(other), _) => Left::Other(other),
            (Version::Gone | Version::Ours, _) => Left::Nothing,
        };
        // What somebody else made of it stays in Drafts, under another number.
        Ok(Discarded {
            left,
            touched: None,
            gone: row.server.as_ref().map(|copy| copy.id.clone()),
        })
    }

    async fn discard_at_server(
        &self,
        mailbox: &ImapMailbox,
        row: &DraftRow,
        is_last: bool,
    ) -> Result<Version, Trouble> {
        let role = FolderRole::Drafts;
        let folder = folder_at(&self.store, self.account, Some(mailbox), role).await?;
        let (mut is_left, mut stays, mut was_gone) = (false, false, false);
        for copy in &row.copies {
            let known = match (own_copy(copy), &folder) {
                (Some(known), _) => Some(known),
                (None, None) => None,
                (None, Some(folder)) => {
                    let look = mailbox.find_own(folder, &copy.internet_id, copy.size);
                    match look.await.map_err(Trouble::Server)? {
                        OwnLook::There(found) => {
                            // If it is not there the next time, another device took it away.
                            let there = self.store.draft_copy_there(
                                copy.id,
                                seen(&found),
                                DraftBefore::Stays,
                            );
                            there.await?;
                            Some(found)
                        }
                        OwnLook::Nothing if was_taken(copy) => {
                            was_gone = true;
                            continue;
                        }
                        // Something else has its name by now, whether or not the server's answer was heard.
                        OwnLook::Unsure if is_last || self.is_over(copy) => {
                            was_gone = true;
                            continue;
                        }
                        OwnLook::Nothing if is_last || self.is_over(copy) => None,
                        OwnLook::Unsure => {
                            self.has_our_name(copy).await?;
                            is_left = true;
                            continue;
                        }
                        OwnLook::Nothing => {
                            is_left = true;
                            continue;
                        }
                    }
                }
            };
            let removed = match &known {
                Some(known) => mailbox.remove_draft(known).await,
                None => Ok(OldDraft::None),
            };
            match removed.map_err(Trouble::Server)? {
                OldDraft::Left => stays = true,
                // It stays noted until the hub said so.
                OldDraft::Gone => was_gone = true,
                // The search is not behind for that long.
                OldDraft::Unseen if is_last => was_gone = true,
                OldDraft::Unseen => is_left = true,
                // One we removed is not found gone afterwards.
                _ => self.store.forget_draft_copy(copy.id).await?,
            }
        }
        if stays {
            // That is known, and so it keeps the draft that took its place from going: another device can send it.
            return Err(Trouble::StillThere);
        }
        if is_left && !is_last {
            return Err(Trouble::NotMadeYet);
        }
        Ok(if was_gone {
            Version::Gone
        } else {
            Version::Ours
        })
    }

    async fn discard_at_microsoft(
        &self,
        post: &dyn AtMicrosoft,
        row: &DraftRow,
        is_last: bool,
    ) -> Result<Version, Trouble> {
        let mut left = Version::Ours;
        let mut is_left = false;
        for copy in &row.copies {
            let is_there = copy.server_id.is_some();
            let stand = if is_there {
                self.stand(post, copy).await?
            } else if let Some((id, seen)) = self.find_at_office(post, copy).await? {
                Stand::Ours(id, seen)
            } else {
                if !is_last && !self.is_over(copy) {
                    is_left = true;
                    continue;
                }
                self.store.forget_draft_copy(copy.id).await?;
                continue;
            };
            match stand {
                Stand::Ours(id, _) => {
                    post.erase(&id).await?;
                    // One we removed is not found gone afterwards.
                    self.store.forget_draft_copy(copy.id).await?;
                }
                // It stays noted until the hub said so. An older one that is gone is nothing to say.
                Stand::Gone if copy.state == DraftCopyState::There => left = Version::Gone,
                Stand::Gone => self.store.forget_draft_copy(copy.id).await?,
                Stand::Changed(other) => left = Version::Other(other),
            }
        }
        if is_left {
            return Err(Trouble::NotMadeYet);
        }
        Ok(left)
    }

    async fn discard_at_gmail(
        &self,
        post: &GmailPost,
        row: &DraftRow,
        is_last: bool,
    ) -> Result<Version, Trouble> {
        let ours = names(row);
        let mut left = Version::Ours;
        let mut done: Vec<String> = Vec::new();
        let mut is_left = false;
        // The newest first: with it the least is to be found out.
        let versions = there(row).into_iter();
        let versions = versions.chain(row.copies.iter().rev());
        for copy in versions {
            let Some(at) = at_gmail(copy) else {
                continue;
            };
            let number = at.draft_id().map(str::to_owned);
            if number.as_ref().is_some_and(|number| done.contains(number)) {
                continue;
            }
            match post.discard_saved(&at, &ours).await? {
                GmailTakenBack::Gone if number.is_some() => {
                    left = Version::Gone;
                }
                GmailTakenBack::Deleted | GmailTakenBack::Gone => {
                    // One we removed is not found gone afterwards.
                    let same = row.copies.iter().filter(|one| {
                        one.id == copy.id
                            || number.is_some()
                                && at_gmail(one).and_then(|at| at.draft_id().map(str::to_owned))
                                    == number
                    });
                    for one in same {
                        self.store.forget_draft_copy(one.id).await?;
                    }
                }
                GmailTakenBack::NotYet => is_left |= !is_last && !self.is_over(copy),
                GmailTakenBack::Kept { .. } => {
                    left = Version::Other(self.other(post, Some(&at), &ours).await?);
                }
            }
            done.extend(number);
        }
        if is_left {
            return Err(Trouble::NotMadeYet);
        }
        Ok(left)
    }
}

/// What became of the versions of a draft that was thrown away.
enum Version {
    /// Nothing is there any more, or only what nobody asked us about.
    Ours,
    /// One was gone already, and not through us.
    Gone,
    /// Another device made something else of it, which stays there.
    Other(Other),
}

type Asked = Result<Option<i64>, StoreError>;

/// The conversation at the server of what a mail answers, when that is in `account`.
pub(super) async fn conversation(
    store: &Store,
    account: AccountId,
    answers: Option<Answered>,
) -> Option<ServerId> {
    let answers = answers.filter(|answers| answers.account == account.to_string())?;
    let message = my_mail_model::MessageId::from_raw(answers.message)?;
    let message = store.message(message).await;
    let message = message
        .inspect_err(|error| tracing::warn!(%error, "it cannot be read what a mail answers"));
    message.ok()??.conversation?.as_str().parse().ok()
}

#[cfg(test)]
mod tests {
    use my_mail_model::Timestamp;

    use super::*;

    fn copy(remote: Option<&str>) -> DraftCopy {
        DraftCopy {
            id: 1,
            account: AccountId::from_bytes([7; 16]).unwrap(),
            server_id: None,
            internet_id: InternetId::new("<one@example.com>").unwrap(),
            size: 10,
            revision: 1,
            files: Vec::new(),
            is_readable: false,
            state: DraftCopyState::There,
            asked_at: Timestamp::now(),
            remote: remote.map(str::to_owned),
        }
    }

    #[test]
    fn what_is_noted_of_a_version_at_microsoft_is_read_again() {
        for text in ["ab01", "ab01:cd02:ef03"] {
            let noted = AtOffice::of(&copy(Some(text))).unwrap();
            assert_eq!(noted.payload, "ab01");
            assert_eq!(noted.seen.is_some(), text.contains(':'));
            assert_eq!(noted.to_text(), text);
        }
        assert!(AtOffice::of(&copy(None)).is_none());
        // Half of what was seen is nothing seen.
        assert!(
            AtOffice::of(&copy(Some("ab01:cd02")))
                .unwrap()
                .seen
                .is_none()
        );
    }
}
