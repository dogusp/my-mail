//! What the bridge objects share on Qt's thread, and how they reach each other.
//!
//! Shared are: how the last sign-in was started (for "Try again"); whether the window must keep
//! showing the accounts although the core's list may be empty (a removal waiting for its toast,
//! DESIGN §3.10; a sign-in started over the accounts); and the user's settings.
//!
//! The state is [`Shared`] and [`Kept`], plain Rust and tested without Qt. Every bridge object
//! lives on Qt's thread and so does the one value of each: it is thread-local. An object calls
//! another through its `qt_thread()` handle, which queues the call after the current one (and so
//! after every event already queued, ARCHITECTURE §9.1).

use core::pin::Pin;
use std::cell::RefCell;
use std::time::{Duration, Instant};

use cxx_qt::{CxxQtThread, Threading};
use cxx_qt_lib::QString;
use my_mail_core::commands::CommandId;
use my_mail_core::writing::DraftId;
use my_mail_core::{
    AccountId, ActionCommand, AppCommand, Command, Day, FolderId, LabelId, ListScope, MessageId,
    ReadingTarget, SearchCommand, SelectionFacts, SettingChange, Settings, SignInAttempt,
};

use super::account_page::qobject::AccountPage;
use super::acting::{self, Read};
use super::actions::qobject::Actions;
use super::actions_text::act;
use super::add_account::qobject::AddAccount;
use super::agenda::qobject::Agenda;
use super::agenda_details::qobject::AgendaDetails;
use super::beside_card::qobject::BesideCard;
use super::calendar::qobject::CalendarView;
use super::calendar_day::qobject::CalendarDay;
use super::calendar_question::qobject::CalendarQuestion;
use super::calendar_search::qobject::CalendarSearch;
use super::calendar_settings::qobject::CalendarSettings;
use super::calendar_target::qobject::CalendarTarget;
use super::calendars::qobject::Calendars;
use super::category_picker::qobject::CategoryPicker;
use super::chip_people::qobject::ChipPeople;
use super::command_palette::qobject::CommandPalette;
use super::commands::{perform, qobject::Commands};
use super::commands_view::{Naming, ready};
use super::compose::{qobject::Compose, run};
use super::contact_details::qobject::ContactDetails;
use super::contact_form::qobject::ContactForm;
use super::contact_groups::qobject::ContactGroups;
use super::contact_twins::qobject::ContactTwins;
use super::contacts::qobject::Contacts;
use super::contacts_pane::qobject::ContactsPane;
use super::draft::qobject::Draft;
use super::draft_files::qobject::DraftFiles;
use super::draft_notes::qobject::DraftNotes;
use super::draft_protection::qobject::DraftProtection;
use super::event_details::qobject::EventDetails;
use super::event_draft::qobject::EventDraft;
use super::event_draft_files::qobject::EventDraftFiles;
use super::event_forms::qobject::EventForms;
use super::event_free_times::qobject::FreeTimes;
use super::event_guests::qobject::EventGuests;
use super::event_repeat::qobject::EventRepeat;
use super::event_suggestions::qobject::EventSuggestions;
use super::event_windows::qobject::EventWindows;
use super::event_words::qobject::EventWords;
use super::folder_picker::qobject::FolderPicker;
use super::folder_roles::qobject::FolderRoles;
use super::folders::qobject::Folders;
use super::group_people::qobject::GroupPeople;
use super::keys::qobject::KeyPage;
use super::mail_data::MailData;
use super::mail_files::qobject::{MailFiles, MailFilesList};
use super::mail_page::Missing;
use super::mail_saving::qobject::MailSaving;
use super::mail_status::qobject::MailStatus;
use super::main_view::qobject::MainView;
use super::meeting_proposal::qobject::MeetingProposal;
use super::meeting_reminder::qobject::MeetingReminder;
use super::message_source::qobject::MessageSource;
use super::messages::qobject::Messages;
use super::next_meeting::qobject::NextMeeting;
use super::notices::qobject::Notices;
use super::notifications::qobject::Notifications;
use super::open_messages::qobject::OpenMessages;
use super::outbox::qobject::Outbox;
use super::people_keys::qobject::PeopleKeys;
use super::preferences::qobject::Preferences;
use super::quick_event::qobject::QuickEvent;
use super::reading::qobject::Reading;
use super::reading_room::{Place, Room};
use super::reading_view::{Notice, Offer, Selection};
use super::recipients::qobject::Recipients;
use super::reminders::qobject::Reminders;
use super::replies::qobject::Replies;
use super::rule_editor::qobject::RuleEditor;
use super::rules::qobject::Rules;
use super::search::qobject::Search;
use super::session::qobject::Session;
use super::shared_calendar::qobject::SharedCalendar;
use super::sign_in::{qobject::SignIn, send};
use super::sign_in_view::Start;
use super::small_month::qobject::SmallMonth;
use super::spelling::qobject::Spelling;
use super::suggestions::qobject::Suggestions;
use super::toasts::qobject::Toasts;
use super::writing::qobject::Writing;
use super::writing_desk::{self as desk, Told};
use crate::context;

/// The state the bridge objects share.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Shared {
    /// How the last sign-in was started; `None` before any.
    last_start: Option<Start>,
    /// Its number.
    attempt: SignInAttempt,
    /// A removed account may still come back: its toast shows, or its Undo waits for the core.
    removal_pending: bool,
    /// A sign-in started while the accounts were on screen runs: they stay on screen until it is
    /// over, so its dialog is never left over first start.
    sign_in_over_accounts: bool,
    /// What `Session` shows now.
    accounts_on_screen: bool,
}

impl Shared {
    /// A sign-in starts now: remember it for "Try again". One started over the accounts keeps
    /// them on screen until it is over; true when that changed what the window must show.
    pub(crate) fn started(&mut self, attempt: SignInAttempt, start: Start) -> bool {
        self.attempt = attempt;
        self.last_start = Some(start);
        let hold = self.sign_in_over_accounts || self.accounts_on_screen;
        std::mem::replace(&mut self.sign_in_over_accounts, hold) != hold
    }

    /// What "Try again" starts: the last sign-in, or my-mail's own registration before any.
    pub(crate) fn try_again(&self) -> Start {
        self.last_start.clone().unwrap_or(Start::Ours)
    }

    /// The number of the last sign-in: whatever is stopped now is that one.
    pub(crate) fn attempt(&self) -> SignInAttempt {
        self.attempt
    }

    /// Whether the core speaks of the last sign-in. What it said of one before that may still be on its way: the answer to
    /// "Cancel" of a card that was closed would end the sign-in that was started after it.
    pub(crate) fn is_latest(&self, attempt: SignInAttempt) -> bool {
        self.attempt == attempt
    }

    /// The sign-in on screen is over (`SignIn.finished`). True when the window may show
    /// something else now.
    pub(crate) fn sign_in_over(&mut self) -> bool {
        std::mem::take(&mut self.sign_in_over_accounts)
    }

    /// A removal starts or stops waiting. True when that changed anything.
    pub(crate) fn set_removal_pending(&mut self, pending: bool) -> bool {
        std::mem::replace(&mut self.removal_pending, pending) != pending
    }

    /// Whether the window keeps the accounts on screen whatever the core's list says.
    pub(crate) fn holds_accounts(&self) -> bool {
        self.removal_pending || self.sign_in_over_accounts
    }

    /// `Session` shows the accounts, or not.
    pub(crate) fn shown(&mut self, accounts: bool) {
        self.accounts_on_screen = accounts;
    }
}

/// The user's settings as the interface has them.
///
/// Nobody but the interface changes them, so what it chose counts at once, and what the core
/// answers while more choices are on their way (a pane being dragged) is older than them.
#[derive(Debug)]
struct Kept {
    settings: Settings,
    /// Changes the core has not answered yet.
    sent: u32,
}

impl Kept {
    fn new(settings: Settings) -> Self {
        Self { settings, sent: 0 }
    }

    /// Makes one change; false when it changes nothing.
    fn change(&mut self, change: SettingChange) -> bool {
        let next = self.settings.after(change);
        if next == self.settings {
            return false;
        }
        self.settings = next;
        self.sent += 1;
        true
    }

    /// The core says what the settings are; true when that is news.
    fn told(&mut self, settings: Settings) -> bool {
        self.sent = self.sent.saturating_sub(1);
        self.sent == 0 && std::mem::replace(&mut self.settings, settings) != settings
    }
}

