//! A message whose protection was looked at, for as long as something shows it.
//!
//! **What was decrypted is here and nowhere else.** It is in memory while a pane or a window shows the message, and goes with it: the
//! body goes to the sanitiser from here, and a file goes to the disk only when the user saves or opens it. The one exception is a choice
//! of the user's, off at first: its [words](Opened::words) go to the store for the search ([`my_mail_store::OpenedTexts`]).

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use my_mail_layers::{Layers, Rules, Source};
use my_mail_mime::PartPath;
use my_mail_model::{Mailbox, ServerId, Subject};
use my_mail_sanitize::{Limits, plain_text};
use my_mail_store::{AttachmentRecord, BodyKind, CompanyId, KeptBody, OwnKey};
use my_mail_trust::{Headers, Kept};

use crate::reading::AttachedFile;

use super::view::{EncryptionMark, FrameState, ProtectionNotice, ProtectionView, SignatureMark};

/// Where a file inside is.
#[derive(Debug, Clone)]
pub(super) struct Inside {
    pub(super) source: Source,
    pub(super) path: PartPath,
    pub(super) record: AttachmentRecord,
}

/// Whom an answer to a message goes to, as it says **inside**, where no server can write anybody in.
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct People {
    /// Where answers are to go. Empty: to whoever wrote it.
    pub(crate) reply_to: Vec<Mailbox>,
    /// Who got it.
    pub(crate) to: Vec<Mailbox>,
    /// Who got a copy.
    pub(crate) cc: Vec<Mailbox>,
}

impl fmt::Debug for People {
    /// Without who they are.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let all = [&self.reply_to, &self.to, &self.cc].map(Vec::len);
        write!(formatter, "People({all:?})")
    }
}

impl People {
    /// The headers inside count alone, **also where they name nobody**: whoever stands only outside was written there on the way. If the
    /// message names another sender inside, an answer goes to the one outside, whom the servers checked, and to nobody else. `None` if
    /// nothing inside says who has to do with it, as programs did that protected the subject alone: then there is only what stands
    /// outside.
    pub(super) fn of(headers: &Headers<'_>) -> Option<Self> {
        let message = headers.inside()?;
        if headers.other_sender().is_some() {
            return Some(Self::default());
        }
        let mut names = ["from", "to", "cc", "reply-to"].into_iter();
        names
            .any(|name| message.header(name).is_some())
            .then(|| Self {
                reply_to: message.reply_to().mailboxes,
                to: message.to().mailboxes,
                cc: message.cc().mailboxes,
            })
    }
}

/// What a message is about, as it says inside. A server can change the subject outside, and no signature covers that one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SubjectInside {
    pub(crate) subject: Subject,
    /// Whether it says something else outside, or nothing: then only the readers know it, and it goes nowhere where others can read it.
    pub(crate) is_hidden: bool,
}

/// By what the certificates of a message were judged. When it is something else now, they are judged again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct JudgedBy {
    /// What had been looked up.
    pub(super) kept: Arc<Kept>,
    /// Whom the user trusted.
    pub(super) companies: Vec<CompanyId>,
}

/// What came of looking.
#[derive(Debug, Clone)]
pub(crate) struct Opened {
    /// What is said of it.
    pub(crate) view: ProtectionView,
    /// Its text and files. `None` when it stayed closed.
    pub(crate) body: Option<Arc<KeptBody>>,
    /// Whom an answer goes to. `None`: only what stands outside says that.
    pub(crate) people: Option<People>,
    /// What it is about, as it says inside. **Whoever shows it asks [`subject_beside`](Self::subject_beside)**: it isn't always the one
    /// that counts.
    pub(crate) subject: Option<SubjectInside>,
    /// What must not be done with it.
    pub(crate) rules: Rules,
    /// Where its files are, those of its frames too.
    pub(super) files: HashMap<ServerId, Inside>,
    /// What lies around all of it, to judge its signature again when a key was compared.
    pub(super) layers: Option<Arc<Layers>>,
    /// One's own keys as they were then: only when there are others now may more of it open.
    pub(super) keys: Vec<OwnKey>,
    /// Whether it says itself that it is from somebody else than it is shown as being from. Then nothing of it is quoted, and an answer
    /// goes to nobody but the one who is shown.
    pub(super) is_shown_as_another: bool,
    /// By what its certificates were judged.
    pub(super) judged_by: JudgedBy,
}

