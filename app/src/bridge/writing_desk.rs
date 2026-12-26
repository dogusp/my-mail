//! The mails being written (ARCHITECTURE §9.7, §9.12): what the core said of each, what the user did
//! that the core has not answered yet, and where each is shown: in a window of its own, or in the
//! reading pane above the message it answers.
//!
//! Every object of a draft (`Draft`, `Recipients`, `DraftFiles`, `Suggestions`) and the list of the
//! windows (`Compose`) read this one value, so they never disagree. It is plain Rust, tested without
//! Qt; the objects all live on Qt's thread and share the one of that thread ([`with`]).
//!
//! Two rules keep what is written. The texts are the editors' and are handed over before anything
//! depends on them: a mail that is about to leave the screen is asked for them first ([`Effect::Settle`]),
//! and what depends on them comes after ([`Effect::Then`]). And what the user changed here counts at
//! once: what the core says of an older state does not undo it ([`Echo`]).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use my_mail_compose::PictureSource;
use my_mail_core::writing::{
    AnswerKind, Closed, ComposeId, Content, DraftId, DraftKind, DraftState, Field, FileRow,
    HiddenIn, MailProtection, MailTask, Missing, Notice, OutboxTask, Question, RecipientEntry,
    RecipientGroup, RecipientList, SaveState, SendBlocker, ShownSignature, SignatureId, Signatures,
    Start, TypedPassphrase, WritingCommand, WritingEvent, WritingProtection, picture_name,
    split_recipients,
};
use my_mail_core::{
    AccountId, AppEvent, Chosen, Command, Event, FileChoice, MailLink, MessageId, ParentWindow,
    Problem, ProblemReason, ReadingTarget, Recipient, SafeFileName, SignInAttempt, Subject,
    Timestamp, contacts::ContactGroupId,
};

use super::chip_people_view::{ChipPeopleView, Command as ChipCommand, menu_of};
use super::contacts_text::MenuLine;
use super::draft_notes_view::{Changed, Notes};
use super::draft_protection_view::{self as protecting, Act, Around, Mark, Unlocking};
use super::echo::Echo;
use super::mail_data::{MailData, provider};
use super::part_missing;
use super::paste;
use super::reading_text::{clean, reason};
use super::when::Calendar;
use super::whom_view::{Act as SearchAct, Line, Picked, Search};
use super::writing_text::{self as words, HiddenBar, Saved, Stop};

/// Requests to the file chooser are numbered from here: the answers go to every object that asks for
/// files (`Reading` counts from 1).
const FIRST_REQUEST: u64 = 1 << 32;

/// One of the three texts of a mail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    Body,
    Signature,
    Quote,
}

impl Part {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Body => "body",
            Self::Signature => "signature",
            Self::Quote => "quote",
        }
    }

    pub(crate) fn of(name: &str) -> Option<Self> {
        [Self::Body, Self::Signature, Self::Quote]
            .into_iter()
            .find(|part| part.name() == name)
    }
}

/// Where a mail is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Place {
    Window,
    /// Above what is read, while that is read.
    Inline(ReadingTarget),
    /// Above the message that has a window of its own, while it has (DESIGN §3.26).
    Over(MessageId),
}

/// A text of an editor.
#[derive(Debug, Clone, Default)]
struct Text {
    html: String,
    /// It is as Qt wrote it, not as `my-mail-compose` does.
    raw: bool,
    /// The user changed it since it was given to the editor.
    edited: bool,
}

impl Text {
    fn given(html: &str) -> Self {
        Self {
            html: html.to_owned(),
            ..Self::default()
        }
    }

    /// What an editor starts with.
    fn for_editor(&self) -> String {
        if !self.raw {
            return self.html.clone();
        }
        // Longer than a message can be, it stays as our own editor wrote it: made of what went
        // through `my-mail-compose` when it came in, and better than losing it.
        paste::editor_html(&self.html).unwrap_or_else(|| self.html.clone())
    }
}

/// A picture of a mail.
#[derive(Clone)]
struct OwnPicture {
    content_id: String,
    /// What the texts call it.
    name: String,
    bytes: Arc<[u8]>,
}

#[allow(clippy::struct_excessive_bools)] // each is asked on its own
struct Mail {
    id: ComposeId,
    /// Its number once something of it is kept.
    draft: Option<DraftId>,
    kind: DraftKind,
    place: Place,
    texts: [Text; 3],
    /// The user changed something of it.
    used: bool,
    /// The texts changed since the core got them, or it asked for them.
    owed: bool,
    /// Send, Close or Discard was asked for, and the core has not answered.
    going: Option<Going>,
    /// The fields with somebody half typed.
    half: [bool; 3],
    /// The files that are being copied.
    copying: Vec<SafeFileName>,
    subject: Echo<String>,
    /// The subject as it is typed: the core keeps it without what no subject has.
    typed_subject: String,
    lists: [Echo<RecipientList>; 3],
    shown_fields: [bool; 3],
    account: AccountId,
    signature: ShownSignature,
    /// The signature that was changed in this mail.
    changed_from: Option<SignatureId>,
    has_quote: bool,
    quote_shown: bool,
    quote_from: String,
    quote_at: Option<my_mail_core::Timestamp>,
    /// Of which texts a part is missing.
    missing: Missing,
    /// Of what was pasted into the text or the quote only the words came. The original is where it was copied: it is told as long
    /// as the mail is open.
    pasted_in_part: [bool; 2],
    files: Vec<FileRow>,
    save: SaveState,
    /// Its server takes no letters outside ASCII before the `@`.
    is_ascii_only: bool,
    protection: WritingProtection,
    /// How it is to go out, as the user left the switch.
    wish: Echo<MailProtection>,
    /// Our own key is being opened for it.
    unlocking: Unlocking,
    attempts: u32,
    audience: Option<usize>,
    /// Who is answered, for "Reply only to Priya".
    sender: Option<Recipient>,
    audience_seen: bool,
    stop: Option<Stop>,
    question: Option<Question>,
    /// Send was stopped because of people in the Bcc of a file.
    hidden_stopped: bool,
    /// Who they are, once the user asked.
    hidden_people: Vec<HiddenIn>,
    mention: String,
    lost: Option<String>,
    pictures: Vec<OwnPicture>,
    asked_for: Option<(Field, String)>,
    search: Search,
    /// The panel with the people of a group's chip, while it is open.
    chip_people: Option<ChipPeopleView>,
}

/// What was asked for that ends the writing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Going {
    Sent,
    Closed,
    Discarded,
}

fn at(field: Field) -> usize {
    match field {
        Field::To => 0,
        Field::Cc => 1,
        Field::Bcc => 2,
    }
}

impl Mail {
    fn new(content: Content, state: &DraftState, place: Place) -> Self {
        let lists = [&state.to, &state.cc, &state.bcc];
        Self {
            id: state.compose,
            draft: state.draft,
            kind: state.kind,
            place,
            texts: [
                Text::given(&content.body),
                Text::given(&content.signature),
                Text::given(&content.quote),
            ],
            used: false,
            owed: false,
            going: None,
            half: [false; 3],
            copying: state.copying.clone(),
            subject: Echo::new(state.subject.clone()),
            typed_subject: state.subject.clone(),
            lists: lists.map(|list| Echo::new(list.clone())),
            shown_fields: lists.map(|list| !list.is_empty()),
            account: state.account,
            signature: state.signature,
            changed_from: None,
            has_quote: state.has_quote,
            quote_shown: false,
            quote_from: content.quote_from,
            quote_at: content.quote_at,
            missing: content.missing,
            pasted_in_part: [false; 2],
            files: state.files.clone(),
            save: state.save.clone(),
            is_ascii_only: state.is_ascii_only,
            protection: state.protection.clone(),
            wish: Echo::new(state.protection.wanted),
            unlocking: Unlocking::Nothing,
            attempts: 0,
            audience: state.audience,
            sender: state.to.recipients().next().cloned(),
            audience_seen: false,
            stop: None,
            question: None,
            hidden_stopped: false,
            hidden_people: Vec::new(),
            mention: String::new(),
            lost: None,
            pictures: Vec::new(),
            asked_for: None,
            search: Search::default(),
            chip_people: None,
        }
    }

    fn hear(&mut self, state: &DraftState) {
        self.kind = state.kind;
        self.draft = state.draft;
        if self.subject.hear(&state.subject) {
            self.typed_subject.clone_from(&state.subject);
        }
        for (own, told) in self
            .lists
            .iter_mut()
            .zip([&state.to, &state.cc, &state.bcc])
        {
            own.hear(told);
        }
        for (shown, list) in self.shown_fields.iter_mut().zip(&self.lists) {
            *shown |= !list.shown.is_empty();
        }
        self.account = state.account;
        if state.signature == ShownSignature::Changed
            && let ShownSignature::Kept(id) = self.signature
        {
            self.changed_from = Some(id);
        }
        self.signature = state.signature;
        self.has_quote = state.has_quote;
        self.files.clone_from(&state.files);
        self.hidden_stopped &= !words::asked_about(&self.files).0.is_empty();
        self.copying.clone_from(&state.copying);
        self.save = state.save.clone();
        self.wish.hear(&state.protection.wanted);
        if self.protection.bar != state.protection.bar {
            // What was wrong with the last passphrase isn't said of something else.
            self.unlocking = Unlocking::Nothing;
        }
        self.protection.clone_from(&state.protection);
        self.is_ascii_only = state.is_ascii_only;
        if matches!(self.save, SaveState::Error(_) | SaveState::TooLong) {
            // It is not over in a moment, and the core hears what is typed meanwhile.
            self.going = None;
        }
        self.audience = state.audience;
    }

    /// The next text is the last one: the mail goes in a moment, and what was typed from here on would be
    /// lost.
    fn is_held(&self) -> bool {
        match self.going {
            None => false,
            Some(Going::Discarded) => true,
            Some(Going::Sent | Going::Closed) => self.copying.is_empty(),
        }
    }

    /// The first person to whom its server can't send, where that is known, and the field and the place of their chip.
    fn out_of_reach(&self) -> Option<(Field, usize, &Recipient)> {
        let fields = [Field::To, Field::Cc, Field::Bcc].into_iter();
        fields.filter(|_| self.is_ascii_only).find_map(|field| {
            let (index, who) = self.lists[at(field)].shown.international()?;
            Some((field, index, who))
        })
    }

    /// What stopped the sending may be put right now.
    fn changed(&mut self) {
        self.used = true;
        if !matches!(self.stop, Some(Stop::File(..))) {
            self.stop = None;
        }
    }
}