#[derive(Default)]
struct Hub {
    shared: Shared,
    kept: Option<Kept>,
    /// The list the folder pane opened last, for a `Messages` that comes later.
    opened: Option<ListScope>,
    /// What the list has selected, for a `Reading` that comes later.
    selection: Selection,
    /// What is read in place of that: a result, while a search is shown over the list.
    instead: Option<Selection>,
    /// The result that is chosen, as commands take it: before it is read, and when there is nothing of it
    /// to read.
    result: Option<(MessageId, SelectionFacts)>,
    /// The number of the last search, for a `Search` that comes later.
    last_search: u64,
    /// What stands where in the main window, and where a message is read.
    room: Room,
    /// The two days the search is between, for `SearchDates`.
    search_dates: Option<(Day, Day)>,
    /// The same for a search among the events.
    event_dates: Option<(Day, Day)>,
    sessions: Vec<CxxQtThread<Session>>,
    sign_ins: Vec<CxxQtThread<SignIn>>,
    folders: Vec<CxxQtThread<Folders>>,
    messages: Vec<CxxQtThread<Messages>>,
    statuses: Vec<CxxQtThread<MailStatus>>,
    commands: Vec<CxxQtThread<Commands>>,
    main_views: Vec<CxxQtThread<MainView>>,
    readings: Vec<CxxQtThread<Reading>>,
    /// Those of the windows of single messages.
    window_readings: Vec<CxxQtThread<Reading>>,
    open_messages: Vec<CxxQtThread<OpenMessages>>,
    draft_notes: Vec<CxxQtThread<DraftNotes>>,
    draft_protections: Vec<CxxQtThread<DraftProtection>>,
    /// The message of the window in front, when that is one of those.
    front: Option<MessageId>,
    /// What the main window does when it comes to the front, and since when that waits.
    next_in_main: Option<(CommandId, Instant)>,
    /// The main window is in front.
    main_in_front: bool,
    /// The messages that have a window, and what the core was told last of the open windows.
    windowed: Vec<MessageId>,
    windows_told: (Vec<DraftId>, Vec<MessageId>),
    toasts: Vec<CxxQtThread<Toasts>>,
    agendas: Vec<CxxQtThread<Agenda>>,
    calendar_views: Vec<CxxQtThread<CalendarView>>,
    calendar_days: Vec<CxxQtThread<CalendarDay>>,
    calendar_questions: Vec<CxxQtThread<CalendarQuestion>>,
    calendar_settings: Vec<CxxQtThread<CalendarSettings>>,
    calendar_targets: Vec<CxxQtThread<CalendarTarget>>,
    calendar_searches: Vec<CxxQtThread<CalendarSearch>>,
    calendars: Vec<CxxQtThread<Calendars>>,
    shared_calendars: Vec<CxxQtThread<SharedCalendar>>,
    event_details: Vec<CxxQtThread<EventDetails>>,
    event_windows: Vec<CxxQtThread<EventWindows>>,
    quick_events: Vec<CxxQtThread<QuickEvent>>,
    event_forms: Vec<CxxQtThread<EventForms>>,
    event_drafts: Vec<CxxQtThread<EventDraft>>,
    event_draft_files: Vec<CxxQtThread<EventDraftFiles>>,
    event_guests: Vec<CxxQtThread<EventGuests>>,
    free_times: Vec<CxxQtThread<FreeTimes>>,
    event_suggestions: Vec<CxxQtThread<EventSuggestions>>,
    event_repeats: Vec<CxxQtThread<EventRepeat>>,
    event_words: Vec<CxxQtThread<EventWords>>,
    agenda_details: Vec<CxxQtThread<AgendaDetails>>,
    next_meetings: Vec<CxxQtThread<NextMeeting>>,
    meeting_reminders: Vec<CxxQtThread<MeetingReminder>>,
    missed_reminders: Vec<CxxQtThread<Reminders>>,
    small_months: Vec<CxxQtThread<SmallMonth>>,
    notifications: Vec<CxxQtThread<Notifications>>,
    preferences: Vec<CxxQtThread<Preferences>>,
    replies: Vec<CxxQtThread<Replies>>,
    keys: Vec<CxxQtThread<KeyPage>>,
    people_keys: Vec<CxxQtThread<PeopleKeys>>,
    searches: Vec<CxxQtThread<Search>>,
    actions: Vec<CxxQtThread<Actions>>,
    folder_pickers: Vec<CxxQtThread<FolderPicker>>,
    category_pickers: Vec<CxxQtThread<CategoryPicker>>,
    message_sources: Vec<CxxQtThread<MessageSource>>,
    account_pages: Vec<CxxQtThread<AccountPage>>,
    beside_cards: Vec<CxxQtThread<BesideCard>>,
    add_accounts: Vec<CxxQtThread<AddAccount>>,
    folder_roles: Vec<CxxQtThread<FolderRoles>>,
    mail_files: Vec<CxxQtThread<MailFiles>>,
    mail_files_lists: Vec<CxxQtThread<MailFilesList>>,
    mail_savings: Vec<CxxQtThread<MailSaving>>,
    notices: Vec<CxxQtThread<Notices>>,
    meeting_proposals: Vec<CxxQtThread<MeetingProposal>>,
    command_palettes: Vec<CxxQtThread<CommandPalette>>,
    composes: Vec<CxxQtThread<Compose>>,
    drafts: Vec<CxxQtThread<Draft>>,
    recipients: Vec<CxxQtThread<Recipients>>,
    suggestions: Vec<CxxQtThread<Suggestions>>,
    chip_people: Vec<CxxQtThread<ChipPeople>>,
    draft_files: Vec<CxxQtThread<DraftFiles>>,
    outboxes: Vec<CxxQtThread<Outbox>>,
    writings: Vec<CxxQtThread<Writing>>,
    spellings: Vec<CxxQtThread<Spelling>>,
    contacts: Vec<CxxQtThread<Contacts>>,
    contacts_panes: Vec<CxxQtThread<ContactsPane>>,
    contact_details: Vec<CxxQtThread<ContactDetails>>,
    contact_forms: Vec<CxxQtThread<ContactForm>>,
    contact_groups: Vec<CxxQtThread<ContactGroups>>,
    group_people: Vec<CxxQtThread<GroupPeople>>,
    contact_twins: Vec<CxxQtThread<ContactTwins>>,
    /// The names the contacts' objects showed last.
    account_names: MailData,
    rules: Vec<CxxQtThread<Rules>>,
    rule_editors: Vec<CxxQtThread<RuleEditor>>,
}

thread_local! {
    static HUB: RefCell<Hub> = RefCell::new(Hub::default());
}

fn with<R>(f: impl FnOnce(&mut Hub) -> R) -> R {
    HUB.with(|hub| f(&mut hub.borrow_mut()))
}

/// Queues `call` to every object behind `door`, and forgets those that are gone.
fn post<T: Threading>(
    door: impl Fn(&mut Hub) -> &mut Vec<CxxQtThread<T>>,
    call: impl FnOnce(Pin<&mut T>) + Clone + Send + 'static,
) {
    let objects = with(|hub| std::mem::take(door(hub)));
    let alive: Vec<_> = objects
        .into_iter()
        .filter(|thread| thread.queue(call.clone()).is_ok())
        .collect();
    with(|hub| door(hub).extend(alive));
}

/// `Session` wants to hear when what the window keeps on screen or a setting changes.
pub(crate) fn attach_session(thread: CxxQtThread<Session>) {
    with(|hub| hub.sessions.push(thread));
}

pub(crate) fn attach_folders(thread: CxxQtThread<Folders>) {
    with(|hub| hub.folders.push(thread));
}

pub(crate) fn attach_messages(thread: CxxQtThread<Messages>) {
    with(|hub| hub.messages.push(thread));
}

pub(crate) fn attach_status(thread: CxxQtThread<MailStatus>) {
    with(|hub| hub.statuses.push(thread));
}

pub(crate) fn attach_commands(thread: CxxQtThread<Commands>) {
    with(|hub| hub.commands.push(thread));
}

pub(crate) fn attach_main_view(thread: CxxQtThread<MainView>) {
    with(|hub| hub.main_views.push(thread));
}

pub(crate) fn attach_reading(thread: CxxQtThread<Reading>) {
    with(|hub| hub.readings.push(thread));
}

pub(crate) fn attach_window_reading(thread: CxxQtThread<Reading>) {
    with(|hub| hub.window_readings.push(thread));
}

/// A screen reader began or ended.
pub(crate) fn screen_reader_changed(active: bool) {
    let tell = move |reading: Pin<&mut Reading>| reading.set_read_aloud(active);
    reading(tell);
    post(|hub| &mut hub.window_readings, tell);
}

pub(crate) fn attach_open_messages(thread: CxxQtThread<OpenMessages>) {
    with(|hub| hub.open_messages.push(thread));
}

