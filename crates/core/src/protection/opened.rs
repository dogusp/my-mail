//! A message whose protection was looked at, for as long as something shows it.
//!
//! **What was decrypted is here and nowhere else.** It is in memory while a pane or a window shows the message, and goes with it: the
//! body goes to the sanitiser from here, and a file goes to the disk only when the user saves or opens it. The one exception is a choice
//! of the user's, off at first: its [words](Opened::words) go to the store for the search ([`my_mail_store::OpenedTexts`]).

use std::collections::HashMap;
use std::sync::Arc;

use my_mail_layers::{Layers, Rules, Source};
use my_mail_mime::PartPath;
use my_mail_model::ServerId;
use my_mail_sanitize::{Limits, plain_text};
use my_mail_store::{AttachmentRecord, BodyKind, KeptBody, OwnKey};

use crate::reading::AttachedFile;

use super::view::{EncryptionMark, FrameState, ProtectionNotice, ProtectionView};

/// Where a file inside is.
#[derive(Debug, Clone)]
pub(super) struct Inside {
    pub(super) source: Source,
    pub(super) path: PartPath,
    pub(super) record: AttachmentRecord,
}

/// What came of looking.
#[derive(Debug, Clone)]
pub(crate) struct Opened {
    /// What is said of it.
    pub(crate) view: ProtectionView,
    /// Its text and files. `None` when it stayed closed.
    pub(crate) body: Option<Arc<KeptBody>>,
    /// What must not be done with it.
    pub(crate) rules: Rules,
    /// Where its files are, those of its frames too.
    pub(super) files: HashMap<ServerId, Inside>,
    /// What lies around all of it, to judge its signature again when a key was compared.
    pub(super) layers: Option<Arc<Layers>>,
    /// One's own keys as they were then: only when there are others now may more of it open.
    pub(super) keys: Vec<OwnKey>,
    /// Whether it says itself that it is from somebody else than it is shown as being from.
    pub(super) is_shown_as_another: bool,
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
            rules,
            files: file.map(inside).into_iter().collect(),
            layers: None,
            keys: Vec::new(),
            is_shown_as_another: false,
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
