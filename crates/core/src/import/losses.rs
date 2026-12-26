//! What is missing after an import: its kinds, their words, and the list that can be saved. The words are written once, here, and
//! drawn by the interface.

use std::io::{self, Write};
use std::path::Path;

use jiff::tz::TimeZone;
use my_mail_discover::Provider;
use my_mail_import::items::{ItemLoss, ItemLossKind};
use my_mail_import::{Aside, LeftOut, LossKind, Record, Sign, What, Why};
use my_mail_model::{Account, AccountKind, FolderName, Identity, Timestamp, is_bidi_control};
use my_mail_provider::calendar::EventLoss;
use my_mail_store::{FileText, ImportId, ImportThing, LossAbout, LossToAdd, Store, StoreError};
use my_mail_system::private::{self, Readers};

use crate::reading::FileProblem;

/// So many losses are read at once for the list.
const PAGE: u32 = 1000;

macro_rules! kinds {
    ($($(#[$doc:meta])* $kind:ident = $code:literal, [$($words:literal),+];)+) => {
        /// What is missing, or was only noticed.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub enum ImportLossKind { $($(#[$doc])* $kind,)+ }

        impl ImportLossKind {
            #[cfg(test)]
            const ALL: &[Self] = &[$(Self::$kind,)+];

            /// As it is stored. Never changed.
            pub(crate) const fn code(self) -> &'static str {
                match self { $(Self::$kind => $code,)+ }
            }

            /// What a newer my-mail stored is [`Something`](Self::Something) here.
            pub(crate) fn from_code(code: &str) -> Self {
                match code { $($code => Self::$kind,)+ _ => Self::Something }
            }

            /// Its sentences: of a message, the only one; otherwise for one, for several, and for when nobody knows how many.
            const fn sentences(self) -> &'static [&'static str] {
                match self { $(Self::$kind => &[$($words),+],)+ }
            }
        }
    };
}