/// Calls `OpenMessages` after the current call.
pub(crate) fn open_messages(call: impl FnOnce(Pin<&mut OpenMessages>) + Clone + Send + 'static) {
    post(|hub| &mut hub.open_messages, call);
}

/// Calls the `Reading` commands act on: that of the window in front.
pub(crate) fn reading_in_front(call: impl FnOnce(Pin<&mut Reading>) + Clone + Send + 'static) {
    let call = move |reading: Pin<&mut Reading>| {
        if reading.is_front() {
            call(reading);
        }
    };
    reading(call.clone());
    post(|hub| &mut hub.window_readings, call);
}

/// Calls the `Reading`s of the windows of single messages after the current call.
pub(crate) fn window_readings(call: impl FnOnce(Pin<&mut Reading>) + Clone + Send + 'static) {
    post(|hub| &mut hub.window_readings, call);
}

/// The longest a command waits for the main window: if the system leaves another one in front, it is not done much later.
const COMES_TO_FRONT: Duration = Duration::from_secs(5);

/// Does a command in the main window, which has just been asked to the front.
pub(crate) fn run_in_main(id: CommandId) {
    if with(|hub| hub.main_in_front) {
        super::commands::perform(id, None);
    } else {
        with(|hub| hub.next_in_main = Some((id, Instant::now())));
    }
}

/// The main window came to the front, or left it.
pub(crate) fn main_in_front(is: bool) {
    let next = with(|hub| {
        hub.main_in_front = is;
        hub.next_in_main.take_if(|_| is)
    });
    if let Some((id, since)) = next
        && since.elapsed() < COMES_TO_FRONT
    {
        super::commands::perform(id, None);
    }
}

/// The message of the window in front; none when that is the main window.
pub(crate) fn front() -> Option<MessageId> {
    with(|hub| hub.front)
}

/// Commands act on the message of this window now, or on what the main window has.
pub(crate) fn set_front(front: Option<MessageId>) {
    if with(|hub| std::mem::replace(&mut hub.front, front)) == front {
        return;
    }
    acting::with(|acting| acting.in_window = front.is_some());
    act_on_what_is_read();
    reading(Reading::front_changed);
    post(|hub| &mut hub.window_readings, Reading::front_changed);
}

/// These messages have a window now.
pub(crate) fn set_open_messages(messages: Vec<MessageId>) {
    with(|hub| hub.windowed = messages);
    tell_windows();
}

/// Tells the core what has a window, for after a crash.
pub(crate) fn tell_windows() {
    let drafts = desk::with(|desk| desk.drafts());
    let open = with(|hub| {
        let open = (drafts, hub.windowed.clone());
        (hub.windows_told != open).then(|| {
            hub.windows_told.clone_from(&open);
            open
        })
    });
    if let Some((drafts, messages)) = open {
        send(Command::App(AppCommand::WindowsOpen { drafts, messages }));
    }
}

pub(crate) fn attach_toasts(thread: CxxQtThread<Toasts>) {
    with(|hub| hub.toasts.push(thread));
}

pub(crate) fn attach_agenda(thread: CxxQtThread<Agenda>) {
    with(|hub| hub.agendas.push(thread));
}

pub(crate) fn attach_calendar_view(thread: CxxQtThread<CalendarView>) {
    with(|hub| hub.calendar_views.push(thread));
}

pub(crate) fn attach_calendar_day(thread: CxxQtThread<CalendarDay>) {
    with(|hub| hub.calendar_days.push(thread));
}

pub(crate) fn attach_calendar_question(thread: CxxQtThread<CalendarQuestion>) {
    with(|hub| hub.calendar_questions.push(thread));
}

pub(crate) fn attach_calendar_settings(thread: CxxQtThread<CalendarSettings>) {
    with(|hub| hub.calendar_settings.push(thread));
}

pub(crate) fn attach_calendar_search(thread: CxxQtThread<CalendarSearch>) {
    with(|hub| hub.calendar_searches.push(thread));
}

pub(crate) fn attach_calendar_target(thread: CxxQtThread<CalendarTarget>) {
    with(|hub| hub.calendar_targets.push(thread));
}

pub(crate) fn attach_calendars(thread: CxxQtThread<Calendars>) {
    with(|hub| hub.calendars.push(thread));
}

pub(crate) fn attach_shared_calendar(thread: CxxQtThread<SharedCalendar>) {
    with(|hub| hub.shared_calendars.push(thread));
}

/// Calls `SharedCalendar` after the current call.
pub(crate) fn shared_calendar(
    call: impl FnOnce(Pin<&mut SharedCalendar>) + Clone + Send + 'static,
) {
    post(|hub| &mut hub.shared_calendars, call);
}

pub(crate) fn attach_sign_in(thread: CxxQtThread<SignIn>) {
    with(|hub| hub.sign_ins.push(thread));
}

/// Calls `SignIn` after the current call.
pub(crate) fn sign_in(call: impl FnOnce(Pin<&mut SignIn>) + Clone + Send + 'static) {
    post(|hub| &mut hub.sign_ins, call);
}

pub(crate) fn attach_event_details(thread: CxxQtThread<EventDetails>) {
    with(|hub| hub.event_details.push(thread));
}

pub(crate) fn attach_event_windows(thread: CxxQtThread<EventWindows>) {
    with(|hub| hub.event_windows.push(thread));
}

pub(crate) fn attach_quick_event(thread: CxxQtThread<QuickEvent>) {
    with(|hub| hub.quick_events.push(thread));
}

pub(crate) fn attach_event_forms(thread: CxxQtThread<EventForms>) {
    with(|hub| hub.event_forms.push(thread));
}

pub(crate) fn attach_event_draft(thread: CxxQtThread<EventDraft>) {
    with(|hub| hub.event_drafts.push(thread));
}

/// Registers an `EventDraftFiles`.
pub(crate) fn attach_event_draft_files(thread: CxxQtThread<EventDraftFiles>) {
    with(|hub| hub.event_draft_files.push(thread));
}

pub(crate) fn attach_event_guests(thread: CxxQtThread<EventGuests>) {
    with(|hub| hub.event_guests.push(thread));
}

pub(crate) fn attach_free_times(thread: CxxQtThread<FreeTimes>) {
    with(|hub| hub.free_times.push(thread));
}

pub(crate) fn attach_event_suggestions(thread: CxxQtThread<EventSuggestions>) {
    with(|hub| hub.event_suggestions.push(thread));
}

pub(crate) fn attach_event_repeat(thread: CxxQtThread<EventRepeat>) {
    with(|hub| hub.event_repeats.push(thread));
}

pub(crate) fn attach_event_words(thread: CxxQtThread<EventWords>) {
    with(|hub| hub.event_words.push(thread));
}

pub(crate) fn attach_agenda_details(thread: CxxQtThread<AgendaDetails>) {
    with(|hub| hub.agenda_details.push(thread));
}

pub(crate) fn attach_next_meeting(thread: CxxQtThread<NextMeeting>) {
    with(|hub| hub.next_meetings.push(thread));
}

pub(crate) fn attach_meeting_reminder(thread: CxxQtThread<MeetingReminder>) {
    with(|hub| hub.meeting_reminders.push(thread));
}

pub(crate) fn attach_reminders(thread: CxxQtThread<Reminders>) {
    with(|hub| hub.missed_reminders.push(thread));
}

pub(crate) fn attach_small_month(thread: CxxQtThread<SmallMonth>) {
    with(|hub| hub.small_months.push(thread));
}

pub(crate) fn attach_notifications(thread: CxxQtThread<Notifications>) {
    with(|hub| hub.notifications.push(thread));
}

pub(crate) fn attach_preferences(thread: CxxQtThread<Preferences>) {
    with(|hub| hub.preferences.push(thread));
}

pub(crate) fn attach_replies(thread: CxxQtThread<Replies>) {
    with(|hub| hub.replies.push(thread));
}

/// Queues `call` to `Replies`.
pub(crate) fn replies(call: impl FnOnce(Pin<&mut Replies>) + Clone + Send + 'static) {
    post(|hub| &mut hub.replies, call);
}

pub(crate) fn attach_keys(thread: CxxQtThread<KeyPage>) {
    with(|hub| hub.keys.push(thread));
}

/// Queues `call` to `KeyPage`.
pub(crate) fn keys(call: impl FnOnce(Pin<&mut KeyPage>) + Clone + Send + 'static) {
    post(|hub| &mut hub.keys, call);
}

pub(crate) fn attach_people_keys(thread: CxxQtThread<PeopleKeys>) {
    with(|hub| hub.people_keys.push(thread));
}

