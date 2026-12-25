//! Gmail's labels (`X-GM-EXT-1`): what a message has, giving and taking them.
//!
//! At Gmail a folder is a label, and one message with three labels is in three folders and in All Mail. Here a label is given to or taken
//! off the message itself, wherever it was opened: nothing is copied, and nothing can be lost by taking one off. Never `EXPUNGE` for that:
//! what it does to a message depends on a setting of the user's.

use std::fmt;

use crate::act::{Acted, Proof};
use crate::capability::Feature;
use crate::command::Command;
use crate::connection::{Connection, FolderRef};
use crate::error::ImapError;
use crate::mutf7::{self, MailboxName};
use crate::response::GmailData;
use crate::uids::UidSet;

/// The most labels of one command.
const MOST_LABELS: usize = 100;

/// A label of a message. `Debug` shows which kind it is, never the name of one of the user's.
#[derive(Clone, PartialEq, Eq)]
pub enum GmailLabel {
    /// In the inbox.
    Inbox,
    /// Sent by the user.
    Sent,
    /// A draft.
    Draft,
    /// Has a star, which is the flag too.
    Starred,
    /// Gmail finds it important.
    Important,
    /// Another one of Gmail's own.
    Other,
    /// One of the user's, by the name of its folder.
    Own(MailboxName),
}

impl fmt::Debug for GmailLabel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Inbox => "Inbox",
            Self::Sent => "Sent",
            Self::Draft => "Draft",
            Self::Starred => "Starred",
            Self::Important => "Important",
            Self::Other => "Other",
            Self::Own(_) => "Own",
        })
    }
}

impl GmailLabel {
    /// Reads a label as Gmail writes it. `None` for one that cannot be sent back.
    fn read(raw: &[u8]) -> Option<Self> {
        let Some(own) = raw.strip_prefix(b"\\") else {
            // In UTF-7, or in UTF-8 where the names of folders are. What is no UTF-7 stands for itself.
            let is_coded = mutf7::decode(raw).is_some();
            return MailboxName::from_wire(raw, !is_coded).map(Self::Own);
        };
        Some(match own.to_ascii_lowercase().as_slice() {
            b"inbox" => Self::Inbox,
            b"sent" => Self::Sent,
            b"draft" | b"drafts" => Self::Draft,
            b"starred" => Self::Starred,
            b"important" => Self::Important,
            _ => Self::Other,
        })
    }

    /// Its word, where it is one of Gmail's own that can be given and taken.
    const fn word(&self) -> Option<&'static str> {
        match self {
            Self::Inbox => Some("\\Inbox"),
            Self::Sent => Some("\\Sent"),
            Self::Draft => Some("\\Draft"),
            Self::Starred => Some("\\Starred"),
            Self::Important => Some("\\Important"),
            Self::Other | Self::Own(_) => None,
        }
    }

    /// Adds it to a command, without a space before it.
    fn write(&self, command: Command) -> Result<Command, ImapError> {
        match self {
            Self::Own(name) => Ok(command.bare_folder(name)?),
            Self::Other => Err(ImapError::InvalidInput("not a label that can be named")),
            _ => Ok(command.raw(self.word().unwrap_or_default())),
        }
    }

    /// The same, as the value of a search.
    pub(crate) fn search(&self, command: Command) -> Result<Command, ImapError> {
        self.write(command.word("X-GM-LABELS").raw(" "))
    }

    /// The folder that shows it, for one of the user's.
    #[must_use]
    pub const fn folder(&self) -> Option<&MailboxName> {
        match self {
            Self::Own(name) => Some(name),
            _ => None,
        }
    }

    /// Whether both are the same label. Gmail has no two whose names differ only in capital letters.
    #[must_use]
    pub fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Own(one), Self::Own(two)) => {
                one == two || one.to_text().to_lowercase() == two.to_text().to_lowercase()
            }
            _ => self == other,
        }
    }
}

impl GmailData {
    /// The labels, without those whose names cannot be used; `None` when the server didn't say them.
    #[must_use]
    pub fn read_labels(&self) -> Option<Vec<GmailLabel>> {
        let labels = self.labels.as_ref()?;
        Some(
            labels
                .iter()
                .filter_map(|raw| GmailLabel::read(raw))
                .collect(),
        )
    }