kinds! {
    /// Something this version has no word for.
    Something = "something", ["something is missing", "{n} things are missing", "something is missing"];

    // Of the source as a whole.
    /// Messages that were deleted, and only not taken out of the file yet.
    DeletedBefore = "deleted", ["1 message had been deleted before", "{n} messages had been deleted before", "some messages had been deleted before"];
    /// Appointments.
    Calendar = "calendar", ["1 event wasn't brought in", "{n} events weren't brought in", "events weren't brought in"];
    /// Contacts.
    Contacts = "contacts", ["1 contact wasn't brought in", "{n} contacts weren't brought in", "contacts weren't brought in"];
    /// Tasks.
    Tasks = "tasks", ["1 task wasn't brought in", "{n} tasks weren't brought in", "tasks weren't brought in"];
    /// Notes.
    Notes = "notes", ["1 note wasn't brought in", "{n} notes weren't brought in", "notes weren't brought in"];
    /// Entries of a journal.
    Journal = "journal", ["1 journal entry wasn't brought in", "{n} journal entries weren't brought in", "journal entries weren't brought in"];
    /// Something else that is no mail.
    OtherItems = "other_items", ["1 item that isn't mail wasn't brought in", "{n} items that aren't mail weren't brought in", "items that aren't mail weren't brought in"];
    /// Outlook files in a folder.
    OutlookFiles = "outlook_files", ["bring in this Outlook file by itself", "bring in these {n} Outlook files one by one", "bring in the Outlook files one by one"];
    /// Links to a file or folder elsewhere.
    Links = "links", ["1 link to another place wasn't followed", "{n} links to other places weren't followed", "links to other places weren't followed"];
    /// Files that are no mail.
    Files = "files", ["this file isn't mail", "{n} files aren't mail", "some files aren't mail"];
    /// A file that could not be read.
    Unreadable = "unreadable", ["this file couldn't be opened", "{n} files couldn't be opened", "some files couldn't be opened"];
    /// A part of a folder, or of a file.
    DamagedPart = "damaged_part", ["damaged here, there may have been more messages", "damaged in {n} places, there may have been more messages", "damaged here, there may have been more messages"];
    /// The last message of a folder seems to be cut off.
    CutFolder = "cut_folder", ["breaks off here, there may have been more messages", "breaks off in {n} places, there may have been more messages", "breaks off here, there may have been more messages"];
    /// The rest of a folder, or of the source.
    Rest = "rest", ["the rest couldn't be read", "the rest couldn't be read", "the rest couldn't be read"];
    /// Folders beyond the most there can be.
    MoreFolders = "more_folders", ["1 folder too many: its messages are in the folder above it", "{n} folders too many: their messages are in the folder above them", "too many folders: their messages are in the folder above them"];
    /// The numbers of the first look do not add up.
    NotCounted = "not_counted", ["my-mail can't say what became of 1 message", "my-mail can't say what became of {n} messages", "my-mail can't say what became of {n} messages"];

    // Of a message.
    /// The file is damaged there.
    Damaged = "damaged", ["couldn't be read, the file is damaged here"];
    /// It ended the program that reads the file.
    Stopped = "stopped", ["couldn't be read, the file is damaged here"];
    /// It is no mail.
    NotMail = "not_mail", ["this isn't a message"];
    /// It is larger than what the server takes.
    TooLarge = "too_large", ["too large for this account"];
    /// More came out of the file than it can hold.
    TooMuch = "too_much", ["left out, the file gives more than it can hold"];
    /// The connection was too slow for something of its size.
    TooSlow = "too_slow", ["the connection was too slow for it"];
    /// The server does not take it.
    Refused = "refused", ["{server} didn't accept it"];
    /// No answer came, however often it was sent.
    NoAnswer = "no_answer", ["{server} didn't answer, and it isn't there"];
    /// It may be in.
    Unsure = "unsure", ["not certain whether it arrived"];
    /// The same: the server did not answer and does not show it.
    NotShown = "not_shown", ["not certain whether it arrived"];
    /// The same: the server did not answer, and nobody could look.
    NotLooked = "not_looked", ["not certain whether it arrived"];

    // In a message that came in.
    /// Its date: it got that of its file.
    Date = "date", ["date missing, it has the date of the file"];
    /// Where it begins or ends.
    End = "end", ["not certain where it begins or ends"];
    /// The file has a hole there.
    Hole = "hole", ["a part in the middle is missing"];
    /// It is cut off.
    CutMessage = "cut", ["the end is missing"];
    /// The text, or its end.
    Text = "text", ["text missing"];
    /// Only the plain text is left.
    Look = "look", ["only the plain text is left, without its look"];
    /// Something of who sent it, when, to whom or what about.
    Details = "details", ["sender, recipients, date or subject missing"];
    /// Whom it went to.
    People = "people", ["a recipient is missing"];
    /// Only the name is known.
    Address = "address", ["only the name is left, the address is missing"];
    /// A file.
    File = "file", ["this attached file is missing"];
    /// More files of an event than are named one by one.
    MoreFiles = "more_files", ["1 more attached file is missing", "{n} more attached files are missing", "more attached files are missing"];
    /// The end of a file.
    FileEnd = "file_end", ["the end of this attached file is missing"];
    /// A file that never was in the message.
    LinkedFile = "linked_file", ["this file was only linked, it never was in the message"];
    /// An attached message.
    AttachedMessage = "attached_message", ["an attached message is missing"];
    /// Outlook's own details of a meeting.
    Meeting = "meeting", ["details of the meeting are missing"];
    /// A checksum was wrong.
    Doubtful = "doubtful", ["may read a little differently than it did"];

    // In an event or a contact that came in.
    /// Its time zone was only guessed.
    Zone = "zone", ["its time zone couldn't be read, check the time"];
    /// Lines of it.
    Lines = "lines", ["1 line couldn't be read", "{n} lines couldn't be read", "some lines couldn't be read"];
    /// Who holds the meeting; with a name, that of whoever has no address.
    Organizer = "organizer", ["the file doesn't say who organizes this meeting, so you can't answer it"];
    /// Reminders that would have been mails.
    MailReminder = "mail_reminder", ["1 reminder by mail was left out", "{n} reminders by mail were left out", "reminders by mail were left out"];
    /// Older copies of the same event.
    OlderCopy = "older_copy", ["1 older copy of it was left out", "{n} older copies of it were left out", "older copies of it were left out"];

    // Of what the server kept.
    /// The server said yes, and it is not there.
    Vanished = "vanished", ["{server} accepted it but doesn't show it"];
    /// The server gave it another date.
    OtherDate = "other_date", ["has another date at {server}"];
    /// It is not read there.
    NotRead = "not_read", ["shows as not read at {server}"];
    /// Its star.
    Flag = "flag", ["came in without its flag"];
    /// Its labels but the first.
    Labels = "labels", ["came in without some of its labels"];
    /// The server counts fewer than were sent.
    Fewer = "fewer", ["{server} shows 1 message fewer than was sent", "{server} shows {n} messages fewer than were sent", "{server} shows {n} messages fewer than were sent"];
    /// It is in twice.
    Twice = "twice", ["is in twice"];

    // Only noticed.
    /// A list a mail program makes for itself.
    Index = "aside_index", ["1 list a mail program makes for itself", "{n} lists a mail program makes for itself", "1 list a mail program makes for itself"];
    /// Settings of a mail program.
    ProgramSettings = "aside_settings", ["1 file with a mail program's settings", "{n} files with a mail program's settings", "1 file with a mail program's settings"];
    /// A copy for the search of Windows.
    SearchCopy = "aside_search", ["1 copy that Windows makes for its search", "{n} copies that Windows makes for its search", "1 copy that Windows makes for its search"];
    /// A hidden file.
    Hidden = "aside_hidden", ["1 hidden file without mail in it", "{n} hidden files without mail in them", "1 hidden file without mail in it"];
    /// Signs that need not be damage.
    OpenHeader = "sign_header", ["the last message of 1 file ends in an unusual way, and may still be complete", "the last messages of {n} files end in an unusual way, and may still be complete", "the last message of 1 file ends in an unusual way, and may still be complete"];
    /// The last line has no end.
    OpenLine = "sign_line", ["the last message of 1 file ends in an unusual way, and may still be complete", "the last messages of {n} files end in an unusual way, and may still be complete", "the last message of 1 file ends in an unusual way, and may still be complete"];
    /// The last part has no end.
    OpenParts = "sign_parts", ["the last message of 1 file ends in an unusual way, and may still be complete", "the last messages of {n} files end in an unusual way, and may still be complete", "the last message of 1 file ends in an unusual way, and may still be complete"];
    /// The last message is shorter than it says.
    Short = "sign_short", ["the last message of 1 file ends in an unusual way, and may still be complete", "the last messages of {n} files end in an unusual way, and may still be complete", "the last message of 1 file ends in an unusual way, and may still be complete"];
    /// The last message has no empty line behind it.
    NoEmptyLine = "sign_empty", ["the last message of 1 file ends in an unusual way, and may still be complete", "the last messages of {n} files end in an unusual way, and may still be complete", "the last message of 1 file ends in an unusual way, and may still be complete"];
    /// A line could be the one before another message.
    UnclearEnd = "sign_unclear", ["1 line inside a message could be the start of another message", "{n} lines inside messages could be the start of other messages", "1 line inside a message could be the start of another message"];
    /// A line nearly is.
    NearlyBegins = "sign_nearly", ["1 line looks a little like the start of a message", "{n} lines look a little like the start of a message", "1 line looks a little like the start of a message"];
}

