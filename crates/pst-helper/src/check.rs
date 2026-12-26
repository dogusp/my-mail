//! What the program that reads the file may answer to each question. It works on a stranger's file, and what took it
//! over could say anything: here is what is let through.

use std::collections::HashMap;

use my_mail_model::FolderName;
use my_mail_pst::{
    Contents, Folder, FolderId, ItemKind, LeftOut, Loss, MAX_ITEM_BYTES, MessageId, Role,
};

use crate::error::Lie;
use crate::protocol::{Answer, Entry, NotRead, NotWritten};

/// What the reader has as limits, and a little more.
const MAX_FOLDERS: usize = 100_100;
const MAX_FOLDER_NAME: usize = 2048;
/// A real folder has a few hundred thousand messages. This is what keeps the sum of all from being too large for a
/// number.
const MAX_ITEMS: u64 = u32::MAX as u64;
/// What is left out of all folders together: so many things in as many folders as there can be.
const MAX_LEFT_OUT: u64 = MAX_ITEMS * MAX_FOLDERS as u64;
const MAX_DEPTH: usize = 70;
const MAX_LOSSES: usize = 50_000;
/// Characters.
const MAX_LOSS_NAME: usize = 250;
/// A number of a message and the spaces around it.
const MAX_PATCH: usize = 1000;

/// Follows the answers to one question.
pub trait Task {
    /// What comes of it.
    type Done;

    /// Takes the next answer.
    ///
    /// # Errors
    /// When it cannot be.
    fn answer(&mut self, answer: Answer) -> Result<(), Lie>;

    /// Takes so many bytes of content, which have been written already.
    ///
    /// # Errors
    /// When there may be none.
    fn content(&mut self, _bytes: usize) -> Result<(), Lie> {
        Err(Lie::OutOfPlace)
    }

    /// Bytes that have to be put in place of others now: the place in the message, and what belongs there.
    fn patch(&mut self) -> Option<(u64, Vec<u8>)> {
        None
    }

    /// The program is done with the question.
    ///
    /// # Errors
    /// When it has not answered it.
    fn done(self) -> Result<Self::Done, Lie>;
}

/// The one answer to a small question.
pub(crate) struct Once<T, F> {
    read: F,
    found: Option<T>,
}

impl<T, F: Fn(Answer) -> Option<T>> Once<T, F> {
    /// `read` knows the right answers.
    pub(crate) const fn new(read: F) -> Self {
        Self { read, found: None }
    }
}

impl<T, F: Fn(Answer) -> Option<T>> Task for Once<T, F> {
    type Done = T;

    fn answer(&mut self, answer: Answer) -> Result<(), Lie> {
        if self.found.is_some() {
            return Err(Lie::OutOfPlace);
        }
        self.found = Some((self.read)(answer).ok_or(Lie::OutOfPlace)?);
        Ok(())
    }

    fn done(self) -> Result<T, Lie> {
        self.found.ok_or(Lie::NoAnswer)
    }
}

/// The folders.
#[derive(Default)]
pub struct Survey {
    folders: Vec<Folder>,
    /// How deep each is.
    depths: HashMap<FolderId, usize>,
    found: Option<Result<Contents, NotRead>>,
}

impl Survey {
    fn folder(&mut self, folder: Folder) -> Result<(), Lie> {
        if self.folders.len() >= MAX_FOLDERS || folder.items > MAX_ITEMS {
            return Err(Lie::TooMany);
        }
        if folder.name.len() > MAX_FOLDER_NAME {
            return Err(Lie::Name);
        }
        let depth = match &folder.parent {
            Some(parent) => self.depths.get(parent).ok_or(Lie::Folder)? + 1,
            None => 0,
        };
        let is_found = folder.role == Some(Role::Found);
        if depth > MAX_DEPTH
            || is_found != (folder.id == FolderId::FOUND)
            || self.depths.insert(folder.id, depth).is_some()
        {
            return Err(Lie::Folder);
        }
        self.folders.push(folder);
        Ok(())
    }
}

