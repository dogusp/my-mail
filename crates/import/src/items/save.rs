//! Calendars and contacts that are saved as files: one `.ics` for each calendar, one `.vcf` for contacts.
//!
//! 1. The events or contacts are written into a file that has not its name yet.
//! 2. [`Saving::finish`] puts a calendar together, waits until everything is on the disk, reads it again and counts it. Only then may whoever
//!    made the file give it its name, and it is never mistaken for a whole one before.
//!
//! Where the files are, what they are called and who removes one that is given up is the caller's. One that is cut off is begun again: a file
//! of events is small beside one of mail.
//!
//! Events and contacts are written as they are given here, also what my-mail has no place for. Everything here blocks: it belongs off the
//! threads of the runtime.

use std::fmt;
use std::fs::File;
use std::io::{self, BufWriter, Read, Seek as _, Write};

use my_mail_ical::{Calendar, Contact, Gathering};
use sha2::{Digest as _, Sha256};

use super::index::{Index, MOST_PIECES};

/// Why a file is not whole. It is of no use then.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SaveError {
    /// It could not be written: the disk is full ([`io::ErrorKind::StorageFull`]), takes no file as large
    /// ([`io::ErrorKind::FileTooLarge`]), or is gone.
    #[error("the file could not be written")]
    Write(#[from] io::Error),
    /// Read again it was not what had been written.
    #[error("the file on the disk is not what was written")]
    Different,
}

/// A file that is whole and on the disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Saved {
    /// How many events or contacts were given for it. An event with changed times is one.
    pub items: u64,
    /// Its size.
    pub bytes: u64,
}

/// A file that is being written.
pub struct Saving {
    out: Counted,
    /// What is around the events; `None` for contacts.
    around: Option<Gathering>,
    items: u64,
    /// Every event by itself, also one that changes a single time; or every contact.
    pieces: usize,
}

impl fmt::Debug for Saving {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Saving")
            .field("items", &self.items)
            .finish_non_exhaustive()
    }
}

/// What is written, with its size and checksum.
struct Counted {
    file: BufWriter<File>,
    sum: Sha256,
    bytes: u64,
}

impl Counted {
    fn new(file: File) -> Self {
        Self {
            file: BufWriter::new(file),
            sum: Sha256::new(),
            bytes: 0,
        }
    }

    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.file.write_all(bytes)?;
        self.sum.update(bytes);
        self.bytes += bytes.len() as u64;
        Ok(())
    }

    /// Everything is on the disk; the file, at its beginning.
    fn settle(self) -> io::Result<(File, u64, [u8; 32])> {
        let mut file = self.file.into_inner().map_err(io::Error::from)?;
        file.sync_all()?;
        file.rewind()?;
        Ok((file, self.bytes, self.sum.finalize().into()))
    }
}

impl Saving {
    /// Begins the file of a calendar that is called `name`. Its events go into the empty file `events`, which is of no use afterwards: what
    /// stands before them is known only at the end. It must be open for reading too.
    #[must_use]
    pub fn calendar(name: &str, events: File) -> Self {
        Self::new(events, Some(Gathering::new(name)))
    }

    /// Begins a file of contacts in the empty file `contacts`. It must be open for reading too.
    #[must_use]
    pub fn contacts(contacts: File) -> Self {
        Self::new(contacts, None)
    }

    fn new(file: File, around: Option<Gathering>) -> Self {
        Self {
            out: Counted::new(file),
            around,
            items: 0,
            pieces: 0,
        }
    }

    /// Adds an event with all that is said about single times of it. Contacts have no place for one: it is an error of the caller, and nothing
    /// is written.
    ///
    /// # Errors
    /// When it cannot be written. The file is of no use then.
    pub fn event(&mut self, event: &Calendar) -> Result<(), SaveError> {
        let Some(around) = &mut self.around else {
            debug_assert!(false, "an event among contacts");
            return Ok(());
        };
        let (text, pieces) = around.add(event);
        self.out.write(text.as_bytes())?;
        self.items += event.series.len() as u64;
        self.pieces += pieces;
        Ok(())
    }

    /// Adds a contact, or a group of them. A calendar has no place for one, as with [`Saving::event`].
    ///
    /// # Errors
    /// When it cannot be written. The file is of no use then.
    pub fn contact(&mut self, contact: &Contact) -> Result<(), SaveError> {
        if self.around.is_some() {
            debug_assert!(false, "a contact in a calendar");
            return Ok(());
        }
        self.out.write(contact.to_text().as_bytes())?;
        self.items += 1;
        self.pieces += 1;
        Ok(())
    }

    /// How many events or contacts were added so far.
    #[must_use]
    pub const fn items(&self) -> u64 {
        self.items
    }

    /// How many bytes were written so far.
    #[must_use]
    pub const fn bytes(&self) -> u64 {
        self.out.bytes
    }