impl Opened {
    /// Made up for a test: one text file may be in it.
    #[cfg(test)]
    pub(crate) fn made_up(
        view: ProtectionView,
        body: Option<KeptBody>,
        rules: Rules,
        file: Option<(&AttachmentRecord, &str)>,
    ) -> Self {
        let inside = |(record, content): (&AttachmentRecord, &str)| {
            let mail = format!("Content-Type: text/plain\r\n\r\n{content}").into_bytes();
            let mime = my_mail_mime::Mime::read(mail).expect("a mail");
            let inside = Inside {
                source: Source::new(mime),
                path: "1".parse().expect("the only part"),
                record: record.clone(),
            };
            (record.server_id.clone(), inside)
        };
        Self {
            view,
            body: body.map(Arc::new),
            people: None,
            subject: None,
            rules,
            files: file.map(inside).into_iter().collect(),
            layers: None,
            keys: Vec::new(),
            is_shown_as_another: false,
            judged_by: JudgedBy::default(),
        }
    }

    /// The content of a file inside. It is decoded: work for a thread that may block.
    pub(crate) fn file(&self, id: &ServerId) -> Option<Vec<u8>> {
        let inside = self.files.get(id)?;
        Some(inside.source.mime().part(&inside.path)?.decode())
    }

    /// What is known of a file inside.
    pub(crate) fn record(&self, id: &ServerId) -> Option<AttachmentRecord> {
        Some(self.files.get(id)?.record.clone())
    }

    /// The files of its protected parts, which no list of the message's own files has.
    pub(crate) fn frame_files(&self) -> impl Iterator<Item = &AttachedFile> {
        self.view.frames.iter().flat_map(|frame| &frame.files)
    }

    /// Whether all of it came encrypted.
    pub(crate) fn is_encrypted(&self) -> bool {
        self.view.encryption == Some(EncryptionMark::Whole)
    }

    /// The subject to show when `view` is what is said of the message: the one inside if it came encrypted, or if its signature is good,
    /// because that covers it. `None`: the one outside stays. **The one rule for the pane, the lists and what is written.**
    pub(crate) fn subject_beside(&self, view: &ProtectionView) -> Option<&SubjectInside> {
        let is_signed = view.signature.as_ref().is_some_and(SignatureMark::is_good);
        self.subject
            .as_ref()
            .filter(|_| self.is_encrypted() || is_signed)
    }

    /// What it says, as text, to be found by: what was encrypted and is open, and what stands around that. `None` when nothing is. It is
    /// work for a thread that may block.
    pub(crate) fn words(&self) -> Option<String> {
        let frames: Vec<&str> = self.open_frames().collect();
        let body = self.body.as_ref();
        if frames.is_empty() && !(self.is_encrypted() && body.is_some()) {
            return None;
        }
        let mut words = body.map_or_else(String::new, |body| match body.kind {
            BodyKind::Text => body.content.clone(),
            BodyKind::Html => plain_text(&body.content, &Limits::default()),
        });
        for text in frames {
            words.push('\n');
            words.push_str(text);
        }
        Some(words)
    }

    /// Whether some part of it was opened by itself: with which key isn't known here.
    pub(crate) fn has_open_frames(&self) -> bool {
        self.open_frames().next().is_some()
    }

    fn open_frames(&self) -> impl Iterator<Item = &str> {
        self.view
            .frames
            .iter()
            .filter_map(|frame| match &frame.state {
                FrameState::Text(text) => Some(text.text.as_str()),
                FrameState::Asks | FrameState::Closed(_) => None,
            })
    }

    /// Whether a file is one of these, and not one the server gives.
    pub(crate) fn has(&self, id: &ServerId) -> bool {
        self.files.contains_key(id)
    }

    /// Whether other keys of one's own may open what is closed here.
    pub(super) fn may_open(&self) -> bool {
        self.notices().any(|notice| {
            matches!(
                notice,
                ProtectionNotice::KeyringLocked
                    | ProtectionNotice::KeyringMissing
                    | ProtectionNotice::PassphraseGone
                    | ProtectionNotice::KeyUnreadable
                    | ProtectionNotice::NoKey
                    | ProtectionNotice::PartElsewhere
            )
        })
    }

    fn notices(&self) -> impl Iterator<Item = &ProtectionNotice> {
        let of_frames = self
            .view
            .frames
            .iter()
            .filter_map(|frame| match &frame.state {
                FrameState::Closed(notice) => Some(notice),
                FrameState::Asks | FrameState::Text(_) => None,
            });
        self.view.notice.iter().chain(of_frames)
    }
}