impl ImportLossKind {
    /// The sentence for it, to stand after the folder, the date and the name (DESIGN §3.43). `server` is what the provider is called.
    fn words(self, count: Option<u64>, server: Option<&str>) -> String {
        let (sentence, is_unknown) = match (self.sentences(), count) {
            ([one, ..], Some(1)) | ([one], _) => (*one, false),
            ([_, several, ..], Some(_)) => (*several, false),
            ([.., unknown], None) => (*unknown, self.can_be_counted()),
            ([], _) => ("", false),
        };
        let number = count.map(grouped).unwrap_or_default();
        let words = sentence
            .replace("{n}", &number)
            .replace("{server}", server.unwrap_or("the server"));
        if is_unknown {
            words + ", my-mail can't tell how many"
        } else {
            words
        }
    }

    /// Whether it is about things of which there is a number, although it may not be known.
    const fn can_be_counted(self) -> bool {
        !matches!(
            self,
            Self::DamagedPart | Self::CutFolder | Self::Rest | Self::Something
        )
    }
}

/// 1204 as "1,204".
fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// What the provider of an account is called in a sentence; `None` for "the server".
fn server_name(account: &Account) -> Option<&'static str> {
    match account.kind() {
        AccountKind::Personal | AccountKind::WorkOrSchool => Some("Microsoft"),
        AccountKind::Gmail | AccountKind::GoogleWorkspace => Some("Google"),
        AccountKind::MailServer => match &account.identity {
            Identity::Mailbox(mailbox) => {
                Provider::of_incoming(mailbox.server()).map(Provider::name)
            }
            _ => None,
        },
    }
}

