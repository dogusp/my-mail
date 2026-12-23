//! Messages, and whether they came out of an encryption.

use std::sync::Arc;

use my_mail_mime::{Mime, PartPath, ReadError};

use crate::{Encryption, Rules};

/// A message as its bytes came, or the content of a protected one. It remembers what it was in, however deep.
#[derive(Debug, Clone)]
pub struct Source {
    pub(crate) mime: Arc<Mime>,
    /// How it, or what it was in, was encrypted.
    pub(crate) encryption: Option<Encryption>,
    /// How many layers were taken off to get here.
    pub(crate) depth: usize,
}

impl Source {
    /// A message as the server or a file has it, byte for byte.
    #[must_use]
    pub fn new(mime: Mime) -> Self {
        Self {
            mime: Arc::new(mime),
            encryption: None,
            depth: 0,
        }
    }

    /// The message.
    #[must_use]
    pub fn mime(&self) -> &Mime {
        &self.mime
    }

    /// Whether it, or something it was in, was encrypted.
    #[must_use]
    pub fn was_encrypted(&self) -> bool {
        self.encryption.is_some()
    }

    /// What must not be done with it when it has no layers of its own, such as a plain message that was attached to an
    /// encrypted one.
    #[must_use]
    pub fn rules(&self) -> Rules {
        Rules::of(self.encryption, false)
    }

    /// The message that is attached to it as this part, as one of its own: [`Reader::message`](crate::Reader::message)
    /// gives it its own mark, which says nothing about the one around it. `None` if there is no such part.
    ///
    /// It is decoded and read: work for a thread that may block.
    ///
    /// # Errors
    /// Any [`ReadError`], if it is no message.
    #[must_use]
    pub fn attached(&self, path: &PartPath) -> Option<Result<Self, ReadError>> {
        let part = self.mime.part(path)?;
        let read = Mime::read(part.decode());
        Some(read.map(|mime| self.with(mime, None)))
    }

    /// The same history, and one layer more.
    pub(crate) fn inside(&self, mime: Mime, encryption: Option<Encryption>) -> Self {
        Self {
            depth: self.depth + 1,
            ..self.with(mime, encryption)
        }
    }

    fn with(&self, mime: Mime, encryption: Option<Encryption>) -> Self {
        Self {
            mime: Arc::new(mime),
            encryption: Encryption::weakest(self.encryption, encryption),
            depth: self.depth,
        }
    }
}