/// Queues `call` to `PeopleKeys`.
pub(crate) fn people_keys(call: impl FnOnce(Pin<&mut PeopleKeys>) + Clone + Send + 'static) {
    post(|hub| &mut hub.people_keys, call);
}

pub(crate) fn attach_search(thread: CxxQtThread<Search>) {
    with(|hub| hub.searches.push(thread));
}

/// Calls `Search` after the current call.
pub(crate) fn search(call: impl FnOnce(Pin<&mut Search>) + Clone + Send + 'static) {
    post(|hub| &mut hub.searches, call);
}

pub(crate) fn attach_actions(thread: CxxQtThread<Actions>) {
    with(|hub| hub.actions.push(thread));
}

pub(crate) fn attach_meeting_proposal(thread: CxxQtThread<MeetingProposal>) {
    with(|hub| hub.meeting_proposals.push(thread));
}

pub(crate) fn attach_message_source(thread: CxxQtThread<MessageSource>) {
    with(|hub| hub.message_sources.push(thread));
}

pub(crate) fn attach_account_page(thread: CxxQtThread<AccountPage>) {
    with(|hub| hub.account_pages.push(thread));
}

pub(crate) fn attach_beside_card(thread: CxxQtThread<BesideCard>) {
    with(|hub| hub.beside_cards.push(thread));
}

pub(crate) fn attach_add_account(thread: CxxQtThread<AddAccount>) {
    with(|hub| hub.add_accounts.push(thread));
}

pub(crate) fn attach_folder_roles(thread: CxxQtThread<FolderRoles>) {
    with(|hub| hub.folder_roles.push(thread));
}

pub(crate) fn attach_mail_files(thread: CxxQtThread<MailFiles>) {
    with(|hub| hub.mail_files.push(thread));
}

pub(crate) fn attach_mail_files_list(thread: CxxQtThread<MailFilesList>) {
    with(|hub| hub.mail_files_lists.push(thread));
}

pub(crate) fn attach_mail_saving(thread: CxxQtThread<MailSaving>) {
    with(|hub| hub.mail_savings.push(thread));
}

pub(crate) fn attach_notices(thread: CxxQtThread<Notices>) {
    with(|hub| hub.notices.push(thread));
}

pub(crate) fn attach_folder_picker(thread: CxxQtThread<FolderPicker>) {
    with(|hub| hub.folder_pickers.push(thread));
}

pub(crate) fn attach_category_picker(thread: CxxQtThread<CategoryPicker>) {
    with(|hub| hub.category_pickers.push(thread));
}

pub(crate) fn attach_command_palette(thread: CxxQtThread<CommandPalette>) {
    with(|hub| hub.command_palettes.push(thread));
}

pub(crate) fn attach_compose(thread: CxxQtThread<Compose>) {
    with(|hub| hub.composes.push(thread));
}

pub(crate) fn attach_draft(thread: CxxQtThread<Draft>) {
    with(|hub| hub.drafts.push(thread));
}

pub(crate) fn attach_recipients(thread: CxxQtThread<Recipients>) {
    with(|hub| hub.recipients.push(thread));
}

pub(crate) fn attach_suggestions(thread: CxxQtThread<Suggestions>) {
    with(|hub| hub.suggestions.push(thread));
}

pub(crate) fn attach_chip_people(thread: CxxQtThread<ChipPeople>) {
    with(|hub| hub.chip_people.push(thread));
}

pub(crate) fn attach_draft_files(thread: CxxQtThread<DraftFiles>) {
    with(|hub| hub.draft_files.push(thread));
}

pub(crate) fn attach_outbox(thread: CxxQtThread<Outbox>) {
    with(|hub| hub.outboxes.push(thread));
}

pub(crate) fn attach_writing(thread: CxxQtThread<Writing>) {
    with(|hub| hub.writings.push(thread));
}

/// The signatures' "Try again", after the current call.
pub(crate) fn save_signatures_again() {
    post(|hub| &mut hub.writings, Writing::save_again);
}

pub(crate) fn attach_spelling(thread: CxxQtThread<Spelling>) {
    with(|hub| hub.spellings.push(thread));
}

pub(crate) fn attach_rules(thread: CxxQtThread<Rules>) {
    with(|hub| hub.rules.push(thread));
}

/// Calls `Rules` after the current call.
pub(crate) fn rules(call: impl FnOnce(Pin<&mut Rules>) + Clone + Send + 'static) {
    post(|hub| &mut hub.rules, call);
}

pub(crate) fn attach_rule_editor(thread: CxxQtThread<RuleEditor>) {
    with(|hub| hub.rule_editors.push(thread));
}

/// Calls `RuleEditor` after the current call.
pub(crate) fn rule_editor(call: impl FnOnce(Pin<&mut RuleEditor>) + Clone + Send + 'static) {
    post(|hub| &mut hub.rule_editors, call);
}

/// Calls `Compose` after the current call.
pub(crate) fn compose(call: impl FnOnce(Pin<&mut Compose>) + Clone + Send + 'static) {
    post(|hub| &mut hub.composes, call);
}

/// Calls every `Draft` after the current call.
pub(crate) fn drafts(call: impl FnOnce(Pin<&mut Draft>) + Clone + Send + 'static) {
    post(|hub| &mut hub.drafts, call);
}

pub(crate) fn attach_draft_notes(thread: CxxQtThread<DraftNotes>) {
    with(|hub| hub.draft_notes.push(thread));
}

pub(crate) fn attach_draft_protection(thread: CxxQtThread<DraftProtection>) {
    with(|hub| hub.draft_protections.push(thread));
}

/// Calls every `DraftProtection` after the current call.
pub(crate) fn draft_protections(
    call: impl FnOnce(Pin<&mut DraftProtection>) + Clone + Send + 'static,
) {
    post(|hub| &mut hub.draft_protections, call);
}

/// What is written changed (`writing_desk`): the objects of the drafts show it.
pub(crate) fn writing_changed() {
    drafts(Draft::refresh);
    post(|hub| &mut hub.draft_notes, DraftNotes::refresh);
    draft_protections(DraftProtection::refresh);
    post(|hub| &mut hub.recipients, Recipients::refresh);
    post(|hub| &mut hub.suggestions, Suggestions::refresh);
    post(|hub| &mut hub.chip_people, ChipPeople::refresh);
    post(|hub| &mut hub.draft_files, DraftFiles::refresh);
}

/// The toast says something about a mail that was written.
pub(crate) fn tell_writing(told: Told) {
    post(
        |hub| &mut hub.toasts,
        move |toasts| toasts.tell_writing(told),
    );
}

/// A message is not being sent any more: the toast that followed it goes.
pub(crate) fn sending_over(draft: DraftId) {
    post(
        |hub| &mut hub.toasts,
        move |toasts| toasts.sending_over(draft),
    );
}

/// The outbox comes to stand in the list's place, with this message chosen or the first; the mail is
/// shown for it when the agenda is.
pub(crate) fn open_outbox(draft: Option<DraftId>) {
    search(super::search::qobject::Search::close);
    // Also when it is there already, with one of its messages open.
    change_room(Room::leave);
    set_outbox_shown(true);
    post(
        |hub| &mut hub.outboxes,
        move |outbox| outbox.set_shown(true, draft),
    );
    request(CommandId::ShowMail.id());
}

/// The outbox leaves the list's place: another list is opened, or nothing waits any more.
pub(crate) fn close_outbox() {
    if room().outbox() {
        set_outbox_shown(false);
        post(
            |hub| &mut hub.outboxes,
            |outbox| outbox.set_shown(false, None),
        );
    }
}

fn set_outbox_shown(shown: bool) {
    change_room(|room| room.set_outbox(shown));
    folders(move |folders| folders.set_outbox_shown(shown));
    status(move |status| status.set_outbox_shown(shown));
}

/// The message of the outbox that was shown has gone out, or was thrown away.
pub(crate) fn outbox_message_gone() {
    change_room(|room| room.gone(Place::Outbox));
}

/// How many messages wait to go out, and how many of them need the user.
pub(crate) fn outbox_counts(all: usize, needing: usize) {
    folders(move |folders| folders.set_outbox(all, needing));
    status(move |status| status.set_outbox(all, needing));
}

/// An account of the outbox signs in again: as from its row in the folder pane.
pub(crate) fn sign_in_again(account: AccountId) {
    actions(move |actions| actions.sign_in_again(account));
}

/// Opens a link of a mail that is written.
pub(crate) fn open_web_link(url: String) {
    let window = super::desktop::parent_window();
    send(Command::App(AppCommand::OpenLink { url, window }));
}