    /// Everything was added: the file is on the disk, was read again, and is what was written. A calendar is put together in the empty file
    /// that `whole` makes, open for reading too; contacts stay in theirs, and `whole` is not asked.
    ///
    /// # Errors
    /// [`SaveError`].
    pub fn finish(self, whole: impl FnOnce() -> io::Result<File>) -> Result<Saved, SaveError> {
        let Self {
            out,
            around,
            items,
            pieces,
        } = self;
        let (mut file, mut bytes, mut sum) = out.settle()?;
        if let Some(around) = around {
            let mut out = Counted::new(whole()?);
            out.write(around.head().as_bytes())?;
            let copied = copy(&mut file, |piece| out.write(piece))?;
            if copied != sum {
                return Err(SaveError::Different);
            }
            out.write(Gathering::END.as_bytes())?;
            (file, bytes, sum) = out.settle()?;
        }
        check(&mut file, bytes, sum, pieces)?;
        Ok(Saved { items, bytes })
    }
}

/// Reads the rest of a file and gives its checksum.
fn copy(file: &mut File, mut to: impl FnMut(&[u8]) -> io::Result<()>) -> io::Result<[u8; 32]> {
    let mut sum = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => return Ok(sum.finalize().into()),
            Ok(read) => {
                sum.update(&buffer[..read]);
                to(&buffer[..read])?;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

/// Whether the file is what was written, and has so many events or contacts for whoever reads it.
fn check(file: &mut File, bytes: u64, sum: [u8; 32], pieces: usize) -> Result<(), SaveError> {
    file.rewind()?;
    if file.metadata()?.len() != bytes || copy(file, |_| Ok(()))? != sum {
        return Err(SaveError::Different);
    }
    file.rewind()?;
    let index = Index::of(file, &mut { MOST_PIECES })?;
    let found: usize = index.groups.iter().map(|group| group.spans.len()).sum();
    // More than are ever counted are there all the same.
    let rest = usize::try_from(index.rest).unwrap_or(usize::MAX);
    if found.saturating_add(rest) != pieces || index.groups.iter().any(|group| group.is_cut) {
        tracing::warn!(
            found,
            pieces,
            "a saved file does not have in it what was written"
        );
        return Err(SaveError::Different);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs::{self, OpenOptions};
    use std::path::PathBuf;

    use my_mail_ical::CardVersion;
    use proptest::prelude::*;

    use super::super::{Shelf, find};
    use super::*;

    fn event(uid: &str, more: &str) -> Calendar {
        let text = format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:{uid}\r\nDTSTART;TZID=Europe/Berlin:20260701T100000\r\n\
             RRULE:FREQ=DAILY;COUNT=5\r\nX-OTHERS-OWN:kept\r\nEND:VEVENT\r\n{more}END:VCALENDAR\r\n"
        );
        Calendar::read(text.as_bytes()).unwrap()
    }

    fn changed(uid: &str) -> Calendar {
        let one = format!(
            "BEGIN:VEVENT\r\nUID:{uid}\r\nRECURRENCE-ID;TZID=Europe/Berlin:20260702T100000\r\n\
             DTSTART;TZID=Europe/Berlin:20260702T110000\r\nEND:VEVENT\r\n"
        );
        event(uid, &one)
    }

    fn contact(name: &str) -> Contact {
        let mut contact = Contact::new("0b0c1b0e-58a4-4f0e-8c9e-0a4d2f0d7c11", CardVersion::V4);
        contact.set_full_name(name);
        contact
    }

    /// The files of one calendar: that of its events, and the whole one.
    struct Files(tempfile::TempDir);

    impl Files {
        fn new() -> Self {
            Self(tempfile::tempdir().unwrap())
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.path().join(name)
        }

        fn new_file(&self, name: &str) -> io::Result<File> {
            let mut options = OpenOptions::new();
            options.read(true).write(true).create_new(true);
            options.open(self.path(name))
        }

        fn begin(&self, is_calendar: bool) -> Saving {
            let file = self.new_file("events").unwrap();
            if is_calendar {
                Saving::calendar("Work", file)
            } else {
                Saving::contacts(file)
            }
        }

        fn finish(&self, saving: Saving) -> Result<Saved, SaveError> {
            saving.finish(|| self.new_file("whole.ics"))
        }
    }

    #[test]
    fn a_calendar_is_saved_whole_and_reads_again() {
        let files = Files::new();
        let mut saving = files.begin(true);
        saving.event(&event("a", "")).unwrap();
        saving.event(&changed("b")).unwrap();
        assert_eq!(saving.items(), 2);
        assert!(saving.bytes() > 0);
        let saved = files.finish(saving).unwrap();
        let path = files.path("whole.ics");
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!((saved.items, saved.bytes), (2, text.len() as u64));
        assert_eq!(text.matches("X-OTHERS-OWN:kept").count(), 2);

        let finds = find(&[path]).unwrap();
        let [shelf] = &finds.shelves[..] else {
            panic!("one calendar");
        };
        assert_eq!((shelf.name(), shelf.len()), ("Work", 2));
        assert_eq!(shelf.left_out(), []);
        let read = Calendar::read(text.as_bytes()).unwrap();
        let before = [event("a", ""), changed("b")];
        for (read, given) in read.series.iter().zip(&before) {
            let events = |own: &my_mail_ical::Series| {
                let all = own.events().map(|one| one.component().clone());
                all.collect::<Vec<_>>()
            };
            assert_eq!(events(read), events(&given.series[0]));
        }
    }

    #[test]
    fn contacts_are_saved_and_read_again() {
        let files = Files::new();
        let mut saving = files.begin(false);
        let mut group = contact("Rowing");
        group.make_group();
        for one in [contact("Lena Fischer"), contact("Mara Rossi"), group] {
            saving.contact(&one).unwrap();
        }
        let saved = files.finish(saving).unwrap();
        assert_eq!(saved.items, 3);
        assert!(!files.path("whole.ics").exists());
        let read = Contact::read_all(&fs::read(files.path("events")).unwrap()).unwrap();
        let names: Vec<_> = read.iter().map(Contact::full_name).collect();
        assert_eq!(names, ["Lena Fischer", "Mara Rossi", "Rowing"]);
        assert!(read[2].is_group());
    }

    #[test]
    fn empty_ones_are_saved_too() {
        for is_calendar in [true, false] {
            let files = Files::new();
            let saved = files.finish(files.begin(is_calendar)).unwrap();
            assert_eq!((saved.items, saved.bytes > 0), (0, is_calendar));
        }
    }

    #[test]
    fn a_file_that_is_not_what_was_written_is_refused() {
        for (is_calendar, change) in [
            (true, &b"X"[..]),
            // Every event is still there, and one is another.
            (true, b"BEGIN:VEVENT\r\nUID:z"),
            (false, b"X"),
            // Whole, but more than was written.
            (false, b"BEGIN:VCARD\r\nFN:Eve\r\nEND:VCARD\r\n"),
        ] {
            let files = Files::new();
            let mut saving = files.begin(is_calendar);
            if is_calendar {
                saving.event(&event("a", "")).unwrap();
            } else {
                saving.contact(&contact("Lena")).unwrap();
            }
            // Another program changes it: what is written then stands behind that.
            saving.out.file.flush().unwrap();
            let mut other = OpenOptions::new()
                .write(true)
                .open(files.path("events"))
                .unwrap();
            other.write_all(change).unwrap();
            let failed = files.finish(saving);
            assert!(matches!(failed, Err(SaveError::Different)), "{failed:?}");
        }
    }

    #[test]
    fn a_second_file_that_cannot_be_made_is_an_error() {
        let files = Files::new();
        let mut saving = files.begin(true);
        saving.event(&event("a", "")).unwrap();
        let failed = saving.finish(|| Err(io::ErrorKind::NotFound.into()));
        assert!(
            matches!(&failed, Err(SaveError::Write(error)) if error.kind() == io::ErrorKind::NotFound)
        );
    }

    /// The bytes can be right and the count wrong only when what was given is no event for a reader: it is found before it gets its name.
    #[test]
    fn what_a_reader_would_not_find_is_noticed() {
        let mut file = tempfile::tempfile().unwrap();
        let text = b"BEGIN:VCARD\r\nFN:A\r\nEND:VCARD\r\nBEGIN:VCARD\r\nFN:B\r\n";
        file.write_all(text).unwrap();
        let sum: [u8; 32] = Sha256::digest(text).into();
        let size = text.len() as u64;
        for pieces in [1, 2, 3] {
            let checked = check(&mut file, size, sum, pieces);
            assert!(matches!(checked, Err(SaveError::Different)), "{pieces}");
        }
        assert!(matches!(
            check(&mut file, size + 1, sum, 2),
            Err(SaveError::Different)
        ));
    }

    /// `/dev/full` answers as a full disk does.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_full_disk_is_said() {
        let file = OpenOptions::new().write(true).open("/dev/full").unwrap();
        let mut out = Counted::new(file);
        let failed = out.write(&vec![b'a'; 100_000]).unwrap_err();
        assert_eq!(failed.kind(), io::ErrorKind::StorageFull);
    }

    proptest! {
        /// Whatever a calendar is called, its file reads again and has the event.
        #[test]
        fn a_calendar_of_any_name_reads_again(name in ".{0,300}") {
            let files = Files::new();
            let mut saving = Saving::calendar(&name, files.new_file("events").unwrap());
            saving.event(&event("a", "")).unwrap();
            files.finish(saving).unwrap();
            let shelf = Shelf::open("", File::open(files.path("whole.ics")).unwrap());
            prop_assert_eq!(shelf.unwrap().unwrap().len(), 1);
        }
    }
}