/// Whether a number is one that no file has. They are added up later.
fn has_too_many(left_out: &LeftOut) -> bool {
    // Every one of them by its name, so that one more is not forgotten here.
    let LeftOut {
        calendar,
        contacts,
        tasks,
        notes,
        journal,
        other,
    } = left_out;
    let all = [calendar, contacts, tasks, notes, journal, other];
    all.into_iter().any(|count| *count > MAX_LEFT_OUT)
}

impl Task for Survey {
    type Done = Result<Contents, NotRead>;

    fn answer(&mut self, answer: Answer) -> Result<(), Lie> {
        if self.found.is_some() {
            return Err(Lie::OutOfPlace);
        }
        match answer {
            Answer::Folders(folders) => {
                for folder in folders {
                    self.folder(folder)?;
                }
            }
            Answer::Contents {
                left_out,
                is_damaged,
                is_complete,
            } => {
                // The reader says it otherwise when there are none.
                if self.folders.is_empty() {
                    return Err(Lie::NoAnswer);
                }
                if has_too_many(&left_out) {
                    return Err(Lie::TooMany);
                }
                self.found = Some(Ok(Contents {
                    folders: std::mem::take(&mut self.folders),
                    left_out,
                    is_damaged,
                    is_complete,
                }));
            }
            Answer::NotRead(error) => self.found = Some(Err(error)),
            _ => return Err(Lie::OutOfPlace),
        }
        Ok(())
    }

    fn done(self) -> Result<Self::Done, Lie> {
        self.found.ok_or(Lie::NoAnswer)
    }
}

/// Some messages of a folder.
pub struct Listing {
    after: Option<MessageId>,
    most: u32,
    found: Option<Result<Entries, NotRead>>,
}

/// Messages, and the number to go on after.
type Entries = (Vec<Entry>, Option<MessageId>);

impl Listing {
    /// Of those after `after`, `most` at most.
    #[must_use]
    pub const fn new(after: Option<MessageId>, most: u32) -> Self {
        Self {
            after,
            most,
            found: None,
        }
    }
}

impl Task for Listing {
    type Done = Result<Entries, NotRead>;

    fn answer(&mut self, answer: Answer) -> Result<(), Lie> {
        if self.found.is_some() {
            return Err(Lie::OutOfPlace);
        }
        self.found = Some(match answer {
            Answer::Entries { entries, next } => {
                if entries.len() > usize::try_from(self.most).unwrap_or(usize::MAX) {
                    return Err(Lie::TooMany);
                }
                let mut last = self.after;
                for entry in &entries {
                    if last.is_some_and(|last| entry.id <= last) {
                        return Err(Lie::Order);
                    }
                    last = Some(entry.id);
                }
                // It goes on at the last message or behind it, and never where it already was.
                if next.is_some_and(|next| {
                    last.is_some_and(|last| next < last)
                        || self.after.is_some_and(|after| next <= after)
                }) {
                    return Err(Lie::Order);
                }
                Ok((entries, next))
            }
            Answer::NotRead(error) => Err(error),
            _ => return Err(Lie::OutOfPlace),
        });
        Ok(())
    }

    fn done(self) -> Result<Self::Done, Lie> {
        self.found.ok_or(Lie::NoAnswer)
    }
}

/// What came of a message.
#[derive(Debug)]
pub struct Whole {
    pub(crate) date: Option<i64>,
    pub(crate) is_read: bool,
    pub(crate) is_draft: bool,
    pub(crate) has_made_number: bool,
    /// How many bytes came.
    pub size: u64,
    pub(crate) losses: Vec<Loss>,
}

/// A message.
#[derive(Default)]
pub struct Content {
    size: u64,
    patch: Option<(u64, Vec<u8>)>,
    is_patched: bool,
    losses: Vec<Loss>,
    found: Option<Result<Whole, NotWritten>>,
}

impl Task for Content {
    type Done = Result<Whole, NotWritten>;