/// Calls `Actions` after the current call.
pub(crate) fn actions(call: impl FnOnce(Pin<&mut Actions>) + Clone + Send + 'static) {
    post(|hub| &mut hub.actions, call);
}

/// Calls `MeetingProposal` after the current call.
pub(crate) fn meeting_proposal(
    call: impl FnOnce(Pin<&mut MeetingProposal>) + Clone + Send + 'static,
) {
    post(|hub| &mut hub.meeting_proposals, call);
}

/// Calls `AccountPage` after the current call.
pub(crate) fn account_page(call: impl FnOnce(Pin<&mut AccountPage>) + Clone + Send + 'static) {
    post(|hub| &mut hub.account_pages, call);
}

/// Calls `BesideCard` after the current call.
pub(crate) fn beside_card(call: impl FnOnce(Pin<&mut BesideCard>) + Clone + Send + 'static) {
    post(|hub| &mut hub.beside_cards, call);
}

/// Calls `AddAccount` after the current call.
pub(crate) fn add_account(call: impl FnOnce(Pin<&mut AddAccount>) + Clone + Send + 'static) {
    post(|hub| &mut hub.add_accounts, call);
}

/// Calls `FolderRoles` after the current call.
pub(crate) fn folder_roles(call: impl FnOnce(Pin<&mut FolderRoles>) + Clone + Send + 'static) {
    post(|hub| &mut hub.folder_roles, call);
}

/// Calls `MailFiles` after the current call.
pub(crate) fn mail_files(call: impl FnOnce(Pin<&mut MailFiles>) + Clone + Send + 'static) {
    post(|hub| &mut hub.mail_files, call);
}

/// The same for its lists.
pub(crate) fn mail_files_lists(
    call: impl FnOnce(Pin<&mut MailFilesList>) + Clone + Send + 'static,
) {
    post(|hub| &mut hub.mail_files_lists, call);
}

/// Calls `MailSaving` after the current call.
pub(crate) fn mail_savings(call: impl FnOnce(Pin<&mut MailSaving>) + Clone + Send + 'static) {
    post(|hub| &mut hub.mail_savings, call);
}

/// Calls `Notices` after the current call.
pub(crate) fn notices(call: impl FnOnce(Pin<&mut Notices>) + Clone + Send + 'static) {
    post(|hub| &mut hub.notices, call);
}

/// Calls `MessageSource` after the current call.
pub(crate) fn message_source(call: impl FnOnce(Pin<&mut MessageSource>) + Clone + Send + 'static) {
    post(|hub| &mut hub.message_sources, call);
}

/// Calls `FolderPicker` after the current call.
pub(crate) fn folder_picker(call: impl FnOnce(Pin<&mut FolderPicker>) + Clone + Send + 'static) {
    post(|hub| &mut hub.folder_pickers, call);
}

/// Calls `CategoryPicker` after the current call.
pub(crate) fn category_picker(
    call: impl FnOnce(Pin<&mut CategoryPicker>) + Clone + Send + 'static,
) {
    post(|hub| &mut hub.category_pickers, call);
}

pub(crate) fn attach_contacts(thread: CxxQtThread<Contacts>) {
    with(|hub| hub.contacts.push(thread));
}

/// Calls `Contacts` after the current call.
pub(crate) fn contacts(call: impl FnOnce(Pin<&mut Contacts>) + Clone + Send + 'static) {
    post(|hub| &mut hub.contacts, call);
}

pub(crate) fn attach_contacts_pane(thread: CxxQtThread<ContactsPane>) {
    with(|hub| hub.contacts_panes.push(thread));
}

/// Calls `ContactsPane` after the current call.
pub(crate) fn contacts_pane(call: impl FnOnce(Pin<&mut ContactsPane>) + Clone + Send + 'static) {
    post(|hub| &mut hub.contacts_panes, call);
}

pub(crate) fn attach_contact_details(thread: CxxQtThread<ContactDetails>) {
    with(|hub| hub.contact_details.push(thread));
}

/// Calls `ContactDetails` after the current call.
pub(crate) fn contact_details(
    call: impl FnOnce(Pin<&mut ContactDetails>) + Clone + Send + 'static,
) {
    post(|hub| &mut hub.contact_details, call);
}

pub(crate) fn attach_contact_form(thread: CxxQtThread<ContactForm>) {
    with(|hub| hub.contact_forms.push(thread));
}

/// Calls `ContactForm` after the current call.
pub(crate) fn contact_form(call: impl FnOnce(Pin<&mut ContactForm>) + Clone + Send + 'static) {
    post(|hub| &mut hub.contact_forms, call);
}

pub(crate) fn attach_contact_groups(thread: CxxQtThread<ContactGroups>) {
    with(|hub| hub.contact_groups.push(thread));
}

/// Calls `ContactGroups` after the current call.
pub(crate) fn contact_groups(call: impl FnOnce(Pin<&mut ContactGroups>) + Clone + Send + 'static) {
    post(|hub| &mut hub.contact_groups, call);
}

pub(crate) fn attach_group_people(thread: CxxQtThread<GroupPeople>) {
    with(|hub| hub.group_people.push(thread));
}

/// Calls `GroupPeople` after the current call.
pub(crate) fn group_people(call: impl FnOnce(Pin<&mut GroupPeople>) + Clone + Send + 'static) {
    post(|hub| &mut hub.group_people, call);
}

pub(crate) fn attach_contact_twins(thread: CxxQtThread<ContactTwins>) {
    with(|hub| hub.contact_twins.push(thread));
}

/// Calls `ContactTwins` after the current call.
pub(crate) fn contact_twins(call: impl FnOnce(Pin<&mut ContactTwins>) + Clone + Send + 'static) {
    post(|hub| &mut hub.contact_twins, call);
}

/// What the actions go by changed (`acting`): what shows it is written again.
pub(crate) fn acting_changed() {
    commands(Commands::refresh);
    actions(Actions::refresh);
    category_picker(CategoryPicker::refresh);
    rule_editor(RuleEditor::refresh);
    // The accounts' names stand on every page of the contacts.
    let names = acting::with(|acting| acting.data.names());
    if with(|hub| std::mem::replace(&mut hub.account_names, names.clone()) != names) {
        contacts(Contacts::refresh);
        contacts_pane(ContactsPane::refresh);
        contact_details(ContactDetails::refresh);
        contact_form(ContactForm::refresh);
        contact_groups(ContactGroups::refresh);
        contact_twins(ContactTwins::refresh);
    }
}

/// A folder's name is typed, in its row of the folder pane.
pub(crate) fn name_folder(naming: Naming) {
    actions(move |actions| actions.name_folder(naming));
}

/// Opens a folder from the picker, the palette or a menu, and the mail when the agenda is shown.
pub(crate) fn go_to_folder(folder: FolderId) {
    folders(move |folders| folders.show_folder(folder));
    request(CommandId::ShowMail.id());
}

/// Opens a label's list, and shows its row when it has one.
pub(crate) fn go_to_label(label: LabelId) {
    folders(move |folders| folders.show_label(label));
    request(CommandId::ShowMail.id());
}

/// Opens an account's Inbox.
pub(crate) fn go_to_account(account: AccountId) {
    folders(move |folders| folders.go_to_account(account));
    request(CommandId::ShowMail.id());
}

/// The window does this command.
pub(crate) fn request(id: &'static str) {
    commands(move |commands| commands.request(id));
}

/// Presses the button of the toast.
pub(crate) fn undo_toast() {
    post(|hub| &mut hub.toasts, Toasts::act);
}

/// The toast says something that nobody may miss, in its turn; `seen` is sent once the user is done with it.
pub(crate) fn tell_in_turn(notice: Notice, seen: Option<Command>) {
    post(
        |hub| &mut hub.toasts,
        move |toasts| toasts.tell_in_turn(notice, seen),
    );
}