/// Something for the objects of one draft.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Signal {
    /// This text is to be read again.
    Replaced(Part),
    /// The texts are wanted.
    Wanted,
    /// The words that speak of a file.
    Mention(String),
    /// The bar about encryption has to be answered first: it gets the keyboard.
    Bar,
    /// The same for the one above the text, about an address its server doesn't take.
    Address,
    /// The same for the one about people in the Bcc of a file.
    Hidden,
    /// Who they are is there to be shown.
    HiddenPeople,
    /// A picture of the texts, by name; it is put at the cursor or not.
    Picture(String, Arc<[u8]>, bool),
}

/// What another part of the window does for a mail: it finds or compares a key.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Help {
    /// Whose.
    pub(crate) person: Recipient,
    /// What the key is called that the bar is about, when it is about one.
    pub(crate) key: Option<String>,
}

impl std::fmt::Debug for Help {
    /// Without either.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Help")
    }
}

/// A toast about writing.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // the properties of the toast
pub(crate) struct Told {
    pub(crate) text: String,
    /// What screen readers hear in its place.
    pub(crate) spoken: String,
    pub(crate) kind: &'static str,
    /// Its button.
    pub(crate) offer: Option<(&'static str, Offered)>,
    pub(crate) error: bool,
    /// The button is an undo.
    pub(crate) undo: bool,
    /// It stays until it is taken away.
    pub(crate) held: bool,
    /// The message it follows from second to second.
    pub(crate) follows: Option<DraftId>,
    /// It comes by itself, about this message, and nobody may miss it: it waits for a toast whose Undo would go with it, and comes back when
    /// another takes its place.
    pub(crate) in_turn: Option<DraftId>,
    /// It is the first about that.
    pub(crate) starts: bool,
    /// It is the last about that.
    pub(crate) ends: bool,
}

/// What the button of such a toast does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Offered {
    Write(WritingCommand),
    /// All of these: an undo of several things.
    All(Vec<Command>),
    /// Shows this message in the outbox.
    Outbox(DraftId),
}

/// Drafts that are thrown away from the list: one toast tells of all of them, with one Undo.
#[derive(Default)]
struct Thrown {
    /// The core has not answered about these.
    waiting: Vec<DraftId>,
    gone: Vec<DraftId>,
    /// How many are gone that cannot come back: they could not be written down before.
    lost: usize,
    /// Why the last one that could not be was not.
    failed: Option<ProblemReason>,
    /// Messages are deleted with them, and the core has not said so yet.
    messages: bool,
    /// What it said: the words, and what undoes it.
    told: Option<(String, Option<Command>)>,
}

/// What the objects do after a call.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Effect {
    Send(Command),
    /// The mail is about to leave the screen: its view hands over everything first.
    Settle(ComposeId),
    /// After that, this.
    Then(Later, ComposeId),
    Signal(ComposeId, Signal),
    /// Its window, or its place in the reading pane, gets the keyboard.
    Raise(ComposeId),
    Tell(Told),
    /// This message is not being sent any more; its toast goes.
    SendingOver(DraftId),
    /// Asks in the browser whether the directory of this account's organisation may be searched.
    Allow(SignInAttempt, AccountId),
    /// The contacts are shown, with this group.
    Group(ContactGroupId),
    /// Nothing is written in the reading pane any more, as the main window asked before it closes.
    Left,
}

/// What waits until a mail was settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Later {
    /// It left the screen: one in which nothing was written is closed.
    Left,
    Close,
}

/// The properties of `Draft`.
#[derive(Debug, Clone, Default, PartialEq)]
#[allow(clippy::struct_excessive_bools)] // one flag per property
pub(crate) struct Face {
    pub(crate) kind: &'static str,
    pub(crate) subject: String,
    pub(crate) account_names: Vec<String>,
    pub(crate) account_addresses: Vec<String>,
    pub(crate) account: i32,
    pub(crate) signature_names: Vec<String>,
    pub(crate) signature: i32,
    pub(crate) cc_shown: bool,
    pub(crate) bcc_shown: bool,
    pub(crate) has_signature: bool,
    pub(crate) has_quote: bool,
    pub(crate) quote_shown: bool,
    pub(crate) quote_intro: String,
    /// What stands above the text when a part of it is missing, and above the quote or beside the folded one.
    pub(crate) text_missing: &'static str,
    pub(crate) quote_missing: &'static str,
    /// The mail goes in a moment: its fields take nothing more.
    pub(crate) held: bool,
    pub(crate) save_state: &'static str,
    pub(crate) save_text: String,
    pub(crate) save_short: String,
    pub(crate) problem_field: &'static str,
    pub(crate) problem_text: String,
    pub(crate) ask_kind: &'static str,
    pub(crate) ask_text: String,
    pub(crate) ask_action: String,
    pub(crate) close_question: String,
    pub(crate) hidden_bar: HiddenBar,
    pub(crate) hidden_people: HiddenNames,
}

/// Who is in the Bcc of the files that are asked about: a heading for each file, and its people with their addresses.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct HiddenNames(pub(crate) Vec<(String, Vec<(String, String)>)>);

/// What the bar about them can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HiddenAct {
    Take,
    Leave,
    Remove,
    Show,
}

impl HiddenAct {
    pub(crate) fn of(name: &str) -> Option<Self> {
        match name {
            "take" => Some(Self::Take),
            "leave" => Some(Self::Leave),
            "remove" => Some(Self::Remove),
            "show" => Some(Self::Show),
            _ => None,
        }
    }
}

/// A mail that is being opened.
struct Coming {
    /// What is taken back or brought back.
    draft: Option<DraftId>,
    /// `None` when it is not wanted any more.
    place: Option<Place>,
    failed: &'static str,
}

/// Everything being written.
#[derive(Default)]
pub(crate) struct Desk {
    data: MailData,
    signatures: Signatures,
    /// The number of the last opening.
    last: u64,
    coming: HashMap<ComposeId, Coming>,
    /// What the buttons of toasts open, one for each draft: it may never be asked for.
    offered: HashMap<DraftId, (ComposeId, Coming)>,
    /// The texts of a mail whose state is not here yet.
    arriving: HashMap<ComposeId, Content>,
    mails: Vec<Mail>,
    /// What is read, where an answer can be written above it.
    reading: Option<ReadingTarget>,
    /// The messages with a window of their own.
    message_windows: Vec<MessageId>,
    /// Where the answers were written that are sent or put away now, for bringing them back there.
    homes: HashMap<DraftId, Place>,
    /// The messages whose sending the toast has told of.
    followed: HashSet<DraftId>,
    /// The main window closes, and waits for the answers in the reading pane.
    leaving: bool,
    /// Messages deleted from the outbox, of which some may turn out to be sent.
    deleted: HashSet<DraftId>,
    requests: u64,
    /// What is said over the texts.
    notes: HashMap<ComposeId, Notes>,
    choosing: HashMap<u64, (ComposeId, bool)>,
    thrown: Option<Thrown>,
    effects: Vec<Effect>,
}

thread_local! {
    static DESK: RefCell<Desk> = RefCell::new(Desk::default());
}

/// Reads or changes the desk. `f` must not call back into the bridge.
pub(crate) fn with<R>(f: impl FnOnce(&mut Desk) -> R) -> R {
    DESK.with(|desk| f(&mut desk.borrow_mut()))
}

/// Where a draft is after its window closed.
const fn kept(online: bool) -> &'static str {
    if online {
        "Draft kept in Drafts"
    } else {
        "Draft kept on this computer"
    }
}

fn command(command: WritingCommand) -> Effect {
    Effect::Send(Command::Writing(command))
}

impl Desk {
    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    fn send(&mut self, what: WritingCommand) {
        self.effects.push(command(what));
    }

    fn next(&mut self) -> ComposeId {
        self.last += 1;
        ComposeId(self.last)
    }

    fn mail(&self, id: ComposeId) -> Option<&Mail> {
        self.mails.iter().find(|mail| mail.id == id)
    }

    fn mail_mut(&mut self, id: ComposeId) -> Option<&mut Mail> {
        self.mails.iter_mut().find(|mail| mail.id == id)
    }

    // ----- Where the mails are -----

    /// The mails with a window of their own, in the order they were opened.
    pub(crate) fn windows(&self) -> Vec<ComposeId> {
        self.mails
            .iter()
            .filter(|mail| mail.place == Place::Window)
            .map(|mail| mail.id)
            .collect()
    }

    /// The answer shown above what is read.
    pub(crate) fn inline(&self) -> Option<ComposeId> {
        self.at(&Place::Inline(self.reading.clone()?))
    }

    /// The answer shown in the window of a message.
    pub(crate) fn over(&self, message: MessageId) -> Option<ComposeId> {
        self.at(&Place::Over(message))
    }

    fn at(&self, place: &Place) -> Option<ComposeId> {
        self.mails
            .iter()
            .find(|mail| mail.place == *place)
            .map(|mail| mail.id)
    }

    /// Whether what is written in this place is on screen.
    fn on_screen(&self, place: &Place) -> bool {
        match place {
            Place::Window => true,
            Place::Inline(target) => self.reading.as_ref() == Some(target),
            Place::Over(message) => self.message_windows.contains(message),
        }
    }

    /// These messages have a window of their own now.
    pub(crate) fn message_windows(&mut self, messages: Vec<MessageId>) {
        let gone: Vec<Place> = std::mem::replace(&mut self.message_windows, messages)
            .into_iter()
            .filter(|message| !self.message_windows.contains(message))
            .map(Place::Over)
            .collect();
        for place in gone {
            self.leaves(&place);
        }
    }

    /// What this place is above goes from the screen, and what is written there with it.
    fn leaves(&mut self, place: &Place) {
        if let Some(id) = self.at(place) {
            self.effects.push(Effect::Settle(id));
            self.effects.push(Effect::Then(Later::Left, id));
        }
        // An answer that is still being opened was meant for there.
        let mut unwanted = Vec::new();
        for (id, coming) in &mut self.coming {
            if coming.place.as_ref() == Some(place) {
                coming.place = None;
                unwanted.push(*id);
            }
        }
        for compose in unwanted {
            self.send(WritingCommand::Close {
                compose,
                lose: false,
            });
        }
    }

    /// Something else is read, or nothing.
    pub(crate) fn read(&mut self, target: Option<ReadingTarget>) {
        if self.reading == target {
            return;
        }
        if let Some(before) = std::mem::replace(&mut self.reading, target) {
            self.leaves(&Place::Inline(before));
        }
    }

    /// Does what had to wait for the texts.
    pub(crate) fn then(&mut self, later: Later, id: ComposeId) {
        let Some(mail) = self.mail(id) else {
            return;
        };
        let close = match later {
            Later::Left => !self.on_screen(&mail.place) && !mail.used,
            Later::Close => true,
        };
        if close {
            self.send(WritingCommand::Close {
                compose: id,
                lose: false,
            });
        }
    }

