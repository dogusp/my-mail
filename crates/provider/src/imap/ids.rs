//! The ids of folders and messages, and the paths of folders.
//!
//! A message is `<token>.<uidvalidity>.<uid>`. The token is made once for a folder and stays when the folder is renamed:
//! `o-` and the server's own lasting id where it gives one (`OBJECTID`), so that a rename made elsewhere is recognised;
//! `f-` and chance otherwise.

use std::fmt;

use my_mail_imap::{MailboxName, ObjectId, ServerFolder, Uid, UidValidity};
use my_mail_model::ServerId;

use super::Place;

/// The longest path the store takes, in characters.
const MAX_PATH: usize = 1024;
/// How the token of a folder with a lasting id of the server's begins.
const LASTING: &str = "o-";

/// Where a message is, or was.
///
/// **It is not comparable, on purpose.** A number means something only in one numbering of its folder. When the server numbered the
/// folder anew, two that differ can be one message, and two that agree can be two: [`Self::is`] says so. Who takes "another
/// number" for "another message" removes the only copy there is.
#[derive(Debug, Clone)]
pub(super) struct MessageAt {
    pub(super) folder: ServerId,
    pub(super) validity: UidValidity,
    pub(super) uid: Uid,
}

impl MessageAt {
    /// Reads an id; `None` for one that was not made here.
    pub(super) fn read(id: &ServerId) -> Option<Self> {
        let mut parts = id.as_str().rsplitn(3, '.');
        let uid = parts.next()?.parse().ok().and_then(Uid::new)?;
        let validity = parts.next()?.parse().ok().and_then(UidValidity::new)?;
        Some(Self {
            folder: parts.next()?.parse().ok()?,
            validity,
            uid,
        })
    }

    /// Whether both are one message; `None` when nobody can tell by the numbers.
    pub(super) fn is(&self, other: &Self) -> Option<bool> {
        if self.folder != other.folder {
            return Some(false);
        }
        (self.validity == other.validity).then(|| self.uid == other.uid)
    }

    /// Its id.
    pub(super) fn id(&self) -> ServerId {
        message_id(&self.folder, self.validity, self.uid)
    }
}

/// From which number on something came into a folder. It is only given to whoever says which numbering is meant.
#[derive(Debug, Clone, Copy)]
pub(super) struct Mark {
    validity: UidValidity,
    first: Uid,
    /// What came before it counts too, when the server's search finds it.
    is_only_looked_from: bool,
}

impl Mark {
    pub(super) const fn new(validity: UidValidity, first: Uid) -> Self {
        Self {
            validity,
            first,
            is_only_looked_from: false,
        }
    }

    /// From here on every message is looked at one by one, as a server's search can be behind. An older one is found by the search.
    pub(super) const fn looked_from(validity: UidValidity, first: Uid) -> Self {
        Self {
            is_only_looked_from: true,
            ..Self::new(validity, first)
        }
    }

    /// The first number that counts at all, if the folder is still numbered as it was then.
    pub(super) fn bound_in(self, validity: UidValidity) -> Option<Uid> {
        self.in_numbering(validity)
            .filter(|_| !self.is_only_looked_from)
    }

    /// The number, if the folder is still numbered as it was then.
    pub(super) fn in_numbering(self, validity: UidValidity) -> Option<Uid> {
        (self.validity == validity).then_some(self.first)
    }
}

impl fmt::Display for Mark {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{}", self.validity.get(), self.first.get())
    }
}

/// The id of a message.
pub(super) fn message_id(folder: &ServerId, validity: UidValidity, uid: Uid) -> ServerId {
    let id = format!("{}{}", numbering(folder, validity), uid.get());
    // The token is visible ASCII and far below the limit, so this is an id; the token alone would be none of a message's.
    id.parse().unwrap_or_else(|_| folder.clone())
}

/// What the ids of all messages of a folder begin with in any generation. No token has a dot, so no other folder's begin with it.
pub(super) fn every(folder: &ServerId) -> String {
    format!("{folder}.")
}

/// What the ids of all messages of a folder begin with in this generation.
pub(super) fn numbering(folder: &ServerId, validity: UidValidity) -> String {
    format!("{}{}.", every(folder), validity.get())
}

