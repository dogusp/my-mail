//! The ids of folders and messages, and the paths of folders.
//!
//! A message is `<token>.<uidvalidity>.<uid>`. The token is made once for a folder and stays when the folder is renamed:
//! `o-` and the server's own lasting id where it gives one (`OBJECTID`), so that a rename made elsewhere is recognised;
//! `f-` and chance otherwise.

use my_mail_imap::{MailboxName, ObjectId, ServerFolder, Uid, UidValidity};
use my_mail_model::ServerId;

use super::Place;

/// The longest path the store takes, in characters.
const MAX_PATH: usize = 1024;
/// How the token of a folder with a lasting id of the server's begins.
const LASTING: &str = "o-";

/// Where a message is.
#[derive(Debug, Clone, PartialEq, Eq)]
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
}

/// The id of a message.
pub(super) fn message_id(folder: &ServerId, validity: UidValidity, uid: Uid) -> ServerId {
    let id = format!("{}{}", numbering(folder, validity), uid.get());
    // The token is visible ASCII and far below the limit, so this is an id; the token alone would be none of a message's.
    id.parse().unwrap_or_else(|_| folder.clone())
}

/// What the ids of all messages of a folder begin with in this generation.
pub(super) fn numbering(folder: &ServerId, validity: UidValidity) -> String {
    format!("{folder}.{}.", validity.get())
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
    fn ids_come_back() {
        for token in ["f-00ff", "o-F.dotted.id"] {
            let folder: ServerId = token.parse().unwrap();
            let at = MessageAt {
                folder: folder.clone(),
                validity: UidValidity::new(7).unwrap(),
                uid: Uid::new(4_294_967_295).unwrap(),
            };
            let id = message_id(&folder, at.validity, at.uid);
            assert_eq!(MessageAt::read(&id), Some(at));
        }
        for none in ["AAMk", "f-1.7", "f-1.0.3", "f-1.7.0", "f-1.7.x", ".7.3"] {
            assert_eq!(MessageAt::read(&none.parse().unwrap()), None, "{none}");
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