    /// The main window is to close: true when nothing is written in it. Otherwise that is kept and
    /// closed first, and [`Effect::Left`] says when it is.
    pub(crate) fn leave(&mut self) -> bool {
        let inline: Vec<ComposeId> = self
            .mails
            .iter()
            .filter(|mail| matches!(mail.place, Place::Inline(_)))
            .map(|mail| mail.id)
            .collect();
        for coming in self.coming.values_mut() {
            if matches!(coming.place, Some(Place::Inline(_))) {
                coming.place = None;
            }
        }
        if inline.is_empty() {
            return true;
        }
        self.leaving = true;
        for id in inline {
            self.effects.push(Effect::Settle(id));
            self.effects.push(Effect::Then(Later::Close, id));
        }
        false
    }

    fn left(&mut self) {
        let inline = |mail: &Mail| matches!(mail.place, Place::Inline(_));
        if self.leaving && !self.mails.iter().any(inline) {
            self.leaving = false;
            self.effects.push(Effect::Left);
        }
    }

    /// Gives a mail a window of its own.
    pub(crate) fn pop_out(&mut self, id: ComposeId) {
        if let Some(mail) = self.mail_mut(id) {
            mail.place = Place::Window;
            mail.used = true;
        }
    }

    // ----- Opening -----

    fn open(&mut self, start: Start, place: Place, failed: &'static str) {
        let compose = self.next();
        self.coming.insert(
            compose,
            Coming {
                draft: None,
                place: Some(place),
                failed,
            },
        );
        self.send(WritingCommand::Open { compose, start });
    }

    /// A new mail to the people of a meeting, from the account it is in; to those of an address book from the first one.
    pub(crate) fn write_to_people(
        &mut self,
        account: impl Into<Option<AccountId>>,
        to: Vec<Recipient>,
        subject: &Subject,
    ) {
        self.open(
            Start::Filled {
                account: account.into(),
                to,
                cc: Vec::new(),
                bcc: Vec::new(),
                subject: subject.as_str().to_owned(),
                text: String::new(),
            },
            Place::Window,
            "Couldn't start a new mail.",
        );
    }

    /// A new mail to one person, with its subject and what it begins with.
    pub(crate) fn write_to_one(
        &mut self,
        account: AccountId,
        to: Option<Recipient>,
        subject: String,
        text: String,
    ) {
        self.open(
            Start::Filled {
                account: Some(account),
                to: to.into_iter().collect(),
                cc: Vec::new(),
                bcc: Vec::new(),
                subject,
                text,
            },
            Place::Window,
            "Couldn't start a new mail.",
        );
    }

    /// What a mail link asks for.
    pub(crate) fn write_to(&mut self, link: MailLink) {
        let compose = ComposeId(self.last + 1);
        self.open(
            Start::Filled {
                account: None,
                to: link.to,
                cc: link.cc,
                bcc: link.bcc,
                subject: link.subject,
                text: link.body,
            },
            Place::Window,
            "Couldn't start a new mail.",
        );
        if link.wanted_file {
            self.notes.entry(compose).or_default().link = true;
        }
    }

    /// Opens drafts again that were open when my-mail stopped, at `at`.
    pub(crate) fn open_again(&mut self, drafts: Vec<DraftId>, at: Timestamp) {
        for draft in drafts {
            let compose = ComposeId(self.last + 1);
            self.open(
                Start::Draft(draft),
                Place::Window,
                "Couldn't open the draft.",
            );
            self.notes.entry(compose).or_default().recovered = Some(at);
        }
    }

    /// Opens what another device made of a mail. The user looks at both, and closes the one he does not
    /// want: nothing asks any more.
    pub(crate) fn show_other_version(&mut self, id: ComposeId) {
        let draft = self.mail(id).and_then(|mail| mail.draft);
        if let Some(draft) = draft.filter(|_| self.notes(id).other.is_some()) {
            self.change_notes(id, |notes| notes.other = None);
            self.open(
                Start::OtherVersion(draft),
                Place::Window,
                "Couldn't open the other version.",
            );
        }
    }

    /// Keeps a mail as it is here and deletes what another device made of it.
    pub(crate) fn keep_this_version(&mut self, id: ComposeId) {
        let draft = self.mail(id).and_then(|mail| mail.draft);
        if let Some(draft) = draft.filter(|_| self.notes(id).other.is_some()) {
            self.change_notes(id, |notes| notes.other = None);
            self.send(WritingCommand::DropOtherVersion { draft });
        }
    }

    /// What is said over the text of a mail.
    pub(crate) fn notes(&self, id: ComposeId) -> Notes {
        self.notes.get(&id).cloned().unwrap_or_default()
    }

    pub(crate) fn change_notes(&mut self, id: ComposeId, change: impl FnOnce(&mut Notes)) {
        if let Some(notes) = self.notes.get_mut(&id) {
            change(notes);
        }
    }

    /// The drafts on screen that something is kept of.
    pub(crate) fn drafts(&self) -> Vec<DraftId> {
        self.mails.iter().filter_map(|mail| mail.draft).collect()
    }

    /// New mail, from this account or from the first one.
    pub(crate) fn write(&mut self, account: Option<AccountId>) {
        self.open(
            Start::New { account },
            Place::Window,
            "Couldn't start a new mail.",
        );
    }

    /// Answers or forwards what is read, in the window of a message (`window`) or in the reading pane.
    /// An answer is written above it, one at a time.
    pub(crate) fn answer(
        &mut self,
        message: MessageId,
        kind: AnswerKind,
        window: Option<MessageId>,
    ) {
        let start = Start::Answer { message, kind };
        if kind == AnswerKind::Forward {
            return self.open(start, Place::Window, "Couldn't forward this message.");
        }
        let failed = "Couldn't start the reply.";
        let read = || self.reading.clone().map(Place::Inline);
        let place = window.map(Place::Over).or_else(read);
        let Some(place) = place.filter(|place| self.on_screen(place)) else {
            return self.open(start, Place::Window, failed);
        };
        // The key pressed twice.
        if self
            .coming
            .values()
            .any(|coming| coming.place.as_ref() == Some(&place))
        {
            return;
        }
        if let Some(open) = self.at(&place).and_then(|id| self.mail(id)) {
            let wanted = match kind {
                AnswerKind::ReplyAll => DraftKind::ReplyAll,
                _ => DraftKind::Reply,
            };
            let (id, used) = (open.id, open.used);
            if open.kind == wanted {
                self.effects.push(Effect::Raise(id));
                return;
            }
            if used {
                return self.open(start, Place::Window, failed);
            }
            self.send(WritingCommand::Close {
                compose: id,
                lose: false,
            });
        }
        self.open(start, place, failed);
    }

    /// Goes on writing a message in Drafts.
    pub(crate) fn go_on(&mut self, message: MessageId) {
        self.open(
            Start::Message(message),
            Place::Window,
            "Couldn't open the draft.",
        );
    }

    /// Goes on writing a draft that only this computer has.
    pub(crate) fn go_on_here(&mut self, draft: DraftId) {
        self.open(
            Start::Draft(draft),
            Place::Window,
            "Couldn't open the draft.",
        );
    }

    /// Throws drafts away from the list. With `messages`, messages of the server are deleted by the same
    /// key press: one toast says both, for a second one would take the first one's Undo away.
    pub(crate) fn throw_away(&mut self, drafts: Vec<DraftId>, messages: bool) {
        let mut thrown = self.thrown.take().unwrap_or_default();
        thrown.messages |= messages;
        for draft in drafts {
            if thrown.waiting.contains(&draft) {
                continue;
            }
            thrown.waiting.push(draft);
            let open = self.mails.iter().find(|mail| mail.draft == Some(draft));
            if let Some(id) = open.map(|mail| mail.id) {
                self.goes(id, Going::Discarded);
            }
            self.send(WritingCommand::DiscardDraft { draft });
        }
        self.thrown = Some(thrown);
    }

    /// Messages were deleted, or could not be (`None`). True when the toast about the drafts that go with
    /// them says it.
    pub(crate) fn messages_deleted(&mut self, told: Option<(String, Option<Command>)>) -> bool {
        let Some(thrown) = self.thrown.as_mut().filter(|thrown| thrown.messages) else {
            return false;
        };
        thrown.messages = false;
        let says = told.is_some();
        thrown.told = told;
        self.tell_thrown();
        says
    }

    /// The core answered about a draft that was thrown away, with why when it is still there; false when it was
    /// not from the list.
    fn answered(&mut self, draft: DraftId, failed: Option<ProblemReason>) -> bool {
        let Some(thrown) = self.thrown_waits_for(draft) else {
            return false;
        };
        match failed {
            None => thrown.gone.push(draft),
            why => thrown.failed = why,
        }
        self.tell_thrown();
        true
    }

    /// The window of a draft that was thrown away from the list says itself what became of it.
    fn told_by_window(&mut self, draft: Option<DraftId>) {
        if draft.is_some_and(|draft| self.thrown_waits_for(draft).is_some()) {
            self.tell_thrown();
        }
    }

    /// It was thrown away and could not be written down before, so nothing brings it back. True when the toast
    /// about those from the list says it.
    fn lost(&mut self, draft: Option<DraftId>) -> bool {
        let Some(thrown) = draft.and_then(|draft| self.thrown_waits_for(draft)) else {
            return false;
        };
        thrown.lost += 1;
        self.tell_thrown();
        true
    }

    /// Those thrown away from the list, when this is one the core had not answered about; now it has.
    fn thrown_waits_for(&mut self, draft: DraftId) -> Option<&mut Thrown> {
        let thrown = self.thrown.as_mut()?;
        let at = thrown.waiting.iter().position(|one| *one == draft)?;
        thrown.waiting.remove(at);
        Some(thrown)
    }

    /// Tells what became of them, once all of it is known.
    fn tell_thrown(&mut self) {
        let is_known = |thrown: &mut Thrown| thrown.waiting.is_empty() && !thrown.messages;
        let Some(thrown) = self.thrown.take_if(is_known) else {
            return;
        };
        let mut undo: Vec<Command> = Vec::new();
        let mut said = Vec::new();
        let deletes = thrown.told.is_some();
        if let Some((text, command)) = thrown.told {
            said.push(text);
            undo.extend(command);
        }
        match thrown.gone.len() + thrown.lost {
            0 => {}
            1 if deletes => said.push("1 draft discarded".to_owned()),
            1 => said.push("Draft discarded".to_owned()),
            drafts => said.push(format!("{drafts} drafts discarded")),
        }
        if let Some(why) = thrown.failed {
            said.push(words::not_discarded(
                why,
                thrown.gone.len() + thrown.lost > 0,
                self.data.server_name(None),
            ));
        }
        if said.is_empty() {
            return;
        }
        undo.extend(thrown.gone.into_iter().map(|draft| {
            Command::Writing(WritingCommand::UndoDiscard {
                draft,
                compose: None,
            })
        }));
        let undoes = !undo.is_empty();
        self.effects.push(Effect::Tell(Told {
            offer: undoes.then_some(("Undo", Offered::All(undo))),
            undo: undoes,
            error: thrown.failed.is_some(),
            ..Told::new(said.join(" · "))
        }));
    }