/// The token for the folder with this lasting id.
pub(super) fn lasting_token(id: &ObjectId) -> Option<ServerId> {
    format!("{LASTING}{}", id.as_str()).parse().ok()
}

/// Whether the token was made of a lasting id.
pub(super) fn is_lasting(token: &ServerId) -> bool {
    token.as_str().starts_with(LASTING)
}

/// A token no folder ever had; `None` when the system gives no random numbers.
pub(super) fn new_token() -> Option<ServerId> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).ok()?;
    format!("f-{:032x}", u128::from_be_bytes(bytes))
        .parse()
        .ok()
}

/// A folder's path as the store keeps it: `m` for a folder with messages or `n` for a mere level, the separator's number, and
/// the name. `None` when it is too long to be kept.
pub(super) fn path_of(folder: &ServerFolder) -> Option<String> {
    write_path(&folder.name, folder.delimiter, folder.selectable)
}

pub(super) fn write_path(
    name: &MailboxName,
    delimiter: Option<char>,
    holds_messages: bool,
) -> Option<String> {
    let kind = if holds_messages { 'm' } else { 'n' };
    let delimiter = delimiter.map_or_else(String::new, |mark| format!("{:x}", u32::from(mark)));
    let path = format!("{kind}{delimiter}:{}", name.address());
    (path.chars().count() <= MAX_PATH).then_some(path)
}

/// Reads [`path_of`] back.
pub(super) fn read_path(path: &str) -> Option<Place> {
    let (head, address) = path.split_once(':')?;
    let holds_messages = match head.chars().next()? {
        'm' => true,
        'n' => false,
        _ => return None,
    };
    Some(Place {
        name: MailboxName::from_address(address).ok()?,
        holds_messages,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_says_nothing_about_another_numbering() {
        let at = |id: &str| MessageAt::read(&id.parse().unwrap()).unwrap();
        let one = at("f-1.7.3");
        assert_eq!(one.is(&at("f-1.7.3")), Some(true));
        assert_eq!(one.is(&at("f-1.7.4")), Some(false));
        assert_eq!(one.is(&at("f-2.7.3")), Some(false));
        for number in ["3", "4"] {
            assert_eq!(one.is(&at(&format!("f-1.8.{number}"))), None);
        }
        let mark = Mark::new(one.validity, one.uid);
        assert_eq!(mark.in_numbering(one.validity), Some(one.uid));
        assert_eq!(mark.in_numbering(at("f-1.8.3").validity), None);
    }

    #[test]
    fn ids_come_back() {
        for token in ["f-00ff", "o-F.dotted.id"] {
            let folder: ServerId = token.parse().unwrap();
            let at = MessageAt {
                folder: folder.clone(),
                validity: UidValidity::new(7).unwrap(),
                uid: Uid::new(4_294_967_295).unwrap(),
            };
            let id = message_id(&folder, at.validity, at.uid);
            assert_eq!(at.id(), id);
            let read = MessageAt::read(&id).unwrap();
            assert_eq!(read.is(&at), Some(true));
            assert_eq!((read.folder, read.uid), (at.folder, at.uid));
        }
        for none in ["AAMk", "f-1.7", "f-1.0.3", "f-1.7.0", "f-1.7.x", ".7.3"] {
            assert!(MessageAt::read(&none.parse().unwrap()).is_none(), "{none}");
        }
    }

    #[test]
    fn tokens_are_new() {
        let (one, other) = (new_token().unwrap(), new_token().unwrap());
        assert_ne!(one, other);
        assert!(!is_lasting(&one));
    }

    #[test]
    fn paths_come_back() {
        let name = MailboxName::new("Work/a:b: Köln").unwrap();
        for (delimiter, holds_messages) in [(Some('/'), true), (Some(':'), false), (None, true)] {
            let path = write_path(&name, delimiter, holds_messages).unwrap();
            let place = read_path(&path).unwrap();
            assert_eq!(
                (place.name, place.holds_messages),
                (name.clone(), holds_messages)
            );
        }
        for none in ["", "t:Work", "x2f:t:Work", "m2f:Work", "m2f"] {
            assert_eq!(read_path(none), None, "{none}");
        }
        let long = MailboxName::new(&"x".repeat(1100)).unwrap();
        assert_eq!(write_path(&long, None, true), None);
    }
}
