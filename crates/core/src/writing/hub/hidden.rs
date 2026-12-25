//! People in the Bcc of a message that is attached (DESIGN §3.2): whoever gets the mail could read their addresses, so nothing goes before
//! the user has said what becomes of them.
//!
//! **Only how many they are is written down.** Who they are stands in the copy of the file, which is encrypted when the draft is, and is read
//! from there whenever somebody wants to see it.
//!
//! **Taking them out makes another copy** and puts it in the place of the first in one step. Until that is done the old one still asks,
//! so the mail can't go with it.

use std::path::Path;

use my_mail_model::DraftId;
use my_mail_store::{
    Copied, DraftFile, HiddenFate, HiddenPeople, NewDraftFile, Protection, SealedFrom, Store,
};

use super::{After, Hub, Report};
use crate::mail::Mailbox;
use crate::reading::Problem;
use crate::writing::attached::{self, Hidden};
use crate::writing::closing::{self, NotClosed};
use crate::writing::view::{ComposeId, HiddenIn, MailTask, WritingEvent};

/// The people are to be taken out of a mail's files.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct TakingOut {
    /// The mail goes after that; `true` without another question.
    send: Option<bool>,
    /// The copies are being made.
    is_running: bool,
}

/// A file without the people in its Bcc.
pub(in crate::writing) struct Without {
    /// The file as it was when this was made.
    of: DraftFile,
    copy: Copied,
    sealed_from: Option<SealedFrom>,
}

#[allow(
    clippy::option_option,
    reason = "read or not, and then somebody or nobody"
)]
/// Whom a file that was just copied names. One that can't be read is not attached: nobody could say what is in it.
pub(super) fn of_copy(store: &Store, copy: &Copied) -> Option<Option<HiddenPeople>> {
    let read = store.open_draft_copy(copy).map_err(|error| {
        tracing::error!(%error, "an attached message could not be read again");
    });
    attached::hidden_in(read.ok()?)
        .map_err(|error| tracing::warn!(kind = %error.kind(), "an attached message could not be read again"))
        .ok()
        .map(|hidden| hidden.as_ref().map(noted))
}

pub(super) fn noted(hidden: &Hidden) -> HiddenPeople {
    HiddenPeople {
        count: u32::try_from(hidden.people.len()).unwrap_or(u32::MAX),
        fate: if hidden.is_signed {
            HiddenFate::AsksSigned
        } else {
            HiddenFate::Asks
        },
    }
}

/// Whether a file is a message whose Bcc is asked about: not one that my-mail made to be dragged out of it. Those lose it without a word.
pub(super) fn is_asked_about(path: &Path, is_ours: bool) -> bool {
    attached::is_message(path) && !is_ours
}

impl<M: Mailbox> Hub<M> {
    /// The files of a mail that ask, those that are signed or the others. In an open mail they are always in the store.
    fn asking(
        &self,
        compose: ComposeId,
        fates: &[HiddenFate],
    ) -> Option<(DraftId, Vec<DraftFile>)> {
        let id = self.windows.get(&compose)?.id?;
        let files = self.parcels.get(&id)?.row.files.iter();
        let asks = |file: &&DraftFile| {
            !file.dropped
                && file
                    .hidden
                    .is_some_and(|hidden| fates.contains(&hidden.fate))
        };
        Some((id, files.filter(asks).cloned().collect()))
    }

    /// Whether somebody has to say yet what becomes of the people in a file's Bcc.
    pub(super) fn asks_about_hidden(&self, compose: ComposeId) -> bool {
        const OPEN: &[HiddenFate] = &[HiddenFate::Asks, HiddenFate::AsksSigned];
        self.asking(compose, OPEN)
            .is_some_and(|(_, files)| !files.is_empty())
    }