impl From<Why> for ImportLossKind {
    fn from(why: Why) -> Self {
        match why {
            Why::Date => Self::Date,
            Why::End => Self::End,
            Why::Hole => Self::Hole,
            Why::Cut => Self::CutMessage,
            Why::Outlook(kind) => match kind {
                LossKind::Text => Self::Text,
                LossKind::Look => Self::Look,
                LossKind::Details => Self::Details,
                LossKind::People => Self::People,
                LossKind::Address => Self::Address,
                LossKind::File => Self::File,
                LossKind::FileEnd => Self::FileEnd,
                LossKind::Link => Self::LinkedFile,
                LossKind::Message => Self::AttachedMessage,
                LossKind::Meeting => Self::Meeting,
                LossKind::Doubtful => Self::Doubtful,
                _ => Self::Something,
            },
            _ => Self::Something,
        }
    }
}

/// Something that is missing in the message `item`, as it is stored.
pub(super) fn of_message(
    item: i64,
    folder: u32,
    date: Option<Timestamp>,
    kind: ImportLossKind,
    name: Option<String>,
) -> LossToAdd {
    LossToAdd {
        item: Some(item),
        folder: Some(folder),
        date,
        what: kind.code().to_owned(),
        name: name.map(FileText::new),
        count: Some(1),
        size: None,
        is_loss: true,
        about: None,
    }
}

/// Something about an event or a contact, by its title and its date, as it is stored.
pub(super) fn of_thing(
    thing: &ImportThing,
    (title, date): (Option<FileText>, Option<Timestamp>),
    kind: ImportLossKind,
    count: u64,
    name: Option<String>,
) -> LossToAdd {
    LossToAdd {
        item: None,
        folder: None,
        date,
        what: kind.code().to_owned(),
        name: name.map(FileText::new),
        count: Some(count),
        size: None,
        // An older copy says nothing that the newer one lacks.
        is_loss: kind != ImportLossKind::OlderCopy,
        about: Some(LossAbout {
            thing: Some(thing.id),
            shelf: thing.shelf,
            title,
        }),
    }
}

/// What the text of an event or a contact lost: what, how many, and of whom.
pub(super) fn of_item(loss: ItemLoss) -> (ImportLossKind, u64, Option<String>) {
    let (kind, count) = match loss.kind {
        ItemLossKind::End => (ImportLossKind::CutMessage, 1),
        ItemLossKind::Lines(count) => (ImportLossKind::Lines, count),
        ItemLossKind::Organizer => (ImportLossKind::Organizer, 1),
        ItemLossKind::MailReminder(count) => (ImportLossKind::MailReminder, count),
        ItemLossKind::OlderCopy(count) => (ImportLossKind::OlderCopy, count),
        ItemLossKind::Zone => (ImportLossKind::Zone, 1),
        _ => (ImportLossKind::Something, 1),
    };
    (kind, count as u64, loss.name)
}