    fn answer(&mut self, answer: Answer) -> Result<(), Lie> {
        if self.found.is_some() {
            return Err(Lie::OutOfPlace);
        }
        match answer {
            Answer::Patch { at, size, bytes } => {
                if self.is_patched || !self.losses.is_empty() {
                    return Err(Lie::OutOfPlace);
                }
                if size != self.size {
                    return Err(Lie::Size);
                }
                let end = at.checked_add(bytes.len() as u64);
                if bytes.is_empty()
                    || bytes.len() > MAX_PATCH
                    || end.is_none_or(|end| end > self.size)
                {
                    return Err(Lie::Patch);
                }
                self.is_patched = true;
                self.patch = Some((at, bytes));
            }
            Answer::Losses(losses) => {
                if self.losses.len() + losses.len() > MAX_LOSSES {
                    return Err(Lie::TooMany);
                }
                let is_long = |loss: &Loss| {
                    let name = loss.name.as_ref();
                    name.is_some_and(|name| name.chars().count() > MAX_LOSS_NAME)
                };
                if losses.iter().any(is_long) {
                    return Err(Lie::Name);
                }
                // The reader cleans them. One that was taken over need not: they are shown to a person.
                let clean = |mut loss: Loss| {
                    loss.name = loss.name.map(|name| FolderName::new(&name).to_string());
                    loss
                };
                self.losses.extend(losses.into_iter().map(clean));
            }
            Answer::Written {
                date,
                is_read,
                is_draft,
                has_made_number,
                size,
            } => {
                if size != self.size {
                    return Err(Lie::Size);
                }
                if self.is_patched && !has_made_number {
                    return Err(Lie::OutOfPlace);
                }
                self.found = Some(Ok(Whole {
                    date,
                    is_read,
                    is_draft,
                    has_made_number,
                    size,
                    losses: std::mem::take(&mut self.losses),
                }));
            }
            Answer::NotWritten(error) => self.found = Some(Err(error)),
            _ => return Err(Lie::OutOfPlace),
        }
        Ok(())
    }

    fn content(&mut self, bytes: usize) -> Result<(), Lie> {
        // The size a patch was given for is that of the whole message.
        if self.is_patched || !self.losses.is_empty() || self.found.is_some() {
            return Err(Lie::OutOfPlace);
        }
        self.size += bytes as u64;
        Ok(())
    }

    fn patch(&mut self) -> Option<(u64, Vec<u8>)> {
        self.patch.take()
    }

    fn done(self) -> Result<Self::Done, Lie> {
        self.found.ok_or(Lie::NoAnswer)
    }
}

/// An appointment or a contact. What comes is what comes of a message, but for its end; and nothing in it is changed later. It goes into the
/// memory of my-mail, so it has a size of its own ([`MAX_ITEM_BYTES`]), at which the reader stops too.
#[derive(Default)]
pub struct Thing {
    content: Content,
    kind: Option<ItemKind>,
}

impl Task for Thing {
    type Done = Result<(ItemKind, Whole), NotWritten>;

    fn answer(&mut self, answer: Answer) -> Result<(), Lie> {
        match answer {
            Answer::ItemWritten {
                kind: kind @ (ItemKind::Calendar | ItemKind::Contact),
                size,
            } => {
                self.content.answer(Answer::Written {
                    date: None,
                    is_read: false,
                    is_draft: false,
                    has_made_number: false,
                    size,
                })?;
                self.kind = Some(kind);
                Ok(())
            }
            Answer::Losses(_) | Answer::NotWritten(_) => self.content.answer(answer),
            _ => Err(Lie::OutOfPlace),
        }
    }

    fn content(&mut self, bytes: usize) -> Result<(), Lie> {
        self.content.content(bytes)?;
        if self.content.size > MAX_ITEM_BYTES {
            return Err(Lie::TooMany);
        }
        Ok(())
    }