/// The same, with a second button before its first.
pub(crate) fn tell_both_in_turn(notice: Notice, second: (&'static str, Offer)) {
    post(
        |hub| &mut hub.toasts,
        move |toasts| toasts.tell_both_in_turn(notice, second),
    );
}

/// The toast says something, and has a second button before its first.
pub(crate) fn tell_with(notice: Notice, second: Option<(&'static str, Offer)>) {
    post(
        |hub| &mut hub.toasts,
        move |toasts| toasts.tell_with(notice, second),
    );
}

/// The toast says how far something is, which may just `begin`.
pub(crate) fn tell_progress(notice: Notice, begins: bool) {
    post(
        |hub| &mut hub.toasts,
        move |toasts| toasts.tell_progress(notice, begins),
    );
}

/// It is over, and nothing is said about it.
pub(crate) fn progress_over() {
    post(|hub| &mut hub.toasts, Toasts::progress_over);
}

/// Calls `Agenda` after the current call.
pub(crate) fn agenda(call: impl FnOnce(Pin<&mut Agenda>) + Clone + Send + 'static) {
    post(|hub| &mut hub.agendas, call);
}

/// Calls `CalendarView` after the current call.
pub(crate) fn calendar_view(call: impl FnOnce(Pin<&mut CalendarView>) + Clone + Send + 'static) {
    post(|hub| &mut hub.calendar_views, call);
}

/// Calls `CalendarDay` after the current call.
pub(crate) fn calendar_day(call: impl FnOnce(Pin<&mut CalendarDay>) + Clone + Send + 'static) {
    post(|hub| &mut hub.calendar_days, call);
}

/// Calls `CalendarQuestion` after the current call.
pub(crate) fn calendar_question(
    call: impl FnOnce(Pin<&mut CalendarQuestion>) + Clone + Send + 'static,
) {
    post(|hub| &mut hub.calendar_questions, call);
}

/// Calls `CalendarTarget` after the current call.
pub(crate) fn calendar_target(
    call: impl FnOnce(Pin<&mut CalendarTarget>) + Clone + Send + 'static,
) {
    post(|hub| &mut hub.calendar_targets, call);
}

/// Calls `CalendarSearch` after the current call.
pub(crate) fn calendar_search(
    call: impl FnOnce(Pin<&mut CalendarSearch>) + Clone + Send + 'static,
) {
    post(|hub| &mut hub.calendar_searches, call);
}

/// Calls `Calendars` after the current call.
pub(crate) fn calendars(call: impl FnOnce(Pin<&mut Calendars>) + Clone + Send + 'static) {
    post(|hub| &mut hub.calendars, call);
}

/// Calls every `EventDetails` after the current call: that of the quick look and those of the windows.
pub(crate) fn event_details(call: impl FnOnce(Pin<&mut EventDetails>) + Clone + Send + 'static) {
    post(|hub| &mut hub.event_details, call);
}

/// Calls `EventWindows` after the current call.
pub(crate) fn event_windows(call: impl FnOnce(Pin<&mut EventWindows>) + Clone + Send + 'static) {
    post(|hub| &mut hub.event_windows, call);
}

/// Calls `QuickEvent` after the current call.
pub(crate) fn quick_event(call: impl FnOnce(Pin<&mut QuickEvent>) + Clone + Send + 'static) {
    post(|hub| &mut hub.quick_events, call);
}

/// Calls `EventForms` after the current call.
pub(crate) fn event_forms(call: impl FnOnce(Pin<&mut EventForms>) + Clone + Send + 'static) {
    post(|hub| &mut hub.event_forms, call);
}

/// Calls every `EventDraft` after the current call.
pub(crate) fn event_drafts(call: impl FnOnce(Pin<&mut EventDraft>) + Clone + Send + 'static) {
    post(|hub| &mut hub.event_drafts, call);
}

/// Calls every `EventWords` after the current call.
pub(crate) fn event_words(call: impl FnOnce(Pin<&mut EventWords>) + Clone + Send + 'static) {
    post(|hub| &mut hub.event_words, call);
}

/// What stands in the forms of events changed (`event_desk`): their objects show it.
pub(crate) fn event_written() {
    event_drafts(EventDraft::refresh);
    event_words(EventWords::refresh);
    post(|hub| &mut hub.event_draft_files, EventDraftFiles::refresh);
    post(|hub| &mut hub.event_guests, EventGuests::refresh);
    post(|hub| &mut hub.event_repeats, EventRepeat::refresh);
    post(|hub| &mut hub.free_times, FreeTimes::refresh);
    post(|hub| &mut hub.event_suggestions, EventSuggestions::refresh);
}

/// The toast of a change in the calendar that can be taken back; `starts` for its first words.
pub(crate) fn tell_step(
    step: i64,
    notice: Notice,
    second: Option<(&'static str, Offer)>,
    starts: bool,
) {
    post(
        |hub| &mut hub.toasts,
        move |toasts| toasts.tell_step(step, notice, second, starts),
    );
}

/// That change can't be taken back any more, or was.
pub(crate) fn step_over(step: i64) {
    post(|hub| &mut hub.toasts, move |toasts| toasts.step_over(step));
}

/// Calls `AgendaDetails` after the current call.
pub(crate) fn agenda_details(call: impl FnOnce(Pin<&mut AgendaDetails>) + Clone + Send + 'static) {
    post(|hub| &mut hub.agenda_details, call);
}

/// Calls `Notifications` after the current call.
pub(crate) fn notifications(call: impl FnOnce(Pin<&mut Notifications>) + Clone + Send + 'static) {
    post(|hub| &mut hub.notifications, call);
}

/// The next minute: the agenda, its details, what was found among the events, the small month, the card and the reminders write their times again.
pub(crate) fn agenda_minute() {
    agenda(Agenda::minute);
    agenda_details(AgendaDetails::minute);
    calendar_view(CalendarView::minute);
    event_details(EventDetails::minute);
    calendar_search(CalendarSearch::minute);
    post(|hub| &mut hub.small_months, SmallMonth::minute);
    post(|hub| &mut hub.next_meetings, NextMeeting::minute);
    post(|hub| &mut hub.meeting_reminders, MeetingReminder::minute);
    post(|hub| &mut hub.missed_reminders, Reminders::minute);
    notifications(Notifications::minute);
}

/// Runs a command as its key does, after the current call.
pub(crate) fn run_command(id: &'static str) {
    commands(move |commands| commands.run(&QString::from(id)));
}

/// Calls `Folders` after the current call.
pub(crate) fn folders(call: impl FnOnce(Pin<&mut Folders>) + Clone + Send + 'static) {
    post(|hub| &mut hub.folders, call);
}

/// Calls `Messages` after the current call.
pub(crate) fn messages(call: impl FnOnce(Pin<&mut Messages>) + Clone + Send + 'static) {
    post(|hub| &mut hub.messages, call);
}

/// Calls `MailStatus` after the current call.
pub(crate) fn status(call: impl FnOnce(Pin<&mut MailStatus>) + Clone + Send + 'static) {
    post(|hub| &mut hub.statuses, call);
}

/// Calls `Commands` after the current call.
pub(crate) fn commands(call: impl FnOnce(Pin<&mut Commands>) + Clone + Send + 'static) {
    post(|hub| &mut hub.commands, call);
}

/// A page is shown without pictures there was no room for, or with all of them.
pub(crate) fn pictures_missing(page: String, missing: Missing) {
    let tell = move |reading: Pin<&mut Reading>| {
        reading.with(|view| view.pictures_missing(&page, missing));
    };
    reading(tell.clone());
    post(|hub| &mut hub.window_readings, tell);
}

/// Calls `Reading` after the current call.
pub(crate) fn reading(call: impl FnOnce(Pin<&mut Reading>) + Clone + Send + 'static) {
    post(|hub| &mut hub.readings, call);
}

/// The toast says something.
pub(crate) fn tell(notice: Notice) {
    post(|hub| &mut hub.toasts, move |toasts| toasts.tell(notice));
}

/// The list has something else selected. It is not shown while a result is read in its place.
pub(crate) fn select(selection: Selection) {
    let shown = with(|hub| {
        hub.selection.clone_from(&selection);
        hub.instead.is_none()
    });
    if selection.target.is_none() {
        // Nothing is left to be read in the list's place.
        change_room(|room| room.gone(Place::List));
    }
    if shown {
        read_now(selection);
    }
}

/// What is selected is read, in the reading pane or where it was opened; without either it is only chosen,
/// and nothing is read. A reply that is written there belongs to what was read, and leaves with it.
fn read_now(selection: Selection) {
    let target = selection.target.clone();
    if front().is_none() {
        acting::with(|acting| acting.reading.clone_from(&target));
    }
    let reads = with(|hub| {
        hub.room.follow(target.as_ref());
        hub.room.reads()
    });
    let selection = if reads {
        selection
    } else {
        Selection::default()
    };
    run(|desk| desk.read(selection.target.clone()));
    reading(move |reading| reading.select(selection));
}

/// What stands where in the main window, and where a message is read.
pub(crate) fn room() -> Room {
    with(|hub| {
        kept(hub);
        hub.room.clone()
    })
}

fn change_room(change: impl FnOnce(&mut Room)) {
    let (before, now) = with(|hub| {
        kept(hub);
        let before = hub.room.clone();
        change(&mut hub.room);
        (before, hub.room.clone())
    });
    if before == now {
        return;
    }
    if (before.beside(), before.opened()) != (now.beside(), now.opened()) {
        tracing::debug!(
            beside = now.beside(),
            opened = now.opened(),
            "where a message is read"
        );
    }
    tell_room(&now);
    let (one_pane, opened) = (now.one_pane(), now.opened());
    status(move |status| status.show_room(one_pane, opened));
    if before.reads() != now.reads() {
        read_now(selection());
    }
    post(|hub| &mut hub.main_views, MainView::refresh);
    acting_changed();
}

fn tell_room(room: &Room) {
    acting::with(|acting| {
        acting.place = room.place();
        acting.agenda = room.agenda();
        acting.contacts = room.contacts();
        acting.in_place = !room.beside();
        acting.one_pane = room.one_pane();
    });
}

/// The window has room for one pane only, or for more again; the keyboard is on the message, or is not.
pub(crate) fn set_one_pane(one_pane: bool, on_message: bool) {
    let stays = on_message || writes_in_the_pane();
    change_room(|room| room.set_one_pane(one_pane, stays));
}

fn writes_in_the_pane() -> bool {
    desk::with(|desk| desk.inline().is_some())
}

/// A row was clicked, or Enter pressed on it: without the reading pane its message opens in the list's
/// place.
pub(crate) fn open_in_place() {
    let anything = with(|hub| {
        hub.room.place() != Place::List || {
            let shown = hub.instead.as_ref().unwrap_or(&hub.selection);
            shown.target.is_some()
        }
    });
    if anything {
        change_room(Room::open);
    }
}

/// Back from the message to the list.
pub(crate) fn back_to_list() {
    change_room(Room::back);
}

/// Whether this command waits: without the reading pane an answer opens its message first, and which one
/// is the newest of a conversation is only known when that is read.
pub(crate) fn opens_first(id: CommandId) -> bool {
    let answers = matches!(id, CommandId::Reply | CommandId::ReplyAll);
    if !(answers || matches!(id, CommandId::Forward | CommandId::OpenWindow)) || front().is_some() {
        return false;
    }
    let (runs, target, known) = acting::with(|acting| {
        let runs = acting.in_place && ready(id, acting);
        (runs, acting.reading.clone(), acting.to_answer().is_some())
    });
    let Some(target) = target.filter(|_| runs) else {
        return false;
    };
    change_room(|room| {
        if answers {
            room.open();
        }
        if !known {
            room.wait(target, id);
        }
    });
    !known
}

/// The newest message of what is read is known: a command may have waited for it.
pub(crate) fn newest_known(target: &ReadingTarget) {
    if let Some(id) = with(|hub| hub.room.known(target)) {
        perform(id, None);
        change_room(Room::done);
    }
}

/// A result is read, in place of what the list has selected.
pub(crate) fn read_instead(selection: Selection) {
    with(|hub| {
        hub.instead = Some(selection.clone());
        let read = selection.target.as_ref();
        hub.result
            .take_if(|(message, _)| read != Some(&ReadingTarget::Message(*message)));
    });
    act_on_what_is_read();
    if selection.target.is_none() && selection.fetching.is_none() {
        change_room(|room| room.gone(Place::Results));
    }
    read_now(selection);
}

/// What the main window reads is gone altogether, with its account: a result leaves nothing to look at, while
/// the list says itself what comes after.
pub(crate) fn read_is_gone() {
    if room().place() == Place::Results && with(|hub| hub.instead.is_some()) {
        with(|hub| hub.result = None);
        read_instead(Selection::default());
    }
}

/// A result is chosen: commands are about it from now on, whenever it is read.
pub(crate) fn act_on_result(message: MessageId, known: SelectionFacts) {
    with(|hub| hub.result = Some((message, known)));
    act_on_what_is_read();
}

/// Commands act on the message of the window in front, else on the result that is chosen or read, else on
/// what the list has selected.
fn act_on_what_is_read() {
    let (another, read) = with(|hub| {
        let shown = hub.instead.as_ref().unwrap_or(&hub.selection);
        let read = match hub.front {
            Some(message) => Some(ReadingTarget::Message(message)),
            None => match &hub.result {
                // Nothing is read of a draft that only this computer has.
                Some((message, known)) => {
                    (known.messages > 0).then_some(ReadingTarget::Message(*message))
                }
                None => shown.target.clone(),
            },
        };
        let result = |selection: &Selection| match selection.target {
            Some(ReadingTarget::Message(message)) => Read::Message(message),
            _ => Read::Nothing,
        };
        let another = match hub.front {
            Some(message) => Read::Message(message),
            None => match &hub.result {
                Some((message, known)) => Read::Result(*message, known.clone()),
                None => hub.instead.as_ref().map_or(Read::Selected, result),
            },
        };
        (another, read)
    });
    acting::with(|acting| acting.reading = read);
    act_on_another(another);
}

/// Something was sent to be done to the selection: the core is asked what is so after that.
pub(crate) fn ask_about_selection() {
    if let Some((request, selection)) = acting::with(acting::Acting::ask_again) {
        send(act(ActionCommand::DescribeSelection { request, selection }));
    }
}

/// Has commands act on another message than the list's selection, or on that again.
fn act_on_another(read: Read) {
    let asked = acting::with(|acting| {
        let request = acting.choose_instead(read)?;
        Some((request, acting.selection()?))
    });
    if let Some((request, selection)) = asked {
        send(act(ActionCommand::DescribeSelection { request, selection }));
    }
    acting_changed();
}

/// The search is over: what the list has selected is read again.
pub(crate) fn give_reading_back() {
    change_room(Room::leave);
    let (chosen, back) = with(|hub| {
        let chosen = hub.result.take().is_some();
        (chosen, hub.instead.take().map(|_| hub.selection.clone()))
    });
    if chosen || back.is_some() {
        act_on_what_is_read();
    }
    if let Some(selection) = back {
        read_now(selection);
    }
}

/// What is read: a result, or what the list has selected.
pub(crate) fn selection() -> Selection {
    with(|hub| {
        let shown = hub.instead.as_ref().unwrap_or(&hub.selection);
        shown.clone()
    })
}

/// The folder pane opens a list; a search that stands over it is over.
pub(crate) fn open_list(scope: ListScope) {
    change_room(Room::leave);
    with(|hub| hub.opened = Some(scope));
    close_outbox();
    search(move |search| search.list_opened(scope));
    messages(move |messages| messages.open(scope));
}

/// Shows a message from outside the list, over which no search stands then.
pub(crate) fn open_message(message: MessageId) {
    search(super::search::qobject::Search::close);
    close_outbox();
    messages(move |messages| {
        messages.open_message(message);
        open_in_place();
    });
}

/// The next message of what stands in the list's place, or the one before; the next person among the contacts.
pub(crate) fn step(step: isize) {
    if room().contacts() {
        contacts(move |contacts| contacts.step(step));
        return;
    }
    match room().place() {
        Place::Results => search(move |search| search.step(step)),
        Place::Outbox => post(|hub| &mut hub.outboxes, move |outbox| outbox.step(step)),
        Place::List => messages(move |messages| messages.step(step)),
    }
}

/// The number of the last search.
pub(crate) fn last_search() -> u64 {
    with(|hub| hub.last_search)
}

/// `Search` asks the core this: its numbers go on rising with the next object.
pub(crate) fn searched(command: &SearchCommand) {
    if let SearchCommand::Search(request) = command {
        with(|hub| hub.last_search = request.id.0);
    }
}

/// The results came to stand in the list's place, or left it.
pub(crate) fn set_searching(searching: bool) {
    change_room(|room| room.set_results(searching));
}

/// The agenda came to stand in the list's place, or left it.
pub(crate) fn set_agenda_shown(shown: bool) {
    change_room(|room| room.set_agenda(shown));
}

/// The contacts came to stand in the list's place, or left it.
pub(crate) fn set_contacts_shown(shown: bool) {
    change_room(|room| room.set_contacts(shown));
}

/// The days the search is between, for "Between two dates…".
pub(crate) fn set_search_dates(dates: Option<(Day, Day)>) {
    with(|hub| hub.search_dates = dates);
}

pub(crate) fn search_dates() -> Option<(Day, Day)> {
    with(|hub| hub.search_dates)
}

/// The two days a search among the events is between, or none.
pub(crate) fn set_event_dates(dates: Option<(Day, Day)>) {
    with(|hub| hub.event_dates = dates);
}

pub(crate) fn event_dates() -> Option<(Day, Day)> {
    with(|hub| hub.event_dates)
}

/// The list opened last.
pub(crate) fn opened_list() -> Option<ListScope> {
    with(|hub| hub.opened)
}

/// The user's settings as they are now.
pub(crate) fn settings() -> Settings {
    with(|hub| kept(hub).settings)
}

fn kept(hub: &mut Hub) -> &mut Kept {
    hub.kept.get_or_insert_with(|| {
        let settings = context::get().map(|context| context.settings);
        let settings = settings.unwrap_or_default();
        hub.room = Room::new(settings.reading_pane_shown);
        tell_room(&hub.room);
        Kept::new(settings)
    })
}

/// The user changes a setting: it counts at once, and the core keeps it.
pub(crate) fn change_setting(change: SettingChange) {
    if with(|hub| kept(hub).change(change)) {
        send(Command::ChangeSetting(change));
        tell_settings();
    }
}

/// The core says what the settings are.
pub(crate) fn settings_told(settings: Settings) {
    if with(|hub| kept(hub).told(settings)) {
        tell_settings();
    }
}

fn tell_settings() {
    let pane = settings().reading_pane_shown;
    let stays = writes_in_the_pane();
    change_room(|room| room.set_pane(pane, stays));
    post(|hub| &mut hub.sessions, Session::refresh_settings);
    post(|hub| &mut hub.main_views, MainView::refresh);
    messages(Messages::refresh_settings);
    contacts(Contacts::refresh);
    reading(Reading::refresh_settings);
    post(|hub| &mut hub.window_readings, Reading::refresh_settings);
    notifications(Notifications::refresh_settings);
    post(|hub| &mut hub.preferences, Preferences::refresh_settings);
    post(
        |hub| &mut hub.calendar_settings,
        CalendarSettings::refresh_settings,
    );
    post(|hub| &mut hub.writings, Writing::refresh_settings);
    post(|hub| &mut hub.spellings, Spelling::refresh_settings);
    post(|hub| &mut hub.keys, KeyPage::refresh_settings);
}

/// Reads the shared state.
pub(crate) fn read<R>(f: impl FnOnce(&Shared) -> R) -> R {
    with(|hub| f(&hub.shared))
}

/// Changes the shared state; when `f` says that changed what the window shows, `Session` works
/// it out again after the current call.
pub(crate) fn change(f: impl FnOnce(&mut Shared) -> bool) {
    if with(|hub| f(&mut hub.shared)) {
        post(|hub| &mut hub.sessions, Session::refresh_screen);
    }
}

#[cfg(test)]
mod tests {
    use my_mail_core::{AccountKind, AccountSummary, Command, ParentWindow};

    use super::*;
    use crate::bridge::sign_in_view::{Start, organisation};

    fn summary() -> AccountSummary {
        AccountSummary {
            id: AccountId::random(),
            display_name: "Alex Morgan".to_owned(),
            address: "alex.morgan@example.com".to_owned(),
            initials: "AM".to_owned(),
            kind: AccountKind::WorkOrSchool,
            server: None,
            own_registration: false,
            needs_sign_in: true,
        }
    }

    #[test]
    fn a_choice_counts_at_once_and_older_answers_do_not() {
        let mut kept = Kept::new(Settings::default());
        assert!(!kept.change(SettingChange::Previews(true)), "it is so");
        assert!(kept.change(SettingChange::FolderPaneWidth(Some(250))));
        let first = kept.settings;
        assert!(kept.change(SettingChange::FolderPaneWidth(Some(260))));
        // The answer to the first comes while the second is on its way.
        assert!(!kept.told(first));
        assert_eq!(kept.settings.folder_pane_width, Some(260));
        assert!(!kept.told(kept.settings), "no news");
        // Every setting reaches its place.
        for change in [
            SettingChange::ListPaneWidth(Some(400)),
            SettingChange::FolderPaneShown(false),
            SettingChange::ReadingPaneShown(false),
            SettingChange::Density(my_mail_core::Density::Compact),
            SettingChange::Previews(false),
            SettingChange::Conversations(false),
            SettingChange::Theme(my_mail_core::ThemePreference::Dark),
            SettingChange::BodyZoom(125),
            SettingChange::Notifications(false),
            SettingChange::NextMeeting(false),
            SettingChange::Reminders(false),
            SettingChange::NotificationContent(my_mail_core::NotificationContent::SenderOnly),
            SettingChange::Accent(my_mail_core::AccentPreference::Colour(
                my_mail_core::AccentColour::Graphite,
            )),
            SettingChange::TextSize(120),
            SettingChange::Motion(my_mail_core::MotionPreference::Reduced),
            SettingChange::DesktopTitleBar(true),
            SettingChange::MarkRead(my_mail_core::MarkRead::Never),
            SettingChange::AfterRemoving(my_mail_core::AfterRemoving::Previous),
            SettingChange::KeepOffline(my_mail_core::KeepOffline::OneYear),
            SettingChange::UndoSend(my_mail_core::writing::UndoWindow::Off),
        ] {
            assert!(kept.change(change), "{change:?}");
            assert!(!kept.change(change), "{change:?}");
            kept.told(kept.settings);
        }
        // What the core says by itself counts.
        assert!(kept.told(Settings::default()));
        assert_eq!(kept.settings, Settings::default());
    }

    fn command(start: &Start) -> Command {
        start.command(SignInAttempt::next(), ParentWindow::default())
    }

    #[test]
    fn try_again_before_any_start_is_ours() {
        assert_eq!(Shared::default().try_again(), Start::Ours);
    }

    #[test]
    fn try_again_after_sign_in_again_signs_the_same_account_in_again() {
        // Sign in again → the wrong account (state 11) → Try again.
        let account = summary();
        let mut shared = Shared::default();
        shared.started(SignInAttempt::next(), Start::Again(account.clone()));
        let again = shared.try_again();
        assert_eq!(again, Start::Again(account.clone()));
        assert!(matches!(
            command(&again),
            Command::SignInAgain { account: id, .. } if id == account.id
        ));
        // Trying again remembers it again.
        shared.started(SignInAttempt::next(), again);
        assert_eq!(shared.try_again(), Start::Again(account));
    }

    #[test]
    fn an_add_after_an_organisation_start_goes_back_to_ours() {
        let mut shared = Shared::default();
        let theirs = organisation("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee", "example.org")
            .expect("a checked registration");
        shared.started(SignInAttempt::next(), theirs.clone());
        assert_eq!(shared.try_again(), theirs);
        shared.started(SignInAttempt::next(), Start::Ours);
        assert_eq!(shared.try_again(), Start::Ours);
        assert!(matches!(
            command(&shared.try_again()),
            Command::StartSignIn {
                target: my_mail_core::SignInTarget::Ours,
                ..
            }
        ));
    }

    #[test]
    fn only_the_last_sign_in_is_spoken_of() {
        let (first, second) = (SignInAttempt::next(), SignInAttempt::next());
        let mut shared = Shared::default();
        shared.started(first, Start::Ours);
        assert!(shared.is_latest(first));
        shared.sign_in_over();
        assert!(shared.is_latest(first), "until there is another");
        shared.started(second, Start::Again(summary()));
        // The answer to closing the first one's card comes now.
        assert!(!shared.is_latest(first) && shared.is_latest(second));
        assert_eq!(shared.attempt(), second, "\"Cancel\" is for this one");
    }

    #[test]
    fn a_sign_in_started_over_the_accounts_keeps_them_until_it_is_over() {
        let mut shared = Shared::default();
        shared.shown(true);
        assert!(
            shared.started(SignInAttempt::next(), Start::Ours),
            "the window is told"
        );
        assert!(shared.holds_accounts());
        // The last account's toast ends meanwhile: the accounts stay.
        assert!(shared.set_removal_pending(true));
        assert!(shared.set_removal_pending(false));
        assert!(shared.holds_accounts());
        // Try again while it runs changes nothing.
        assert!(!shared.started(SignInAttempt::next(), shared.try_again()));
        assert!(shared.sign_in_over());
        assert!(!shared.holds_accounts());
        assert!(!shared.sign_in_over(), "once");
    }

    #[test]
    fn a_sign_in_from_first_start_holds_nothing() {
        let mut shared = Shared::default();
        shared.shown(false);
        assert!(!shared.started(SignInAttempt::next(), Start::Ours));
        assert!(!shared.holds_accounts());
        assert!(!shared.sign_in_over());
    }

    #[test]
    fn a_removal_holds_the_accounts_while_it_waits() {
        let mut shared = Shared::default();
        assert!(!shared.set_removal_pending(false), "no change");
        assert!(shared.set_removal_pending(true));
        assert!(shared.holds_accounts());
        assert!(!shared.set_removal_pending(true), "no change");
        assert!(shared.set_removal_pending(false));
        assert!(!shared.holds_accounts());
    }
}