/// What an event loses on its way into a calendar.
pub(super) fn of_event(loss: EventLoss) -> (ImportLossKind, u64, Option<String>) {
    match loss {
        EventLoss::Zone => (ImportLossKind::Zone, 1, None),
        EventLoss::File(name) => (ImportLossKind::File, 1, name),
        EventLoss::MoreFiles(count) => (ImportLossKind::MoreFiles, count, None),
        EventLoss::Look => (ImportLossKind::Look, 1, None),
        EventLoss::Repeats => (ImportLossKind::Something, 1, None),
        EventLoss::Details => (ImportLossKind::Meeting, 1, None),
    }
}

/// Messages that a folder at the server lacks.
pub(super) fn of_folder(folder: u32, kind: ImportLossKind, count: u64) -> LossToAdd {
    LossToAdd {
        item: None,
        folder: Some(folder),
        date: None,
        what: kind.code().to_owned(),
        name: None,
        count: Some(count),
        size: None,
        is_loss: true,
        about: None,
    }
}

impl From<What> for ImportLossKind {
    fn from(what: What) -> Self {
        match what {
            What::Deleted => Self::DeletedBefore,
            What::Calendar => Self::Calendar,
            What::Contacts => Self::Contacts,
            What::Tasks => Self::Tasks,
            What::Notes => Self::Notes,
            What::Journal => Self::Journal,
            What::Other => Self::OtherItems,
            What::Outlook => Self::OutlookFiles,
            What::Links => Self::Links,
            What::Files => Self::Files,
            What::Aside(Aside::Index) => Self::Index,
            What::Aside(Aside::Settings) => Self::ProgramSettings,
            What::Aside(Aside::SearchCopy) => Self::SearchCopy,
            What::Aside(Aside::Hidden) => Self::Hidden,
            What::Unreadable => Self::Unreadable,
            What::Damaged => Self::DamagedPart,
            What::Cut => Self::CutFolder,
            What::Rest => Self::Rest,
            What::Folders => Self::MoreFolders,
            _ => Self::Something,
        }
    }
}

impl From<Sign> for ImportLossKind {
    fn from(sign: Sign) -> Self {
        match sign {
            Sign::OpenHeader => Self::OpenHeader,
            Sign::OpenLine => Self::OpenLine,
            Sign::OpenParts => Self::OpenParts,
            Sign::Short => Self::Short,
            Sign::NoEmptyLine => Self::NoEmptyLine,
            Sign::UnclearEnd => Self::UnclearEnd,
            Sign::NearlyBegins => Self::NearlyBegins,
            _ => Self::Something,
        }
    }
}

/// Whether something is missing by it. What a program keeps beside the mail is only noticed.
pub(super) const fn is_missing(what: What) -> bool {
    !matches!(what, What::Aside(_))
}

/// What the source as a whole lost, as it is stored.
pub(super) fn of_source(
    left_out: &[LeftOut],
    record: &Record,
    uncounted: Option<u64>,
) -> Vec<LossToAdd> {
    let row = |what: ImportLossKind, count, is_loss| LossToAdd {
        item: None,
        folder: None,
        date: None,
        what: what.code().to_owned(),
        name: None,
        count,
        size: None,
        is_loss,
        about: None,
    };
    let mut rows: Vec<_> = left_out
        .iter()
        .map(|own| LossToAdd {
            folder: own.folder.map(|folder| folder.0),
            name: own
                .name
                .as_ref()
                .map(|name| FileText::new(name.as_str().to_owned())),
            size: own.size,
            ..row(own.what.into(), own.count, is_missing(own.what))
        })
        .collect();
    rows.extend(uncounted.map(|count| row(ImportLossKind::NotCounted, Some(count), true)));
    // The signs name places in a file that mean nothing to anybody: how many there are is enough.
    let mut signs: Vec<(ImportLossKind, u64)> = Vec::new();
    for note in record.notes() {
        let kind = note.sign.into();
        match signs.iter_mut().find(|(own, _)| *own == kind) {
            Some((_, count)) => *count += 1,
            None => signs.push((kind, 1)),
        }
    }
    rows.extend(
        signs
            .into_iter()
            .map(|(kind, count)| row(kind, Some(count), false)),
    );
    rows
}