    fn done(self) -> Result<Self::Done, Lie> {
        Ok(match (self.content.done()?, self.kind) {
            (Ok(whole), Some(kind)) => Ok((kind, whole)),
            (Err(error), _) => Err(error),
            (Ok(_), None) => return Err(Lie::NoAnswer),
        })
    }
}

#[cfg(test)]
mod tests {
    use my_mail_pst::{FolderKind, LeftOut, LossKind};
    use proptest::prelude::*;

    use super::*;

    fn folder(id: u32, parent: Option<u32>) -> Folder {
        Folder {
            id: FolderId::from_number(id),
            parent: parent.map(FolderId::from_number),
            name: "Inbox".to_owned(),
            kind: FolderKind::Mail,
            role: None,
            items: 1,
            is_damaged: false,
        }
    }

    fn folders(all: impl IntoIterator<Item = Folder>) -> Result<Survey, Lie> {
        let mut survey = Survey::default();
        for folder in all {
            survey.answer(Answer::Folders(vec![folder]))?;
        }
        Ok(survey)
    }

    fn contents() -> Answer {
        Answer::Contents {
            left_out: LeftOut::default(),
            is_damaged: false,
            is_complete: true,
        }
    }

    #[test]
    fn folders_come_after_the_one_they_are_in() {
        let mut survey = folders([folder(5, None), folder(3, Some(5)), folder(9, Some(3))]).ok();
        let survey = survey.as_mut().map(|survey| {
            assert_eq!(survey.answer(contents()), Ok(()));
            std::mem::take(survey)
        });
        let contents = survey.and_then(|survey| survey.done().ok()?.ok());
        assert_eq!(contents.map(|contents| contents.folders.len()), Some(3));

        let lie = |all: Vec<Folder>| folders(all).err();
        assert_eq!(lie(vec![folder(3, Some(5))]), Some(Lie::Folder));
        assert_eq!(lie(vec![folder(3, Some(3))]), Some(Lie::Folder));
        assert_eq!(
            lie(vec![folder(3, None), folder(3, None)]),
            Some(Lie::Folder)
        );
        assert_eq!(lie(vec![folder(0, None)]), Some(Lie::Folder));
        let found = |id| Folder {
            role: Some(Role::Found),
            ..folder(id, None)
        };
        assert_eq!(lie(vec![found(0)]), None);
        assert_eq!(lie(vec![found(3)]), Some(Lie::Folder));
        let deep = |depth: u32| (0..=depth).map(|id| folder(id + 1, (id > 0).then_some(id)));
        assert_eq!(lie(deep(70).collect()), None);
        assert_eq!(lie(deep(71).collect()), Some(Lie::Folder));
    }

    #[test]
    fn folders_have_limits() {
        let named = |length| Folder {
            name: "a".repeat(length),
            ..folder(3, None)
        };
        assert_eq!(folders([named(2048)]).err(), None);
        assert_eq!(folders([named(2049)]).err(), Some(Lie::Name));
        let full = |items| Folder {
            items,
            ..folder(3, None)
        };
        assert_eq!(folders([full(u64::from(u32::MAX))]).err(), None);
        assert_eq!(
            folders([full(u64::from(u32::MAX) + 1)]).err(),
            Some(Lie::TooMany)
        );
        let many = |count| folders((1..=count).map(|id| folder(id, None))).err();
        assert_eq!(many(100_100), None);
        assert_eq!(many(100_101), Some(Lie::TooMany));
    }

    #[test]
    fn what_is_left_out_has_limits() {
        type Change = fn(&mut LeftOut) -> &mut u64;
        let fields: [Change; 6] = [
            |own| &mut own.calendar,
            |own| &mut own.contacts,
            |own| &mut own.tasks,
            |own| &mut own.notes,
            |own| &mut own.journal,
            |own| &mut own.other,
        ];
        for (at, field) in fields.into_iter().enumerate() {
            let told = |count| {
                let mut left_out = LeftOut::default();
                *field(&mut left_out) = count;
                let mut survey = folders([folder(3, None)])?;
                survey.answer(Answer::Contents {
                    left_out,
                    is_damaged: false,
                    is_complete: true,
                })
            };
            assert_eq!(told(MAX_LEFT_OUT), Ok(()), "{at}");
            for count in [MAX_LEFT_OUT + 1, u64::MAX] {
                assert_eq!(told(count), Err(Lie::TooMany), "{at} {count}");
            }
        }
        // All of them together are still a number.
        assert!(MAX_LEFT_OUT.checked_mul(1000).is_some());
    }