    /// Send was pressed while they are being taken out: it goes on by itself after that. `false` when they aren't.
    pub(super) fn sends_after_hidden(&mut self, compose: ComposeId, anyway: bool) -> bool {
        let taking = self
            .windows
            .get_mut(&compose)
            .and_then(|window| window.taking_out.as_mut());
        let is_taking = taking.is_some();
        if let Some(taking) = taking {
            taking.send = Some(anyway);
        }
        is_taking
    }

    pub(super) fn take_hidden_out(&mut self, compose: ComposeId, send: bool) {
        if let Some(window) = self.windows.get_mut(&compose) {
            let taking = window.taking_out.get_or_insert_default();
            if send {
                taking.send.get_or_insert(false);
            }
            (window.touched, window.went_on) = (true, true);
            self.go_on_taking_out(compose);
        }
    }

    /// Begins with it, or does what comes after it. Not while the draft is made into another one, encrypted or not: that ends with this.
    pub(super) fn go_on_taking_out(&mut self, compose: ComposeId) {
        let Some(window) = self.windows.get(&compose) else {
            return;
        };
        let is_kept_as_wanted = (window.kept_as == Protection::Encrypted)
            == (window.guard.wanted == Protection::Encrypted);
        let Some(taking) = window.taking_out else {
            return;
        };
        if taking.is_running || window.is_closing {
            return;
        }
        let files = self
            .asking(compose, &[HiddenFate::Asks])
            .map_or_else(Vec::new, |(_, files)| files);
        if files.is_empty() {
            if let Some(window) = self.windows.get_mut(&compose) {
                window.taking_out = None;
            }
            if let Some(anyway) = taking.send {
                self.wants(compose, After::Send { anyway });
            }
            return;
        }
        if !is_kept_as_wanted {
            // It is about to be: the next saving begins that, and comes here again.
            return self.save_soon(compose);
        }
        if let Some(taking) = self
            .windows
            .get_mut(&compose)
            .and_then(|window| window.taking_out.as_mut())
        {
            taking.is_running = true;
        }
        let account = self.windows.get(&compose).map(|one| one.draft.from.account);
        let closer = account.and_then(|account| self.closer(account));
        let store = self.store.clone();
        self.tasks.spawn(async move {
            let mut made = Vec::with_capacity(files.len());
            for file in files {
                let without = closing::without_hidden(&store, closer.as_ref(), &file).await;
                made.push(without.map(|(copy, sealed_from)| Without {
                    of: file,
                    copy,
                    sealed_from,
                }));
            }
            Report::WithoutHidden(compose, made.into_iter().collect())
        });
    }

    /// The copies are made, all of them or none.
    pub(super) async fn hidden_taken_out(
        &mut self,
        compose: ComposeId,
        made: Result<Vec<Without>, NotClosed>,
    ) {
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        let Some(taking) = &mut window.taking_out else {
            // The user said meanwhile that they stay in.
            return;
        };
        taking.is_running = false;
        let is_closed = window.kept_as == Protection::Encrypted;
        let is_as_wanted = is_closed == (window.guard.wanted == Protection::Encrypted);
        if window.is_closing || !is_as_wanted {
            // The user decided meanwhile that it goes encrypted, or not: they are made once more, as it is kept then.
            return self.go_on_taking_out(compose);
        }
        let Some(id) = window.id else {
            return;
        };
        let made = match made {
            Ok(made) => made,
            Err(error) => {
                tracing::warn!(%error, "the people in the Bcc of a file could not be taken out");
                return self.not_taken_out(compose, error.problem());
            }
        };
        let mut files = 0;
        for one in made {
            if one.sealed_from.is_some() != is_closed {
                // Made for the other way; the next round makes it for this one.
                continue;
            }
            let (old, stored) = (one.of.id, one.of.stored.clone());
            match self
                .store
                .put_without_hidden(id, (old, stored), one.into_new())
                .await
            {
                Ok(Some(_)) => {
                    self.stop_file(id, old);
                    files += 1;
                }
                // It was taken out of the mail meanwhile, or is kept in another copy: then it is done again.
                Ok(None) => {}
                Err(error) => {
                    tracing::error!(%error, "a file without its Bcc could not be written down");
                    self.reload(id).await;
                    self.attachments_from_store(compose);
                    return self.not_taken_out(compose, Problem::from_store(&error));
                }
            }
        }
        self.reload(id).await;
        self.attachments_from_store(compose);
        if files > 0 {
            self.emit(WritingEvent::HiddenTakenOut { compose, files });
        }
        self.mention(compose);
        self.go_on_taking_out(compose);
    }