    /// A number for opening a draft again, where it was written before, should the user want it.
    fn again(&mut self, draft: DraftId, failed: &'static str) -> ComposeId {
        if let Some((compose, _)) = self.offered.get(&draft) {
            return *compose;
        }
        let compose = self.next();
        let place = self.homes.get(&draft).cloned().unwrap_or(Place::Window);
        let coming = Coming {
            draft: Some(draft),
            place: Some(place),
            failed,
        };
        self.offered.insert(draft, (compose, coming));
        compose
    }

    /// What was known of a mail before it opened.
    fn came(&mut self, compose: ComposeId) -> Option<Coming> {
        if let Some(coming) = self.coming.remove(&compose) {
            return Some(coming);
        }
        let (draft, _) = self.offered.iter().find(|(_, (id, _))| *id == compose)?;
        let draft = *draft;
        self.offered.remove(&draft).map(|(_, coming)| coming)
    }

    /// Takes a message out of the outbox to be edited.
    pub(crate) fn take_back(&mut self, draft: DraftId) {
        let compose = self.next();
        self.coming.insert(
            compose,
            Coming {
                draft: Some(draft),
                place: Some(Place::Window),
                failed: "Couldn't open the message.",
            },
        );
        self.send(WritingCommand::TakeBack { draft, compose });
        self.effects.push(Effect::SendingOver(draft));
    }

    /// Deletes a message of the outbox. The core answers whether it is, and only then the toast says it.
    pub(crate) fn delete_unsent(&mut self, draft: DraftId) {
        self.send(WritingCommand::DeleteUnsent { draft });
        self.effects.push(Effect::SendingOver(draft));
    }

    /// The core answered about a message of the outbox, or a draft that is in no window. What was done shows by
    /// itself, but for a deletion, which can be undone.
    fn task_answered(&mut self, draft: DraftId, to: OutboxTask, result: &Result<(), Problem>) {
        match (to, result) {
            (OutboxTask::DeleteUnsent, Ok(())) => self.unsent_deleted(draft),
            (OutboxTask::UndoDiscard, Ok(())) => {
                self.deleted.remove(&draft);
            }
            (_, Ok(())) => {}
            (to, Err(problem)) => {
                let is_draft = !self.deleted.contains(&draft);
                let whose = self.data.server_name(None);
                let text = words::not_answered(to, problem.reason, is_draft, whose);
                self.fail(text);
            }
        }
    }

    /// The toast brings it back to the outbox.
    fn unsent_deleted(&mut self, draft: DraftId) {
        self.deleted.insert(draft);
        self.effects.push(Effect::Tell(Told {
            offer: Some((
                "Undo",
                Offered::Write(WritingCommand::UndoDiscard {
                    draft,
                    compose: None,
                }),
            )),
            undo: true,
            ..Told::new("Message deleted".to_owned())
        }));
    }

    // ----- What the core says -----

    pub(crate) fn apply(&mut self, event: &Event) {
        match event {
            Event::Accounts(_) => {
                self.data.apply(event);
            }
            Event::Writing(event) => self.hear(event),
            Event::FileChosen { request, chosen } => self.chosen(*request, chosen),
            Event::Contacts(_) | Event::Permissions(_) | Event::SignIn { .. } => {
                self.searched(|search| search.apply(event));
            }
            // A link in the text of a mail, the only ones that are asked for this way.
            Event::App(AppEvent::LinkFailed) => self.fail("Couldn't open the link.".to_owned()),
            _ => {}
        }
    }

    fn hear(&mut self, event: &WritingEvent) {
        match event {
            WritingEvent::Opened(content) => {
                self.arriving.insert(content.compose, (**content).clone());
            }
            WritingEvent::State(state) => self.state(state),
            WritingEvent::NotOpened { compose, problem } => {
                self.not_opened(*compose, problem);
            }
            WritingEvent::Raise { compose, open } => {
                self.notes.remove(compose);
                self.came(*compose);
                let shown = self.mail(*open).map(|mail| self.on_screen(&mail.place));
                if let Some(mail) = self.mail_mut(*open) {
                    if shown == Some(false) {
                        mail.place = Place::Window;
                    }
                    self.effects.push(Effect::Raise(*open));
                }
            }
            WritingEvent::Outbox(_) | WritingEvent::OutboxText { .. } => {}
            WritingEvent::Notice(notice) => self.notice(notice),
            WritingEvent::Signatures(signatures) => self.signatures.clone_from(signatures),
            WritingEvent::DraftDiscarded { draft } => {
                self.answered(*draft, None);
            }
            WritingEvent::DraftNotDiscarded { draft, problem } => {
                tracing::warn!(?problem, "a draft could not be thrown away");
                self.answered(*draft, Some(problem.reason));
            }
            WritingEvent::Answered { draft, to, result } => {
                self.task_answered(*draft, *to, result);
            }
            WritingEvent::NotDone {
                compose,
                task,
                problem,
            } => {
                if matches!(task, MailTask::TakeHiddenOut | MailTask::LeaveHiddenIn) {
                    // It was to go after that, perhaps.
                    self.stays(*compose);
                }
                let text = words::not_done(*task, problem.reason, self.server_of(*compose));
                // Over its text, where it was asked for.
                match self.mail_mut(*compose) {
                    Some(mail) => mail.stop = Some(Stop::Said(text)),
                    None => self.fail(text),
                }
            }
            event => self.hear_of_one(event),
        }
    }

    fn state(&mut self, state: &DraftState) {
        let id = state.compose;
        if let Some(mail) = self.mail_mut(id) {
            mail.hear(state);
            return;
        }
        let Some(content) = self.arriving.remove(&id) else {
            return;
        };
        let place = match self.came(id) {
            Some(Coming { place: None, .. }) => return,
            Some(Coming {
                place: Some(place), ..
            }) => place,
            None => Place::Window,
        };
        // What it was written above is not read any more: it was brought back from a toast.
        let place = match place {
            place if !self.on_screen(&place) || self.at(&place).is_some() => Place::Window,
            place => place,
        };
        tracing::debug!(
            window = place == Place::Window,
            recipients = state.to.entries().len(),
            "writing opened"
        );
        // A window comes with the keyboard; the reading pane is told to.
        if place != Place::Window {
            self.effects.push(Effect::Raise(id));
        }
        self.mails.push(Mail::new(content, state, place));
    }

    fn not_opened(&mut self, compose: ComposeId, problem: &Problem) {
        self.notes.remove(&compose);
        self.arriving.remove(&compose);
        let coming = self.came(compose);
        if let Some(Coming { failed, .. }) = coming.filter(|coming| coming.place.is_some()) {
            tracing::debug!("writing not opened");
            // Which account it was to be from is known once it is open.
            let why = reason(problem.reason, self.data.server_name(None));
            self.fail(match problem.reason {
                // That says already what isn't opened.
                ProblemReason::EncryptedElsewhere => why,
                _ => format!("{failed} {why}"),
            });
        }
    }

    fn fail(&mut self, text: String) {
        self.effects.push(Effect::Tell(Told {
            error: true,
            ..Told::new(text)
        }));
    }

    /// What is about one open mail.
    #[allow(clippy::too_many_lines, reason = "a table of events")]
    fn hear_of_one(&mut self, event: &WritingEvent) {
        match event {
            WritingEvent::SignatureReplaced { compose, html } => {
                let Some(mail) = self.mail_mut(*compose) else {
                    return;
                };
                mail.texts[1] = Text::given(html);
                self.effects
                    .push(Effect::Signal(*compose, Signal::Replaced(Part::Signature)));
                self.show_pictures(*compose);
            }
            WritingEvent::ContentWanted { compose } => {
                if let Some(mail) = self.mail_mut(*compose) {
                    mail.owed = true;
                    self.effects.push(Effect::Signal(*compose, Signal::Wanted));
                }
            }
            WritingEvent::Mention { compose, words } => {
                if let Some(mail) = self.mail_mut(*compose) {
                    mail.mention = words.clone().unwrap_or_default();
                    let words = mail.mention.clone();
                    self.effects
                        .push(Effect::Signal(*compose, Signal::Mention(words)));
                }
            }
            WritingEvent::Picture {
                compose,
                content_id,
                picture,
                place,
            } => {
                let name = picture_name(&PictureSource::Inline(content_id.clone()));
                let bytes: Arc<[u8]> = picture.bytes().into();
                if let Some(mail) = self.mail_mut(*compose) {
                    mail.pictures.retain(|known| known.name != name);
                    mail.pictures.push(OwnPicture {
                        content_id: content_id.clone(),
                        name: name.clone(),
                        bytes: Arc::clone(&bytes),
                    });
                    self.effects.push(Effect::Signal(
                        *compose,
                        Signal::Picture(name, bytes, *place),
                    ));
                }
            }
            WritingEvent::PictureRefused { compose } => {
                if let Some(mail) = self.mail_mut(*compose) {
                    mail.stop = Some(Stop::Said(
                        "This picture can't be shown in a message.".to_owned(),
                    ));
                }
            }
            WritingEvent::Blocked { compose, blocker } => {
                self.stays(*compose);
                match blocker {
                    // The toast that came before says that one already.
                    SendBlocker::SentElsewhere => {}
                    SendBlocker::Protection => {
                        tracing::debug!("sending stopped until the encryption is settled");
                        self.effects.push(Effect::Signal(*compose, Signal::Bar));
                    }
                    SendBlocker::International => {
                        if let Some(mail) = self.mail_mut(*compose) {
                            // What stopped it before may still be so, and is said after this.
                            (mail.stop, mail.question) = (None, None);
                            tracing::debug!("sending stopped at an address the server can't take");
                            self.effects.push(Effect::Signal(*compose, Signal::Address));
                        }
                    }
                    SendBlocker::Hidden => {
                        if let Some(mail) = self.mail_mut(*compose) {
                            mail.hidden_stopped = true;
                            tracing::debug!("sending stopped until a file's Bcc is settled");
                            self.effects.push(Effect::Signal(*compose, Signal::Hidden));
                        }
                    }
                    blocker => self.blocked(*compose, blocker),
                }
            }
            WritingEvent::HiddenTakenOut { files, .. } => {
                self.say(words::taken_out(*files), false);
            }
            WritingEvent::Hidden { compose, files } => {
                if let Some(mail) = self.mail_mut(*compose)
                    && !files.is_empty()
                {
                    mail.hidden_people.clone_from(files);
                    self.effects
                        .push(Effect::Signal(*compose, Signal::HiddenPeople));
                }
            }
            WritingEvent::Unlocked { compose, is_done } => {
                if let Some(mail) = self.mail_mut(*compose) {
                    mail.unlocking = if *is_done {
                        Unlocking::Nothing
                    } else {
                        Unlocking::Refused
                    };
                }
            }
            WritingEvent::Asked { compose, question } => {
                self.stays(*compose);
                if let Some(mail) = self.mail_mut(*compose) {
                    mail.question = Some(*question);
                }
            }
            WritingEvent::CannotKeep { compose, problem } => {
                self.stays(*compose);
                self.told_by_window(self.mail(*compose).and_then(|mail| mail.draft));
                let hidden_or_inline = self
                    .mail(*compose)
                    .is_some_and(|mail| mail.place != Place::Window);
                if hidden_or_inline {
                    // The question needs a window that stays.
                    self.effects.push(Effect::Settle(*compose));
                }
                let lost = words::lost(problem, self.server_of(*compose));
                if let Some(mail) = self.mail_mut(*compose) {
                    mail.lost = Some(lost);
                    mail.place = Place::Window;
                }
                self.left();
            }
            WritingEvent::Closed { compose, how } => self.closed(*compose, *how),
            WritingEvent::Suggestions {
                compose,
                field,
                text,
                whom,
            } => {
                let is_asked = self.mail(*compose).is_some_and(|mail| {
                    let asked = mail.asked_for.as_ref();
                    asked.is_some_and(|(at, of)| at == field && of == text)
                });
                if is_asked {
                    self.in_search(*compose, |search| search.found(whom));
                }
            }
            _ => {}
        }
    }