    /// An appointment goes into the memory, and a message to the disk.
    #[test]
    fn a_thing_has_a_size() {
        let most = usize::try_from(MAX_ITEM_BYTES).unwrap();
        let mut thing = Thing::default();
        assert_eq!(thing.content(most - 1), Ok(()));
        assert_eq!(thing.content(1), Ok(()));
        let end = Answer::ItemWritten {
            kind: ItemKind::Calendar,
            size: MAX_ITEM_BYTES,
        };
        assert_eq!(thing.answer(end), Ok(()));
        assert!(matches!(thing.done(), Ok(Ok((ItemKind::Calendar, _)))));
        let mut thing = Thing::default();
        assert_eq!(thing.content(most), Ok(()));
        assert_eq!(thing.content(1), Err(Lie::TooMany));
        let mut message = Content::default();
        assert_eq!(message.content(most + 1), Ok(()));
    }

    #[test]
    fn a_survey_has_one_end() {
        let mut survey = Survey::default();
        assert_eq!(survey.answer(contents()), Err(Lie::NoAnswer));
        assert_eq!(survey.answer(Answer::Ready), Err(Lie::OutOfPlace));
        assert_eq!(survey.content(1), Err(Lie::OutOfPlace));
        assert_eq!(survey.done().err(), Some(Lie::NoAnswer));
        let mut survey = Survey::default();
        assert_eq!(survey.answer(Answer::NotRead(NotRead::NotPst)), Ok(()));
        assert_eq!(
            survey.answer(Answer::Folders(Vec::new())),
            Err(Lie::OutOfPlace)
        );
        assert_eq!(survey.done().map(Result::err), Ok(Some(NotRead::NotPst)));
    }

    fn entries(ids: &[u32], next: Option<u32>) -> Answer {
        let entry = |id: &u32| Entry {
            id: MessageId::from_number(*id),
            date: None,
            size: None,
            kind: ItemKind::Mail,
        };
        Answer::Entries {
            entries: ids.iter().map(entry).collect(),
            next: next.map(MessageId::from_number),
        }
    }

    #[test]
    fn messages_come_in_order() {
        let list = |after: Option<u32>, answer| {
            Listing::new(after.map(MessageId::from_number), 3).answer(answer)
        };
        for (after, ids, next, result) in [
            (None, &[0, 4, 7][..], None, Ok(())),
            (None, &[4, 7], Some(7), Ok(())),
            (Some(3), &[4, 7], Some(9), Ok(())),
            (Some(3), &[], None, Ok(())),
            (Some(3), &[], Some(4), Ok(())),
            (None, &[], Some(0), Ok(())),
            (None, &[1, 2, 3, 4], None, Err(Lie::TooMany)),
            (Some(4), &[4], None, Err(Lie::Order)),
            (Some(4), &[5, 5], None, Err(Lie::Order)),
            (Some(4), &[5, 7], Some(6), Err(Lie::Order)),
            (Some(4), &[], Some(4), Err(Lie::Order)),
        ] {
            assert_eq!(
                list(after, entries(ids, next)),
                result,
                "{after:?} {ids:?} {next:?}"
            );
        }
        assert_eq!(list(None, Answer::Ready), Err(Lie::OutOfPlace));
        let mut listing = Listing::new(None, 3);
        assert_eq!(listing.answer(Answer::NotRead(NotRead::CutOff)), Ok(()));
        assert_eq!(listing.answer(entries(&[], None)), Err(Lie::OutOfPlace));
        assert_eq!(listing.done(), Ok(Err(NotRead::CutOff)));
        assert_eq!(Listing::new(None, 3).done(), Err(Lie::NoAnswer));
    }