    /// They are still in, and still asked about.
    fn not_taken_out(&mut self, compose: ComposeId, problem: Problem) {
        if let Some(window) = self.windows.get_mut(&compose) {
            window.taking_out = None;
        }
        self.not_done(compose, MailTask::TakeHiddenOut, problem);
        self.mention(compose);
    }

    /// They stay in. Of files that are signed when there are no others: those are asked about first.
    pub(super) async fn leave_hidden_in(&mut self, compose: ComposeId, send: bool) {
        let mut asked = self.asking(compose, &[HiddenFate::Asks]);
        if asked.as_ref().is_some_and(|(_, files)| files.is_empty()) {
            asked = self.asking(compose, &[HiddenFate::AsksSigned]);
        }
        let Some((id, files)) = asked else {
            return;
        };
        let files = files.iter().map(|file| file.id).collect();
        if let Err(error) = self.store.leave_hidden_in(files).await {
            tracing::error!(%error, "what becomes of the people in a file's Bcc could not be written down");
            return self.not_done(
                compose,
                MailTask::LeaveHiddenIn,
                Problem::from_store(&error),
            );
        }
        if let Some(window) = self.windows.get_mut(&compose) {
            (window.touched, window.went_on, window.taking_out) = (true, true, None);
        }
        self.reload(id).await;
        self.mention(compose);
        if send {
            self.wants(compose, After::Send { anyway: false });
        }
    }

    /// Reads who they are, of the files that are asked about now.
    pub(super) fn who_is_hidden(&mut self, compose: ComposeId) {
        let mut files = self.asking(compose, &[HiddenFate::Asks]);
        if files.as_ref().is_some_and(|(_, files)| files.is_empty()) {
            files = self.asking(compose, &[HiddenFate::AsksSigned]);
        }
        let files = files.map_or_else(Vec::new, |(_, files)| files);
        let account = self.windows.get(&compose).map(|one| one.draft.from.account);
        let closer = account.and_then(|account| self.closer(account));
        let store = self.store.clone();
        self.tasks.spawn(async move {
            let mut found = Vec::with_capacity(files.len());
            for file in files {
                let name = file.name.clone();
                let hidden = closing::hidden_in(&store, closer.as_ref(), &file).await;
                found.push(hidden.map(|people| HiddenIn { name, people }));
            }
            Report::Hidden(compose, found.into_iter().collect())
        });
    }

    pub(super) fn hidden_read(
        &mut self,
        compose: ComposeId,
        found: Result<Vec<HiddenIn>, NotClosed>,
    ) {
        if !self.windows.contains_key(&compose) {
            return;
        }
        match found {
            Ok(files) => self.emit(WritingEvent::Hidden { compose, files }),
            Err(error) => {
                tracing::warn!(%error, "who is in the Bcc of a file could not be read");
                self.not_done(compose, MailTask::ShowHidden, error.problem());
            }
        }
    }
}

impl Without {
    fn into_new(self) -> NewDraftFile {
        NewDraftFile {
            name: self.of.name,
            media_type: self.of.media_type,
            size: self.sealed_from.map_or(self.copy.size(), |from| from.size),
            content_id: self.of.content_id,
            sealed_for: self.sealed_from.map(|from| from.key),
            copy: Some(self.copy),
            server_id: None,
            // Where it is from it has them.
            origin: None,
            hidden: self.of.hidden.map(|hidden| HiddenPeople {
                fate: HiddenFate::TakenOut,
                ..hidden
            }),
        }
    }
}