    /// Whether all of these are there, or none of them; `None` when the server didn't say.
    pub(crate) fn shows(&self, labels: &[GmailLabel], set: bool) -> Option<bool> {
        let there = self.read_labels()?;
        let has = |label: &GmailLabel| there.iter().any(|one| one.is_same(label));
        Some(labels.iter().all(|label| has(label) == set))
    }

    /// About how much memory it takes.
    pub(crate) fn weight(&self) -> usize {
        let labels = self.labels.iter().flatten();
        labels.map(|label| label.len() + 24).sum::<usize>() + 48
    }
}

impl Connection {
    /// Gives messages these labels, or takes them away, at Gmail. The other labels stay as they are. A label there is no such folder of is
    /// made by Gmail.
    ///
    /// What the label of the open folder does cannot be proven, as Gmail leaves it out of what it says: open All Mail, the bin or Spam.
    ///
    /// # Errors
    ///
    /// [`ImapError::Unsupported`] elsewhere, [`ImapError::InvalidInput`] for no label, too many, or [`GmailLabel::Other`]; and as
    /// [`Connection::change_flags`].
    pub async fn change_labels(
        &mut self,
        folder: FolderRef<'_>,
        uids: &UidSet,
        labels: &[GmailLabel],
        set: bool,
    ) -> Result<Acted, ImapError> {
        if !self.can(Feature::Gmail) {
            return Err(ImapError::Unsupported(Feature::Gmail));
        }
        if labels.is_empty() || labels.len() > MOST_LABELS {
            return Err(ImapError::InvalidInput("no labels, or too many"));
        }
        self.at_for_change(folder).await?;
        // Not `.SILENT`: that the server shows a message with its new labels is what proves the change.
        let what = if set {
            "+X-GM-LABELS ("
        } else {
            "-X-GM-LABELS ("
        };
        let write = |mut command: Command| {
            command = command.word(what);
            for (at, label) in labels.iter().enumerate() {
                if at > 0 {
                    command = command.raw(" ");
                }
                command = label.write(command)?;
            }
            Ok::<_, ImapError>(command.raw(")"))
        };
        // Whatever cannot be sent is found out before anything is.
        write(self.command("UID STORE"))?;
        let proof = Proof::Labels(labels, set);
        let validity = Some(folder.validity);
        Ok(self
            .in_portions(validity, uids, "UID STORE", &write, Some(proof))
            .await)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(labels: &[&[u8]]) -> GmailData {
        GmailData {
            labels: Some(labels.iter().map(|raw| raw.to_vec()).collect()),
            ..GmailData::default()
        }
    }

    fn own(name: &str) -> GmailLabel {
        GmailLabel::Own(MailboxName::new(name).unwrap())
    }

    #[test]
    fn labels_are_read_as_gmail_writes_them() {
        let read = data(&[
            b"\\Inbox",
            b"\\SENT",
            b"\\Draft",
            b"\\Drafts",
            b"\\Starred",
            b"\\Important",
            b"\\Muted",
            b"Travel/K&APY-ln",
            b"R&-D",
            // No UTF-7: it stands for itself.
            "Müll".as_bytes(),
            // Nothing that could be sent back.
            b"",
            b"a\r\nb",
        ])
        .read_labels()
        .unwrap();
        assert_eq!(
            read,
            [
                GmailLabel::Inbox,
                GmailLabel::Sent,
                GmailLabel::Draft,
                GmailLabel::Draft,
                GmailLabel::Starred,
                GmailLabel::Important,
                GmailLabel::Other,
                own("Travel/K\u{f6}ln"),
                own("R&D"),
                own("M\u{fc}ll"),
            ]
        );
        assert_eq!(GmailData::default().read_labels(), None);
        // The name is the user's.
        assert_eq!(format!("{:?}", own("Divorce")), "Own");
    }

    #[test]
    fn a_label_is_the_same_in_capital_letters() {
        let there = data(&[b"\\Inbox", b"travel/K&APY-LN"]);
        let travel = own("Travel/K\u{f6}ln");
        for (labels, set, shows) in [
            (vec![GmailLabel::Inbox, travel.clone()], true, true),
            (vec![travel.clone()], false, false),
            (vec![GmailLabel::Sent, travel], true, false),
            (vec![GmailLabel::Sent, own("Travel")], false, true),
        ] {
            assert_eq!(there.shows(&labels, set), Some(shows), "{labels:?}");
        }
        assert_eq!(GmailData::default().shows(&[GmailLabel::Inbox], true), None);
    }
}