    fn patch(at: u64, size: u64, length: usize) -> Answer {
        Answer::Patch {
            at,
            size,
            bytes: vec![b'x'; length],
        }
    }

    fn written(size: u64) -> Answer {
        Answer::Written {
            date: Some(5),
            is_read: true,
            is_draft: false,
            has_made_number: false,
            size,
        }
    }

    fn losses(count: usize, name: usize) -> Answer {
        let loss = Loss {
            what: LossKind::File,
            name: Some("é".repeat(name)),
        };
        Answer::Losses(vec![loss; count])
    }

    fn message(bytes: usize) -> Content {
        let mut content = Content::default();
        assert_eq!(content.content(bytes), Ok(()));
        content
    }

    #[test]
    fn a_patch_lies_in_the_message() {
        for (at, size, length, result) in [
            (0, 2000, 1000, Ok(())),
            (1990, 2000, 10, Ok(())),
            (1991, 2000, 10, Err(Lie::Patch)),
            (0, 2000, 1001, Err(Lie::Patch)),
            (0, 2000, 0, Err(Lie::Patch)),
            (u64::MAX, 2000, 10, Err(Lie::Patch)),
            (0, 2001, 10, Err(Lie::Size)),
            (0, 1999, 10, Err(Lie::Size)),
        ] {
            let mut content = message(2000);
            assert_eq!(content.answer(patch(at, size, length)), result);
            let taken = content.patch().map(|(at, bytes)| (at, bytes.len()));
            assert_eq!(taken, result.is_ok().then_some((at, length)));
            assert_eq!(content.patch(), None);
        }
        let mut content = message(2000);
        assert_eq!(content.answer(patch(0, 2000, 10)), Ok(()));
        assert_eq!(content.answer(written(2000)), Err(Lie::OutOfPlace));
        assert_eq!(
            content.answer(patch(0, 2000, 10)),
            Err(Lie::OutOfPlace),
            "a second one"
        );
        assert_eq!(content.content(1), Err(Lie::OutOfPlace), "content after it");
    }

    #[test]
    fn losses_have_limits_and_their_place() {
        let mut content = message(10);
        assert_eq!(content.answer(losses(1, 251)), Err(Lie::Name));
        assert_eq!(content.answer(losses(49_999, 0)), Ok(()));
        assert_eq!(content.answer(losses(1, 250)), Ok(()));
        assert_eq!(content.answer(losses(1, 0)), Err(Lie::TooMany));
        assert_eq!(content.answer(patch(0, 10, 1)), Err(Lie::OutOfPlace));
        assert_eq!(content.content(1), Err(Lie::OutOfPlace));
        assert_eq!(content.answer(written(10)), Ok(()));
        let whole = content.done().ok().and_then(Result::ok);
        assert_eq!(whole.map(|whole| whole.losses.len()), Some(50_000));
    }

    #[test]
    fn names_in_losses_are_fit_to_be_shown() {
        let mut content = message(10);
        let name = "a\u{202e}b\0c\u{1b}[31m\nd";
        let loss = |name: Option<&str>| Loss {
            what: LossKind::File,
            name: name.map(str::to_owned),
        };
        let answer = Answer::Losses(vec![loss(Some(name)), loss(None)]);
        assert_eq!(content.answer(answer), Ok(()));
        assert_eq!(content.answer(written(10)), Ok(()));
        let whole = content.done().ok().and_then(Result::ok);
        let losses = whole.map(|whole| whole.losses).unwrap_or_default();
        let name = losses[0].name.clone().unwrap_or_default();
        let is_bad = |character: char| character.is_control() || character == '\u{202e}';
        assert!(!name.is_empty() && !name.contains(is_bad), "{name:?}");
        assert_eq!(losses[1].name, None);
    }