/// A row of the list of what is missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportLossRow {
    /// Its number: the next page is asked for after the last one.
    pub id: i64,
    /// What.
    pub kind: ImportLossKind,
    /// The folder of the source it is about, or the calendar or address book.
    pub folder: Option<FolderName>,
    /// The date of the message, or when the event begins.
    pub date: Option<Timestamp>,
    /// What the event is called, or the contact.
    pub title: Option<FileText>,
    /// The name of it: a file, a label, a person.
    pub name: Option<FileText>,
    /// How many; `None` when nobody knows.
    pub count: Option<u64>,
    /// Whether it is about one message, event or contact, so that a number says nothing.
    pub is_one: bool,
    /// Whether something is missing; otherwise it was only noticed.
    pub is_loss: bool,
    /// What the provider of the account is called; `None` for one without a name.
    pub server: Option<&'static str>,
}

impl ImportLossRow {
    /// [`text`](Self::text), with the date it had where this computer is.
    #[must_use]
    pub fn text_here(&self) -> String {
        self.text(&TimeZone::system())
    }

    /// "Inbox · 3 March 2014 · text missing", in the days of `zone`.
    #[must_use]
    pub fn text(&self, zone: &TimeZone) -> String {
        let mut parts = Vec::new();
        parts.extend(self.folder.as_ref().map(|name| plain(name.as_str())));
        parts.extend(self.date.and_then(|date| day(date, zone)));
        parts.extend(self.title.as_ref().map(|title| plain(title.as_str())));
        let name = self.name.as_ref().map(|name| plain(name.as_str()));
        let mut words = self.kind.words(self.count, self.server);
        match name {
            Some(name) if self.kind == ImportLossKind::Organizer && !name.is_empty() => {
                words =
                    format!("the file has no address for {name}, so you can't answer this meeting");
            }
            name => parts.extend(name),
        }
        parts.retain(|part| !part.is_empty());
        if self.name.is_none() {
            words = words
                .replace("this attached file", "an attached file")
                .replace("this file", "a file");
        }
        // The name of the program has no capital, wherever it stands.
        if parts.is_empty()
            && !words.starts_with("my-mail")
            && let Some(first) = words.get_mut(..1)
        {
            first.make_ascii_uppercase();
        }
        parts.push(words);
        parts.join(" · ")
    }
}

/// "3 March 2014".
fn day(at: Timestamp, zone: &TimeZone) -> Option<String> {
    let at = jiff::Timestamp::from_millisecond(at.unix_millis()).ok()?;
    let day = zone.to_datetime(at).strftime("%-d %B %Y");
    Some(day.to_string())
}

/// A stranger's name without what would change how the list reads: controls, ends of lines, and marks of direction.
fn plain(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|letter| if letter.is_whitespace() { ' ' } else { letter })
        .filter(|letter| !letter.is_control() && !is_bidi_control(*letter))
        .collect();
    name.trim().to_owned()
}

/// Losses after the one with the number `after`.
pub(super) async fn page(
    store: &Store,
    import: ImportId,
    after: i64,
    limit: u32,
) -> Result<Vec<ImportLossRow>, StoreError> {
    let folders = store.import_folders(import).await?;
    let shelves = store.import_shelves(import).await?;
    let rows = store.import_losses(import, after, limit).await?;
    let imports = store.imports().await?;
    let account = imports
        .iter()
        .find(|own| own.id == import)
        .and_then(|own| own.account);
    let account = match account {
        Some(account) => store.account(account).await?,
        None => None,
    };
    let server = account.as_ref().and_then(server_name);
    let rows = rows.into_iter().map(|row| {
        let loss = row.loss;
        let folder = folders.iter().find(|own| Some(own.folder) == loss.folder);
        let folder = folder.map(|own| own.name.clone());
        let about = loss.about;
        let of_shelf = about.as_ref().and_then(|about| {
            let own = shelves.iter().find(|own| own.shelf == about.shelf);
            own.map(|own| own.name.clone())
        });
        ImportLossRow {
            id: row.id,
            kind: ImportLossKind::from_code(&loss.what),
            folder: folder.or(of_shelf),
            date: loss.date,
            name: loss.name,
            count: loss.count,
            is_one: loss.item.is_some() || about.as_ref().is_some_and(|own| own.thing.is_some()),
            title: about.and_then(|about| about.title),
            is_loss: loss.is_loss,
            server,
        }
    });
    Ok(rows.collect())
}