    /// The server of a mail's account, as in [`reason`].
    fn server_of(&self, id: ComposeId) -> &str {
        self.data
            .server_name(self.mail(id).map(|mail| mail.account))
    }

    fn blocked(&mut self, compose: ComposeId, blocker: &SendBlocker) {
        let whose = self.server_of(compose).to_owned();
        let Some(mail) = self.mail_mut(compose) else {
            return;
        };
        let entry = |field, index: usize| {
            let entry = mail.lists[at(field)].shown.entries().get(index);
            entry.map(|entry| entry.label().to_owned())
        };
        let stop = words::stop(blocker, entry, &mail.files, &whose);
        if let Stop::Field(field, _) = &stop {
            mail.shown_fields[at(*field)] = true;
        }
        mail.stop = Some(stop);
        tracing::debug!("sending stopped");
    }

    fn closed(&mut self, compose: ComposeId, how: Closed) {
        self.notes.remove(&compose);
        self.arriving.remove(&compose);
        self.came(compose);
        // It was thrown away from the list while it was open: that toast tells of it.
        let from_list = match &how {
            Closed::Discarded(draft) => self.answered(*draft, None),
            _ => false,
        };
        let Some(place) = self.mails.iter().position(|mail| mail.id == compose) else {
            return;
        };
        let mut mail = self.mails.remove(place);
        // Nobody waits for the browser any more.
        mail.search.clear();
        let acts = mail.search.take_acts();
        self.act_on(acts);
        tracing::debug!(open = self.mails.len(), "writing closed");
        let was_leaving = self.leaving;
        self.left();
        if from_list {
            return;
        }
        let discarded = how == Closed::Lost && mail.going == Some(Going::Discarded);
        if discarded && self.lost(mail.draft) {
            return;
        }
        self.told_by_window(mail.draft);
        let (draft, text, undo) = match how {
            Closed::Sending(draft) => {
                self.followed.remove(&draft);
                self.remember(draft, mail.place);
                return;
            }
            Closed::Kept {
                draft: Some(draft),
                online,
            } => (draft, kept(online), false),
            Closed::Discarded(draft) => (draft, "Draft discarded", true),
            // There is nothing to bring back, or no number here to open it by.
            Closed::Lost if discarded => return self.say("Draft discarded", was_leaving),
            Closed::Kept {
                draft: None,
                online,
            } => return self.say(kept(online), was_leaving),
            // Nothing was written, its text was given up, or the account's own toast is there.
            Closed::Nothing | Closed::Lost | Closed::NoAccount => return,
        };
        if was_leaving {
            // The window its toast would be in is closing.
            return;
        }
        self.remember(draft, mail.place);
        let compose = self.again(draft, "Couldn't open the draft.");
        let write = if undo {
            WritingCommand::UndoDiscard {
                draft,
                compose: Some(compose),
            }
        } else {
            WritingCommand::Open {
                compose,
                start: Start::Draft(draft),
            }
        };
        self.effects.push(Effect::Tell(Told {
            offer: Some((if undo { "Undo" } else { "Open" }, Offered::Write(write))),
            undo,
            ..Told::new(text.to_owned())
        }));
    }

    /// A toast without a button, unless the window it would be in is closing.
    fn say(&mut self, text: &str, is_leaving: bool) {
        if !is_leaving {
            self.effects.push(Effect::Tell(Told::new(text.to_owned())));
        }
    }

    fn remember(&mut self, draft: DraftId, place: Place) {
        if place != Place::Window {
            self.homes.insert(draft, place);
        }
    }

    /// Where the mail is open and there is something to choose, a bar over its text asks; false when none does.
    fn asks_over_text(&mut self, notice: &Notice) -> bool {
        if let Notice::ChangedElsewhere {
            draft,
            still_draft: true,
            changed_at,
            ..
        } = notice
            && let Some(id) = self
                .mails
                .iter()
                .find(|mail| mail.draft == Some(*draft))
                .map(|mail| mail.id)
        {
            // What was wanted of it goes on, and so do its locked fields.
            self.notes.entry(id).or_default().other = Some(Changed(*changed_at));
            return true;
        }
        false
    }

    /// Another device sent this draft: the core does not send it once more unasked, so a mail for which Send was
    /// pressed stays. Close and Discard go on.
    fn not_sent_again(&mut self, draft: DraftId) {
        let stays = self
            .mails
            .iter()
            .find(|mail| mail.draft == Some(draft) && mail.going == Some(Going::Sent))
            .map(|mail| mail.id);
        if let Some(id) = stays {
            self.stays(id);
        }
    }

    /// It was sent, and the toast that follows it ends with that.
    fn sent(&mut self, draft: DraftId, told: Told) -> Told {
        self.homes.remove(&draft);
        if self.deleted.remove(&draft) {
            // It had no answer when it was deleted, and it did go out.
            return Told {
                kind: "info",
                ..Told::new(words::SENT_THOUGH_DELETED.to_owned())
            };
        }
        Told {
            kind: "success",
            follows: Some(draft),
            ends: true,
            ..told
        }
    }

    /// What becomes of a message that was sent.
    #[allow(clippy::too_many_lines, reason = "a table of notices")]
    fn notice(&mut self, notice: &Notice) {
        if self.asks_over_text(notice) {
            return;
        }
        // Its card says that it was sent, so nothing takes the place of the toast.
        if let Notice::MeetingOver { draft } = notice {
            self.followed.remove(draft);
            self.effects.push(Effect::SendingOver(*draft));
            return;
        }
        if let Notice::ChangedElsewhere {
            draft,
            still_draft: false,
            ..
        } = notice
        {
            self.not_sent_again(*draft);
        }
        let (account, server) = match notice {
            Notice::Failed { account, .. } | Notice::MeetingFailed { account, .. } => {
                (self.data.name(*account), self.data.at_server(*account))
            }
            _ => ("", None),
        };
        let place = server
            .as_ref()
            .map_or(words::MICROSOFT, |server| &*server.place);
        let told = Told::new(words::notice(notice, account, place));
        let told = match notice {
            Notice::Sending { draft, left: 0, .. }
            | Notice::MeetingSending { draft, left: 0, .. } => Told {
                held: true,
                follows: Some(*draft),
                ..told
            },
            Notice::Sending { draft, subject, .. } => Told {
                spoken: format!("Sending {}. Undo with Control Z.", words::named(subject)),
                held: true,
                follows: Some(*draft),
                ..self.undoable(told, *draft)
            },
            Notice::MeetingSending { draft, .. } => Told {
                held: true,
                follows: Some(*draft),
                ..Self::meeting_undoable(told, *draft)
            },
            Notice::MeetingWaits { draft } => Self::meeting_undoable(
                Told {
                    kind: "offline",
                    follows: Some(*draft),
                    ..told
                },
                *draft,
            ),
            Notice::MeetingFailed { draft, .. } => Told {
                offer: Some(("Show", Offered::Outbox(*draft))),
                error: true,
                in_turn: Some(*draft),
                ..told
            },
            Notice::WaitsForFiles { draft, .. } => self.undoable(
                Told {
                    kind: "clock",
                    follows: Some(*draft),
                    ..told
                },
                *draft,
            ),
            Notice::WaitsForConnection { draft } => self.undoable(
                Told {
                    kind: "offline",
                    follows: Some(*draft),
                    ..told
                },
                *draft,
            ),
            Notice::Sent { draft } => self.sent(*draft, told),
            // Somebody has it, so it can't be opened as a draft.
            Notice::Failed { draft, missed, .. } if !missed.is_empty() => Told {
                offer: Some(("Show", Offered::Outbox(*draft))),
                error: true,
                in_turn: Some(*draft),
                ..told
            },
            Notice::Failed { draft, .. } => Told {
                offer: Some(("Open draft", self.taking_back(*draft))),
                error: true,
                in_turn: Some(*draft),
                ..told
            },
            Notice::Unsure { draft, .. }
            | Notice::MeetingUnsure { draft, .. }
            | Notice::AlreadySent { draft, .. }
            | Notice::DeletedElsewhere { draft, .. } => Told {
                kind: "warning",
                offer: Some(("Show", Offered::Outbox(*draft))),
                // It needs an answer; it does not go by itself.
                held: true,
                ..told
            },
            Notice::HeldBack { draft, .. } => {
                let compose = self.again(*draft, "Couldn't open the draft.");
                let start = Start::Draft(*draft);
                Told {
                    kind: "warning",
                    offer: Some((
                        "Open",
                        Offered::Write(WritingCommand::Open { compose, start }),
                    )),
                    // It is said only once.
                    held: true,
                    ..told
                }
            }
            Notice::TooLate { draft } => {
                // The only answer when it was to be taken back: no window comes for it any more.
                self.coming.retain(|_, coming| coming.draft != Some(*draft));
                Told {
                    kind: "info",
                    ..told
                }
            }
            Notice::ChangedElsewhere { .. }
            | Notice::OtherKept { .. }
            | Notice::EarlierGone { .. }
            | Notice::CopyKept { .. }
            | Notice::SentChanged { .. } => Told {
                kind: "info",
                ..told
            },
            Notice::OtherNotDeleted { .. } => Told {
                error: true,
                ..told
            },
            _ => {
                tracing::warn!("a notice about a message that has no words");
                return;
            }
        };
        let starts = match told.follows {
            Some(draft) if told.ends => {
                self.followed.remove(&draft);
                false
            }
            Some(draft) => self.followed.insert(draft),
            None => false,
        };
        self.effects.push(Effect::Tell(Told { starts, ..told }));
    }