    #[test]
    fn a_message_has_one_end_and_the_size_of_what_came() {
        let mut content = message(10);
        assert_eq!(content.answer(written(9)), Err(Lie::Size));
        assert_eq!(content.answer(Answer::Ready), Err(Lie::OutOfPlace));
        assert_eq!(content.answer(written(10)), Ok(()));
        assert_eq!(content.answer(written(10)), Err(Lie::OutOfPlace));
        assert_eq!(content.content(1), Err(Lie::OutOfPlace));
        let whole = content.done().ok().and_then(Result::ok);
        assert!(whole.is_some_and(|whole| !whole.has_made_number && whole.size == 10));
        let mut content = message(10);
        assert_eq!(
            content.answer(Answer::NotWritten(NotWritten::TooLarge)),
            Ok(())
        );
        assert!(matches!(content.done(), Ok(Err(NotWritten::TooLarge))));
        assert_eq!(message(10).done().err(), Some(Lie::NoAnswer));
    }

    #[test]
    fn an_item_is_one_of_two_kinds_and_is_never_changed() {
        let ended = |kind, size| Answer::ItemWritten { kind, size };
        let thing = |bytes| {
            let mut thing = Thing::default();
            assert_eq!(thing.content(bytes), Ok(()));
            thing
        };
        for kind in [ItemKind::Calendar, ItemKind::Contact] {
            let mut item = thing(10);
            assert_eq!(item.answer(losses(2, 5)), Ok(()));
            assert_eq!(item.content(1), Err(Lie::OutOfPlace));
            assert_eq!(item.answer(ended(kind, 9)), Err(Lie::Size));
            assert_eq!(item.answer(ended(kind, 10)), Ok(()));
            assert_eq!(item.answer(ended(kind, 10)), Err(Lie::OutOfPlace));
            let done = item.done().ok().and_then(Result::ok);
            let done = done.map(|(kind, whole)| (kind, whole.size, whole.losses.len()));
            assert_eq!(done, Some((kind, 10, 2)));
        }
        for wrong in [
            ended(ItemKind::Mail, 10),
            ended(ItemKind::Other, 10),
            written(10),
            patch(0, 10, 1),
            Answer::Ready,
        ] {
            assert_eq!(thing(10).answer(wrong), Err(Lie::OutOfPlace));
        }
        assert_eq!(
            message(10).answer(ended(ItemKind::Contact, 10)),
            Err(Lie::OutOfPlace)
        );
        let mut item = thing(10);
        assert_eq!(
            item.answer(Answer::NotWritten(NotWritten::TooLarge)),
            Ok(())
        );
        assert!(matches!(item.done(), Ok(Err(NotWritten::TooLarge))));
        assert_eq!(thing(10).done().err(), Some(Lie::NoAnswer));
    }

    #[test]
    fn a_small_question_has_one_answer() {
        let ready = || Once::new(|answer| matches!(answer, Answer::Ready).then_some(()));
        let mut once = ready();
        assert_eq!(once.answer(contents()), Err(Lie::OutOfPlace));
        assert_eq!(once.answer(Answer::Ready), Ok(()));
        assert_eq!(once.answer(Answer::Ready), Err(Lie::OutOfPlace));
        assert_eq!(once.done(), Ok(()));
        assert_eq!(ready().done(), Err(Lie::NoAnswer));
        assert_eq!(ready().patch(), None);
    }

    proptest! {
        /// Whatever is listed, going on from it ends.
        #[test]
        fn every_step_goes_further(
            after in proptest::option::of(0..20_u32),
            ids in proptest::collection::vec(0..20_u32, 0..4),
            next in proptest::option::of(0..20_u32),
        ) {
            let mut listing = Listing::new(after.map(MessageId::from_number), 3);
            if listing.answer(entries(&ids, next)).is_ok() {
                prop_assert!(next.is_none_or(|next| after.is_none_or(|after| next > after)));
                prop_assert!(ids.is_sorted_by(|a, b| a < b));
                prop_assert!(ids.iter().all(|id| after.is_none_or(|after| *id > after)));
            }
        }
    }
}