/// Saves the list at `to`, in place of what is there: the user was asked. It is there whole or not at all.
pub(super) async fn save(
    store: &Store,
    import: ImportId,
    source: &FileText,
    to: &Path,
    zone: &TimeZone,
) -> Result<(), FileProblem> {
    let stored = |error: StoreError| FileProblem::Write(error.to_string());
    let (_, more) = store.import_loss_numbers(import).await.map_err(stored)?;
    let mut text = format!(
        "What is missing from {}, brought in with my-mail\n\n",
        plain(source.as_str())
    );
    let mut noticed = String::new();
    let mut after = 0;
    loop {
        let rows = page(store, import, after, PAGE).await.map_err(stored)?;
        let Some(last) = rows.last() else {
            break;
        };
        after = last.id;
        for row in &rows {
            let part = if row.is_loss { &mut text } else { &mut noticed };
            part.push_str(&row.text(zone));
            part.push('\n');
        }
    }
    if more > 0 {
        text.push_str(&more_missing(more));
        text.push('\n');
    }
    if !noticed.is_empty() {
        text.push_str("\nNot missing, only noticed\n\n");
        text.push_str(&noticed);
    }
    let to = to.to_path_buf();
    let written = tokio::task::spawn_blocking(move || write(&to, &text)).await;
    written
        .unwrap_or_else(|error| Err(io::Error::other(error)))
        .map_err(|error| FileProblem::from_io(&error))
}

/// What stands at the end when the list is full.
fn more_missing(more: u64) -> String {
    if more == 1 {
        "1 more is missing and isn't in this list".to_owned()
    } else {
        format!("{} more are missing and aren't in this list", grouped(more))
    }
}