    fn taking_back(&mut self, draft: DraftId) -> Offered {
        let compose = self.again(draft, "Couldn't open the message.");
        Offered::Write(WritingCommand::TakeBack { draft, compose })
    }

    fn undoable(&mut self, told: Told, draft: DraftId) -> Told {
        Told {
            offer: Some(("Undo", self.taking_back(draft))),
            undo: true,
            ..told
        }
    }

    /// The same for a mail about a meeting, which nobody wrote: no window opens with it.
    fn meeting_undoable(told: Told, draft: DraftId) -> Told {
        let undo = Offered::Write(WritingCommand::TakeMeetingBack { draft });
        Told {
            offer: Some(("Undo", undo)),
            undo: true,
            ..told
        }
    }

    // ----- Encryption (DESIGN §3.40) -----

    pub(crate) fn protection(
        &self,
        id: ComposeId,
        calendar: &Calendar,
    ) -> Option<protecting::Face> {
        let mail = self.mail(id)?;
        let server = self.data.at_server(mail.account);
        let whose = self.data.whose_servers(&[mail.account]);
        let around = Around {
            place: whose
                .or_else(|| server.as_ref().map(|server| &*server.place))
                .unwrap_or("the mail server"),
            is_microsoft: whose == Some("Microsoft"),
            unlocking: mail.unlocking,
            attempts: mail.attempts,
        };
        let shown = &mail.protection;
        let sender = mail.sender.as_ref();
        Some(protecting::face(
            shown,
            mail.wish.shown,
            sender,
            &around,
            calendar,
        ))
    }

    /// The switch, or its menu.
    pub(crate) fn protect(&mut self, id: ComposeId, protection: MailProtection) {
        self.change(id, |mail| {
            (mail.wish.shown != protection).then(|| {
                mail.wish.change(protection);
                WritingCommand::SetProtection {
                    compose: id,
                    protection,
                }
            })
        });
    }

    /// "Always encrypt to these people".
    pub(crate) fn always_encrypt(&mut self, id: ComposeId, is_on: bool) {
        if self.mail(id).is_some() {
            self.send(WritingCommand::AlwaysEncrypt { compose: id, is_on });
        }
    }

    /// With the passphrase that was typed, or by asking the system for its keyring.
    pub(crate) fn unlock(&mut self, id: ComposeId, words: Option<TypedPassphrase>) {
        if let Some(mail) = self.mail_mut(id)
            && mail.unlocking != Unlocking::Waits
        {
            mail.unlocking = Unlocking::Waits;
            mail.attempts = mail.attempts.wrapping_add(1);
            self.send(WritingCommand::UnlockForWriting { compose: id, words });
        }
    }

    /// A button of the bar, or of the notice above the quote. What another part of the window has to do comes back, with whom it
    /// is about.
    pub(crate) fn act(&mut self, id: ComposeId, act: Act) -> Option<Help> {
        let compose = id;
        match act {
            Act::Encrypt => self.protect(id, MailProtection::Encrypted),
            Act::Readable => self.change(id, |mail| {
                mail.wish.change(mail.protection.without());
                Some(WritingCommand::SendReadable { compose })
            }),
            Act::RemoveQuote => self.change(id, |_| Some(WritingCommand::RemoveQuote { compose })),
            Act::KeepQuote => self.change(id, |_| Some(WritingCommand::KeepQuote { compose })),
            Act::NewKeys => self.change(id, |mail| {
                let keys = protecting::new_keys(&mail.protection.bar);
                Some(WritingCommand::UseNewKeys { compose, keys })
            }),
            Act::DontOffer if self.mail(id).is_some() => {
                self.send(WritingCommand::DontOffer { compose });
            }
            Act::Again if self.mail(id).is_some() => {
                self.send(WritingCommand::TryProtectionAgain { compose });
            }
            Act::UnlockKeyring => self.unlock(id, None),
            Act::Find | Act::Compare => {
                let mail = self.mail(id)?;
                let bar = &mail.protection.bar;
                return Some(Help {
                    person: protecting::about(bar)?.clone(),
                    key: protecting::new_keys(bar).into_iter().next(),
                });
            }
            Act::DontOffer | Act::Again | Act::Files | Act::Settings => {}
        }
        None
    }

    // ----- What the user does -----

    /// The user changed something of the mail: whatever he does to it goes through here.
    fn change(&mut self, id: ComposeId, f: impl FnOnce(&mut Mail) -> Option<WritingCommand>) {
        if let Some(mail) = self.mail_mut(id)
            && let Some(what) = f(mail)
        {
            mail.changed();
            self.send(what);
        }
    }

    /// The user changed a text.
    pub(crate) fn edited(&mut self, id: ComposeId, part: Part) {
        // Writing goes on: that the text came back is not news any more.
        self.change_notes(id, |notes| notes.recovered = None);
        self.change(id, |mail| {
            mail.texts[part as usize].edited = true;
            mail.owed = true;
            if part == Part::Quote {
                // What the editor has of it goes out from now on.
                mail.missing.sent_quote |= mail.missing.quote;
            }
            Some(WritingCommand::Edited { compose: mail.id })
        });
    }

    /// Of what was pasted into this text only the words came.
    pub(crate) fn pasted_in_part(&mut self, id: ComposeId, part: Part) {
        if let Some(mail) = self.mail_mut(id) {
            match part {
                Part::Quote => mail.pasted_in_part[1] = true,
                Part::Body | Part::Signature => mail.pasted_in_part[0] = true,
            }
        }
    }

    /// The three texts as the editors have them.
    pub(crate) fn content(&mut self, id: ComposeId, texts: [String; 3]) {
        let Some(mail) = self.mail_mut(id) else {
            return;
        };
        if !std::mem::take(&mut mail.owed) {
            return;
        }
        for (own, html) in mail.texts.iter_mut().zip(&texts) {
            if own.edited {
                own.html.clone_from(html);
                own.raw = true;
            }
        }
        let [body, signature, quote] = texts;
        let what = WritingCommand::Content {
            compose: id,
            body,
            signature: mail.texts[1].edited.then_some(signature),
            quote: mail.texts[2].edited.then_some(quote),
        };
        self.send(what);
        self.ask_again(id);
    }

    pub(crate) fn set_subject(&mut self, id: ComposeId, text: String) {
        self.change(id, |mail| {
            let kept = Subject::new(&text).as_str().to_owned();
            mail.typed_subject = text;
            if mail.question == Some(Question::Subject) {
                mail.question = None;
            }
            if kept == mail.subject.shown {
                return None;
            }
            mail.subject.change(kept.clone());
            Some(WritingCommand::SetSubject {
                compose: id,
                subject: kept,
            })
        });
    }

    pub(crate) fn set_account(&mut self, id: ComposeId, index: usize) {
        let Some(account) = self.data.accounts().get(index).map(|account| account.id) else {
            return;
        };
        self.change(id, |mail| {
            (mail.account != account).then_some(WritingCommand::SetAccount {
                compose: id,
                account,
            })
        });
    }

    /// The signature at `index`, or none.
    pub(crate) fn set_signature(&mut self, id: ComposeId, index: Option<usize>) {
        let signature = match index {
            None => None,
            Some(index) => match self.signatures.all.get(index) {
                Some(row) => Some(row.id),
                None => return,
            },
        };
        self.change(id, |_| {
            Some(WritingCommand::SetSignature {
                compose: id,
                signature,
            })
        });
    }

    pub(crate) fn show_field(&mut self, id: ComposeId, field: Field) {
        if let Some(mail) = self.mail_mut(id) {
            mail.shown_fields[at(field)] = true;
        }
    }

    pub(crate) fn show_quote(&mut self, id: ComposeId, shown: bool) {
        if let Some(mail) = self.mail_mut(id) {
            mail.quote_shown = shown;
        }
    }

    /// What was typed: its whole entries are taken, the rest is given back.
    pub(crate) fn typed(&mut self, id: ComposeId, field: Field, text: &str) -> String {
        let (ended, rest) = split_recipients(text);
        let rest = if ended.is_empty() {
            text.to_owned()
        } else {
            self.add(id, field, &ended);
            rest
        };
        if let Some(mail) = self.mail_mut(id) {
            mail.half[at(field)] = !rest.trim().is_empty();
        }
        self.ask_again(id);
        rest
    }

    /// Somebody half typed while the mail waits to go: the core only knows whole entries, so it is told that
    /// there is more, and asks before the mail goes.
    fn ask_again(&mut self, id: ComposeId) {
        if let Some(mail) = self.mail_mut(id)
            && mail.going.is_some()
            && mail.half.contains(&true)
        {
            mail.owed = true;
            self.send(WritingCommand::Edited { compose: id });
        }
    }

    pub(crate) fn add(&mut self, id: ComposeId, field: Field, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        self.change(id, |mail| {
            mail.half[at(field)] = false;
            // The core does the same with the same text.
            let mut list = mail.lists[at(field)].shown.clone();
            list.add_text(text);
            mail.lists[at(field)].change(list);
            mail.shown_fields[at(field)] = true;
            Some(WritingCommand::AddRecipients {
                compose: id,
                field,
                text: text.to_owned(),
            })
        });
    }

    /// Takes a recipient out; what it was, as text.
    pub(crate) fn remove(&mut self, id: ComposeId, field: Field, index: usize) -> String {
        let mut text = String::new();
        self.change(id, |mail| {
            let mut list = mail.lists[at(field)].shown.clone();
            text = words::entry_text(&list.remove(index)?);
            mail.lists[at(field)].change(list);
            Some(WritingCommand::RemoveRecipient {
                compose: id,
                field,
                index,
            })
        });
        text
    }

    pub(crate) fn suggest(&mut self, id: ComposeId, field: Field, text: &str) {
        let Some(mail) = self.mail_mut(id) else {
            return;
        };
        if text.trim().is_empty() {
            return self.no_suggestions(id);
        }
        if mail.asked_for.as_ref().is_some_and(|(at, _)| *at != field) {
            // Another field: nobody was asked for there.
            mail.search.clear();
        }
        mail.asked_for = Some((field, text.to_owned()));
        let there = mail.lists.iter().flat_map(|list| list.shown.recipients());
        let there = there.map(|one| one.address().as_str());
        mail.search.look_for(text, there);
        let acts = mail.search.take_acts();
        self.act_on(acts);
        self.send(WritingCommand::Suggest {
            compose: id,
            field,
            text: text.to_owned(),
        });
    }

    /// Whether whom to write to is being looked for.
    pub(crate) fn is_asked(&self, id: ComposeId) -> bool {
        self.mail(id).is_some_and(|mail| mail.asked_for.is_some())
    }

    pub(crate) fn no_suggestions(&mut self, id: ComposeId) {
        if let Some(mail) = self.mail_mut(id) {
            mail.asked_for = None;
        }
        self.in_search(id, Search::clear);
    }

    /// Does something with what is looked for in a mail, and what follows from it.
    fn in_search<R>(&mut self, id: ComposeId, call: impl FnOnce(&mut Search) -> R) -> Option<R> {
        let mail = self.mail_mut(id)?;
        let result = call(&mut mail.search);
        let acts = mail.search.take_acts();
        self.act_on(acts);
        Some(result)
    }

    /// The same with every mail: each knows its own questions.
    fn searched(&mut self, mut call: impl FnMut(&mut Search) -> bool) {
        let all: Vec<ComposeId> = self.mails.iter().map(|mail| mail.id).collect();
        for id in all {
            self.in_search(id, &mut call);
        }
    }

    fn act_on(&mut self, acts: Vec<SearchAct>) {
        self.effects.extend(acts.into_iter().map(|act| match act {
            SearchAct::Send(command) => Effect::Send(command),
            SearchAct::Allow(attempt, account) => Effect::Allow(attempt, account),
        }));
    }

    pub(crate) fn accept(&mut self, id: ComposeId, row: usize) {
        let mail = self.mail(id);
        let asked = mail.and_then(|mail| mail.asked_for.as_ref());
        let Some(field) = asked.map(|(field, _)| *field) else {
            return;
        };
        match self.in_search(id, |search| search.choose(row)).flatten() {
            Some(Picked::Person(person)) => self.add(id, field, &person.to_string()),
            Some(Picked::Group(group)) => self.add_group(id, field, group),
            // A directory was asked, or it is a line that is only read.
            None => return,
        }
        self.no_suggestions(id);
    }

    // ----- Groups -----

    fn add_group(&mut self, id: ComposeId, field: Field, group: RecipientGroup) {
        self.change(id, |mail| {
            mail.half[at(field)] = false;
            let mut list = mail.lists[at(field)].shown.clone();
            if !list.push(group.clone()) {
                return None;
            }
            mail.lists[at(field)].change(list);
            Some(WritingCommand::AddGroup {
                compose: id,
                field,
                group,
            })
        });
    }

    fn group(&self, id: ComposeId, field: Field, index: usize) -> Option<&RecipientGroup> {
        match self.mail(id)?.lists[at(field)].shown.entries().get(index)? {
            RecipientEntry::Group(group) => Some(group),
            RecipientEntry::Valid(_) | RecipientEntry::Invalid(_) => None,
        }
    }

    /// What can be done with the chip of a group, and which group that is.
    pub(crate) fn group_menu(
        &self,
        id: ComposeId,
        field: Field,
        index: usize,
    ) -> Option<(ContactGroupId, Vec<MenuLine>)> {
        let group = self.group(id, field, index)?;
        Some((group.id(), menu_of(group)))
    }

    /// One of these. Whether the people of the group are to be shown under the chip.
    pub(crate) fn run_group(
        &mut self,
        id: ComposeId,
        field: Field,
        group: ContactGroupId,
        command: &str,
    ) -> bool {
        let Some(mail) = self.mail_mut(id) else {
            return false;
        };
        // It may stand elsewhere since the menu came up, or be gone.
        let list = &mail.lists[at(field)].shown;
        let found = list.groups().find(|(_, one)| one.id() == group);
        let Some((index, group)) = found.map(|(index, group)| (index, group.clone())) else {
            return false;
        };
        match ChipCommand::of(command) {
            Some(ChipCommand::Show) => {
                mail.chip_people = Some(ChipPeopleView::new(field, group, false));
                true
            }
            Some(ChipCommand::LeaveOut) => {
                mail.chip_people = Some(ChipPeopleView::new(field, group, true));
                true
            }
            Some(ChipCommand::Open) => {
                self.effects.push(Effect::Group(group.id()));
                false
            }
            Some(ChipCommand::Remove) => {
                self.remove(id, field, index);
                false
            }
            None => false,
        }
    }

    pub(crate) fn chip_people(&self, id: ComposeId) -> Option<&ChipPeopleView> {
        self.mail(id)?.chip_people.as_ref()
    }

    pub(crate) fn change_chip_people(
        &mut self,
        id: ComposeId,
        call: impl FnOnce(&mut ChipPeopleView),
    ) {
        let mail = self.mail_mut(id);
        if let Some(view) = mail.and_then(|mail| mail.chip_people.as_mut()) {
            call(view);
        }
    }

    pub(crate) fn close_chip_people(&mut self, id: ComposeId) {
        if let Some(mail) = self.mail_mut(id) {
            mail.chip_people = None;
        }
    }

    /// Those without a tick are left out. Whether there was anything to do.
    pub(crate) fn leave_out(&mut self, id: ComposeId) -> bool {
        let chosen = self.chip_people(id).and_then(ChipPeopleView::chosen);
        let Some((field, group, left_out)) = chosen else {
            return false;
        };
        self.close_chip_people(id);
        self.change(id, |mail| {
            // The core does the same.
            let mut list = mail.lists[at(field)].shown.clone();
            if !list.leave_out(group, &left_out) {
                return None;
            }
            mail.lists[at(field)].change(list);
            Some(WritingCommand::LeaveOut {
                compose: id,
                field,
                group,
                left_out,
            })
        });
        true
    }

    /// Lets the user choose files, or pictures for the text.
    pub(crate) fn choose(&mut self, id: ComposeId, in_text: bool, window: ParentWindow) {
        if self.mail(id).is_none() {
            return;
        }
        self.requests += 1;
        let request = FIRST_REQUEST + self.requests;
        self.choosing.insert(request, (id, in_text));
        self.effects.push(Effect::Send(Command::ChooseFile {
            request,
            choice: FileChoice::Open { pictures: in_text },
            window,
        }));
    }

    fn chosen(&mut self, request: u64, chosen: &Chosen) {
        let Some((id, in_text)) = self.choosing.remove(&request) else {
            return;
        };
        match chosen {
            Chosen::Files(files) => self.attach(id, files.clone(), in_text),
            Chosen::Path(file) => self.attach(id, vec![file.clone()], in_text),
            Chosen::Cancelled => {}
            Chosen::Failed => {
                if let Some(mail) = self.mail_mut(id) {
                    mail.stop = Some(Stop::Said(
                        "Couldn't open the file chooser. Drop the files here instead.".to_owned(),
                    ));
                }
            }
        }
    }

    pub(crate) fn attach(&mut self, id: ComposeId, files: Vec<PathBuf>, in_text: bool) {
        if files.is_empty() {
            return;
        }
        self.change(id, |mail| {
            if mail.question == Some(Question::Files) {
                mail.question = None;
            }
            Some(WritingCommand::AttachFiles {
                compose: id,
                files,
                in_text,
            })
        });
    }

    pub(crate) fn attach_bytes(&mut self, id: ComposeId, bytes: Vec<u8>) {
        self.change(id, |_| {
            Some(WritingCommand::AttachPicture { compose: id, bytes })
        });
    }

    /// A picture taken out of the text goes as a file.
    pub(crate) fn picture_as_file(&mut self, id: ComposeId, name: &str) {
        let known = self
            .mail(id)
            .and_then(|mail| mail.pictures.iter().find(|picture| picture.name == name));
        let Some(content_id) = known.map(|picture| picture.content_id.clone()) else {
            tracing::warn!("a picture that is not of this mail was to be attached");
            return;
        };
        self.change(id, |_| {
            Some(WritingCommand::PictureAsFile {
                compose: id,
                content_id,
            })
        });
    }

    pub(crate) fn remove_file(&mut self, id: ComposeId, row: usize) {
        self.change(id, |mail| {
            let file = mail.files.get(row)?.id;
            if matches!(mail.stop, Some(Stop::File(stopping, _)) if stopping == file) {
                mail.stop = None;
            }
            Some(WritingCommand::RemoveFile { compose: id, file })
        });
    }

    pub(crate) fn try_file_again(&mut self, id: ComposeId, row: usize) {
        self.change(id, |mail| {
            let file = mail.files.get(row)?.id;
            mail.stop = None;
            Some(WritingCommand::TryFileAgain { compose: id, file })
        });
    }

    fn clear(&mut self, id: ComposeId) {
        if let Some(mail) = self.mail_mut(id) {
            mail.stop = None;
            mail.question = None;
            mail.lost = None;
        }
    }

    /// Sends the mail; `anyway` without asking about a file or a subject again.
    fn goes(&mut self, id: ComposeId, how: Going) {
        if let Some(mail) = self.mail_mut(id) {
            // Closing does not take the sending back: it closes when it is sent.
            if !(mail.going == Some(Going::Sent) && how == Going::Closed) {
                mail.going = Some(how);
            }
        }
    }

    /// The mail stays open after all.
    fn stays(&mut self, id: ComposeId) {
        if let Some(mail) = self.mail_mut(id) {
            mail.going = None;
        }
    }

    pub(crate) fn send_mail(&mut self, id: ComposeId, anyway: bool) {
        self.clear(id);
        if self.mail(id).is_some() {
            self.goes(id, Going::Sent);
            self.send(WritingCommand::Send {
                compose: id,
                anyway,
            });
        }
    }