fn write(to: &Path, text: &str) -> io::Result<()> {
    let folder = to.parent().ok_or(io::ErrorKind::NotFound)?;
    let beside = folder.join(format!(".my-mail-{}.part", uuid::Uuid::new_v4().simple()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    let mut file = private::open(&beside, &mut options, Readers::AsUsual)?;
    let written = file
        .write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .and_then(|()| {
            drop(file);
            std::fs::rename(&beside, to)
        });
    if written.is_err() {
        // Nothing is left of it; that it could not be written is what is told.
        let _ = std::fs::remove_file(&beside);
        return written;
    }
    private::flush_folder(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(kind: ImportLossKind) -> ImportLossRow {
        ImportLossRow {
            id: 1,
            kind,
            folder: Some(FolderName::new("Inbox")),
            date: Some(Timestamp::from_unix_millis(1_393_841_520_000)),
            title: None,
            name: None,
            count: Some(1),
            is_one: true,
            is_loss: true,
            server: None,
        }
    }

    #[test]
    fn a_kind_is_stored_as_a_word_of_its_own() {
        for (index, kind) in ImportLossKind::ALL.iter().enumerate() {
            assert_eq!(ImportLossKind::from_code(kind.code()), *kind);
            assert!((1..=40).contains(&kind.code().len()));
            assert!(matches!(kind.sentences().len(), 1 | 3), "{kind:?}");
            let others = &ImportLossKind::ALL[index + 1..];
            assert!(others.iter().all(|other| other.code() != kind.code()));
        }
        assert_eq!(
            ImportLossKind::from_code("from a newer one"),
            ImportLossKind::Something
        );
        // What the messages say has a kind here.
        for problem in super::super::step::Problem::ALL {
            let kind = ImportLossKind::from_code(problem.code());
            assert_ne!(kind, ImportLossKind::Something, "{problem:?}");
        }
    }

    #[test]
    fn a_row_says_where_when_and_what() {
        let zone = TimeZone::UTC;
        let mut text = row(ImportLossKind::Text);
        assert_eq!(text.text(&zone), "Inbox · 3 March 2014 · text missing");
        text.count = None;
        assert_eq!(text.text(&zone), "Inbox · 3 March 2014 · text missing");
        let mut tasks = ImportLossRow {
            folder: None,
            date: None,
            count: Some(12),
            is_one: false,
            ..row(ImportLossKind::Tasks)
        };
        assert_eq!(tasks.text(&zone), "12 tasks weren't brought in");
        tasks.count = Some(1);
        assert_eq!(tasks.text(&zone), "1 task wasn't brought in");
        tasks.count = None;
        assert_eq!(
            tasks.text(&zone),
            "Tasks weren't brought in, my-mail can't tell how many"
        );
        // A name cannot make a line of its own or turn the others round.
        tasks.name = Some(FileText::new("a\n\u{202e}b\u{7}".to_owned()));
        tasks.count = Some(1);
        assert_eq!(tasks.text(&zone), "a b · 1 task wasn't brought in");
    }

    #[test]
    #[allow(clippy::too_many_lines, reason = "one sentence after the other")]
    fn a_sentence_fits_what_is_known() {
        use ImportLossKind as Is;
        let text = |kind, count, name: Option<&str>, server| {
            let row = ImportLossRow {
                folder: None,
                date: None,
                count,
                name: name.map(|name| FileText::new(name.to_owned())),
                server,
                ..row(kind)
            };
            row.text(&TimeZone::UTC)
        };
        for (kind, count, name, server, expected) in [
            (
                Is::Files,
                Some(1),
                Some("a.pdf"),
                None,
                "a.pdf · this file isn't mail",
            ),
            (Is::Files, Some(1), None, None, "A file isn't mail"),
            (Is::Files, Some(1204), None, None, "1,204 files aren't mail"),
            (Is::File, Some(1), None, None, "An attached file is missing"),
            (
                Is::MoreFiles,
                Some(1),
                None,
                None,
                "1 more attached file is missing",
            ),
            (
                Is::MoreFiles,
                Some(1204),
                None,
                None,
                "1,204 more attached files are missing",
            ),
            (
                Is::FileEnd,
                Some(1),
                Some("b"),
                None,
                "b · the end of this attached file is missing",
            ),
            (
                Is::Fewer,
                Some(9),
                None,
                Some("Google"),
                "Google shows 9 messages fewer than were sent",
            ),
            (
                Is::Fewer,
                Some(1),
                None,
                None,
                "The server shows 1 message fewer than was sent",
            ),
            (
                Is::Refused,
                None,
                Some("c"),
                None,
                "c · the server didn't accept it",
            ),
            (
                Is::NotCounted,
                Some(2),
                None,
                None,
                "my-mail can't say what became of 2 messages",
            ),
            (Is::Rest, None, None, None, "The rest couldn't be read"),
            (
                Is::DamagedPart,
                None,
                None,
                None,
                "Damaged here, there may have been more messages",
            ),
            (
                Is::DamagedPart,
                Some(3),
                None,
                None,
                "Damaged in 3 places, there may have been more messages",
            ),
            (
                Is::Unreadable,
                None,
                None,
                None,
                "Some files couldn't be opened, my-mail can't tell how many",
            ),
        ] {
            assert_eq!(text(kind, count, name, server), expected);
        }
        assert_eq!(grouped(1_234_567), "1,234,567");
        assert_eq!(more_missing(1), "1 more is missing and isn't in this list");
        assert_eq!(
            more_missing(1204),
            "1,204 more are missing and aren't in this list"
        );
    }
}