    /// A button of the bar about people in the Bcc of a file. Once Send was stopped, the answer sends the mail.
    pub(crate) fn act_on_hidden(&mut self, id: ComposeId, act: HiddenAct) {
        let Some(mail) = self.mail(id) else {
            return;
        };
        let send = mail.hidden_stopped;
        let asked = words::asked_about(&mail.files).0;
        if asked.is_empty() {
            return;
        }
        let asked: Vec<i64> = asked.iter().map(|file| file.id).collect();
        let command = match act {
            HiddenAct::Show => return self.send(WritingCommand::ShowHidden { compose: id }),
            HiddenAct::Remove => {
                for file in asked {
                    self.change(id, |_| {
                        Some(WritingCommand::RemoveFile { compose: id, file })
                    });
                }
                return;
            }
            HiddenAct::Take => WritingCommand::TakeHiddenOut { compose: id, send },
            HiddenAct::Leave => WritingCommand::LeaveHiddenIn { compose: id, send },
        };
        if send {
            self.clear(id);
            self.goes(id, Going::Sent);
        }
        self.change(id, |_| Some(command));
    }

    pub(crate) fn save(&mut self, id: ComposeId) {
        if self.mail(id).is_some() {
            self.send(WritingCommand::Save { compose: id });
        }
    }

    pub(crate) fn discard(&mut self, id: ComposeId) {
        self.clear(id);
        if self.mail(id).is_some() {
            self.goes(id, Going::Discarded);
            self.send(WritingCommand::Discard { compose: id });
        }
    }

    pub(crate) fn close(&mut self, id: ComposeId, lose: bool) {
        self.clear(id);
        if self.mail(id).is_some() {
            self.goes(id, Going::Closed);
            self.send(WritingCommand::Close { compose: id, lose });
        }
    }

    /// "Keep writing".
    pub(crate) fn keep_writing(&mut self, id: ComposeId) {
        if let Some(mail) = self.mail_mut(id) {
            mail.lost = None;
        }
    }

    /// Answers the bar above the text; true when the user is to choose a file now.
    pub(crate) fn answer_ask(&mut self, id: ComposeId, anyway: bool) -> bool {
        let Some(mail) = self.mail_mut(id) else {
            return false;
        };
        if let Some(question) = mail.question.take() {
            if anyway {
                self.send_mail(id, true);
                return false;
            }
            return question != Question::Subject;
        }
        if let Some(stop) = mail.stop.clone()
            && !matches!(stop, Stop::Field(..))
        {
            mail.stop = None;
            if let Stop::File(file, _) = stop
                && let Some(row) = mail.files.iter().position(|row| row.id == file)
            {
                self.remove_file(id, row);
            }
            return false;
        }
        if mail.out_of_reach().is_some() {
            if !anyway {
                self.remove_out_of_reach(id);
            }
            return false;
        }
        if mail.audience.is_some() && !mail.audience_seen {
            mail.audience_seen = true;
            if !anyway {
                self.change(id, |_| {
                    Some(WritingCommand::ReplyToSenderOnly { compose: id })
                });
            }
        }
        false
    }

    /// "Remove the address": the chip goes. Of a group only that person is left out, as long as somebody stays in it.
    fn remove_out_of_reach(&mut self, id: ComposeId) {
        let Some((field, index, who)) = self.mail(id).and_then(Mail::out_of_reach) else {
            return;
        };
        let who = who.address().clone();
        let mut is_out = false;
        self.change(id, |mail| {
            let mut list = mail.lists[at(field)].shown.clone();
            let RecipientEntry::Group(group) = list.entries().get(index)? else {
                return None;
            };
            let group = group.clone();
            let before = group.left_out().iter().map(|one| one.address().clone());
            let left_out: Vec<_> = before.chain([who]).collect();
            // The core does the same.
            if !list.leave_out(group.id(), &left_out) {
                return None;
            }
            mail.lists[at(field)].change(list);
            is_out = true;
            Some(WritingCommand::LeaveOut {
                compose: id,
                field,
                group: group.id(),
                left_out,
            })
        });
        if !is_out {
            self.remove(id, field, index);
        }
    }

    // ----- What the objects show -----

    /// The pictures of a mail and the words that are marked, for a view that was just made.
    pub(crate) fn greet(&mut self, id: ComposeId) {
        self.show_pictures(id);
        if let Some(mail) = self.mail(id)
            && !mail.mention.is_empty()
        {
            let words = mail.mention.clone();
            self.effects
                .push(Effect::Signal(id, Signal::Mention(words)));
        }
    }

    fn show_pictures(&mut self, id: ComposeId) {
        let pictures = self
            .mail(id)
            .map_or_else(Vec::new, |mail| mail.pictures.clone());
        for OwnPicture { name, bytes, .. } in pictures {
            self.effects
                .push(Effect::Signal(id, Signal::Picture(name, bytes, false)));
        }
    }

    pub(crate) fn html(&self, id: ComposeId, part: Part) -> String {
        self.mail(id)
            .map_or_else(String::new, |mail| mail.texts[part as usize].for_editor())
    }

    /// `None` for a mail that is closed: what is still shown of it stays as it is.
    pub(crate) fn face(&self, id: ComposeId, calendar: &Calendar) -> Option<Face> {
        let mail = self.mail(id)?;
        let accounts = self.data.accounts();
        let name = |account: &my_mail_core::AccountSummary| {
            format!(
                "{} · {}",
                self.data.name(account.id),
                provider(account.kind)
            )
        };
        let saved: Saved = match mail.going {
            Some(going) if !mail.is_held() => words::waits(&mail.copying, going == Going::Sent),
            _ => words::saved(&mail.save, calendar),
        };
        let is_for_here =
            saved.state == "local" && mail.protection.wanted == MailProtection::Encrypted;
        let mut face = Face {
            held: mail.is_held(),
            save_state: saved.state,
            // Its draft is kept here alone, with a connection too.
            save_text: if is_for_here {
                saved.short.clone()
            } else {
                saved.text
            },
            save_short: saved.short,
            kind: match mail.kind {
                DraftKind::New => "new",
                DraftKind::Reply | DraftKind::ReplyAll => "reply",
                DraftKind::Forward => "forward",
            },
            subject: mail.typed_subject.clone(),
            account_names: accounts.iter().map(name).collect(),
            account_addresses: accounts.iter().map(|own| own.address.clone()).collect(),
            account: index(accounts.iter().position(|own| own.id == mail.account)),
            signature_names: self
                .signatures
                .all
                .iter()
                .map(|row| clean(&row.name))
                .collect(),
            signature: index(self.signature_of(mail)),
            cc_shown: mail.shown_fields[1],
            bcc_shown: mail.shown_fields[2],
            has_signature: mail.signature != ShownSignature::None,
            has_quote: mail.has_quote,
            quote_shown: mail.quote_shown,
            quote_intro: words::quote_intro(&mail.quote_from, mail.quote_at, calendar),
            text_missing: part_missing::words(mail.missing.text || mail.pasted_in_part[0]),
            // Folded, it matters only when what goes out is not whole: an unchanged quote goes as it was read.
            quote_missing: part_missing::words(
                mail.missing.sent_quote
                    || mail.pasted_in_part[1]
                    || (mail.quote_shown && mail.missing.quote),
            ),
            close_question: mail.lost.clone().unwrap_or_default(),
            hidden_bar: words::hidden_bar(&mail.files, mail.hidden_stopped),
            hidden_people: HiddenNames(
                mail.hidden_people
                    .iter()
                    .map(words::hidden_people)
                    .collect(),
            ),
            ..Face::default()
        };
        if let Some(Stop::Field(field, text)) = &mail.stop {
            face.problem_field = words::field_name(*field);
            face.problem_text.clone_from(text);
        }
        (face.ask_kind, face.ask_text, face.ask_action) = self.ask(mail);
        Some(face)
    }

    fn ask(&self, mail: &Mail) -> (&'static str, String, String) {
        if let Some(question) = mail.question {
            let (kind, text, action) = words::question(question);
            return (kind, text.to_owned(), action.to_owned());
        }
        match &mail.stop {
            Some(Stop::File(_, text)) => {
                return ("file", text.clone(), "Remove the file".to_owned());
            }
            Some(Stop::Said(text)) => return ("stopped", text.clone(), String::new()),
            _ => {}
        }
        if let Some((.., who)) = mail.out_of_reach() {
            let server = self.data.at_server(mail.account);
            let place = server.map_or_else(|| "The mail server".to_owned(), |server| server.place);
            if let Some(text) = words::doesnt_take(who.address(), &words::upper(&place)) {
                return (
                    "address",
                    format!("{text}."),
                    "Remove the address".to_owned(),
                );
            }
        }
        match mail.audience {
            Some(count) if !mail.audience_seen => (
                "people",
                format!("This goes to {count} people."),
                words::only_to(mail.sender.as_ref()),
            ),
            _ => Default::default(),
        }
    }

    fn signature_of(&self, mail: &Mail) -> Option<usize> {
        let id = match mail.signature {
            ShownSignature::None => None,
            ShownSignature::Kept(id) => Some(id),
            // Changed for this mail: it is called what it was before.
            ShownSignature::Changed => mail.changed_from.or_else(|| {
                let own = self
                    .signatures
                    .choices
                    .iter()
                    .find(|choice| choice.account == mail.account)?;
                match mail.kind {
                    DraftKind::New => own.for_new,
                    _ => own.for_replies,
                }
            }),
        }?;
        self.signatures.all.iter().position(|row| row.id == id)
    }

    /// Those in a field, and whether each can read the mail.
    pub(crate) fn entries(
        &self,
        id: ComposeId,
        field: Field,
    ) -> Option<Vec<(RecipientEntry, Mark)>> {
        let mail = self.mail(id)?;
        let marked = |entry: &RecipientEntry| {
            let mut people = entry.people().iter();
            let mark = if mail.is_ascii_only
                && people.any(|one| one.address().letter_outside_ascii().is_some())
            {
                Mark::NoServer
            } else {
                Mark::of_all(&mail.protection, entry.people())
            };
            (entry.clone(), mark)
        };
        let entries = mail.lists[at(field)].shown.entries();
        Some(entries.iter().map(marked).collect())
    }

    pub(crate) fn files(&self, id: ComposeId) -> Option<&[FileRow]> {
        self.mail(id).map(|mail| &*mail.files)
    }

    /// The rows under the field in which one types.
    pub(crate) fn suggestions(&self, id: ComposeId) -> Option<Vec<Line>> {
        let name = |account| self.data.name(account).to_owned();
        self.mail(id).map(|mail| mail.search.lines(&name))
    }
}

impl Told {
    pub(crate) fn new(text: String) -> Self {
        Self {
            text,
            spoken: String::new(),
            kind: "",
            offer: None,
            error: false,
            undo: false,
            held: false,
            follows: None,
            in_turn: None,
            starts: false,
            ends: false,
        }
    }
}

/// A place as QML counts them: -1 for none.
fn index(at: Option<usize>) -> i32 {
    at.and_then(|at| i32::try_from(at).ok()).unwrap_or(-1)
}

#[cfg(test)]
#[path = "writing_desk_tests.rs"]
mod tests;
