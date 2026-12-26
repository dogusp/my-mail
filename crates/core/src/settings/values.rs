//! The settings that are kept between runs, and how they are written in the settings file.
//!
//! The file is JSON that a person can read and edit, so it is read forgivingly: a value that is
//! missing or makes no sense is the default, and what this version does not know (a newer
//! version's setting) is kept as it is when the file is written again.

use std::ops::RangeInclusive;

use my_mail_compose::UndoWindow;
use serde_json::{Map, Value};

use super::{CalendarChange, CalendarSettings, SpellingLanguages, ThemePreference};
use crate::accent::AccentColour;

/// The widths a pane can have, in the interface's pixels. Far wider than any the interface
/// allows, which fits them to its window: this only keeps nonsense out.
const PANE_WIDTHS: RangeInclusive<u32> = 1..=10_000;

/// The sizes a window can have; the interface fits them to the screen.
const WINDOW_SIDES: RangeInclusive<u32> = 100..=20_000;

/// How large a window is, in the interface's pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WindowSize {
    /// Its width.
    pub width: u32,
    /// Its height.
    pub height: u32,
}

impl WindowSize {
    fn is_sane(self) -> bool {
        WINDOW_SIDES.contains(&self.width) && WINDOW_SIDES.contains(&self.height)
    }
}

/// How large a message's body can be drawn, in percent (`docs/DESIGN.md` §3.1, "Body").
const BODY_ZOOMS: RangeInclusive<u32> = 50..=200;

/// How tightly the lists are drawn (`docs/DESIGN.md` §3.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Density {
    /// Three lines a message, with an avatar.
    #[default]
    Comfortable,
    /// Two lines a message.
    Compact,
}

impl Density {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Comfortable => "comfortable",
            Self::Compact => "compact",
        }
    }
}

/// What a notification of new mail shows (`docs/DESIGN.md` §3.6): others may see the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum NotificationContent {
    /// Who it is from, the subject and the first line.
    #[default]
    Everything,
    /// Who it is from.
    SenderOnly,
    /// That there is new mail, and nothing else.
    NewMailOnly,
}

impl NotificationContent {
    const ALL: [Self; 3] = [Self::Everything, Self::SenderOnly, Self::NewMailOnly];

    const fn as_str(self) -> &'static str {
        match self {
            Self::Everything => "everything",
            Self::SenderOnly => "sender",
            Self::NewMailOnly => "new_mail",
        }
    }
}

/// Implements what a choice of words needs: every choice, and the word the file has for it.
macro_rules! words {
    ($choice:ty, [$($value:expr => $word:literal),+ $(,)?]) => {
        impl $choice {
            /// Every choice, in the order the settings list them.
            pub const ALL: &'static [Self] = &[$($value),+];

            const fn as_str(self) -> &'static str {
                // In the order of `ALL`.
                const WORDS: &[&str] = &[$($word),+];
                WORDS[self as usize]
            }

            fn from_word(word: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|choice| choice.as_str() == word)
            }
        }
    };
}

/// Where the accent colour comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AccentPreference {
    /// The desktop's accent colour, or blue when it has none.
    #[default]
    System,
    /// One of ours.
    Colour(AccentColour),
}

impl AccentPreference {
    const SYSTEM: &'static str = "system";

    const fn as_str(self) -> &'static str {
        match self {
            Self::System => Self::SYSTEM,
            Self::Colour(colour) => colour.as_str(),
        }
    }

    fn from_word(word: &str) -> Option<Self> {
        if word == Self::SYSTEM {
            return Some(Self::System);
        }
        AccentColour::from_word(word).map(Self::Colour)
    }
}

/// How much moves on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MotionPreference {
    /// As the desktop says.
    #[default]
    System,
    /// Little.
    Reduced,
    /// Everything, whatever the desktop says.
    Full,
}

words!(MotionPreference, [
    Self::System => "system",
    Self::Reduced => "reduced",
    Self::Full => "full",
]);

/// When a message that is shown counts as read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MarkRead {
    /// At once.
    #[default]
    OnOpen,
    /// After three seconds, for people who look through a list with the arrow keys.
    AfterThreeSeconds,
    /// Only when the user marks it.
    Never,
}

words!(MarkRead, [
    Self::OnOpen => "on_open",
    Self::AfterThreeSeconds => "after_three_seconds",
    Self::Never => "never",
]);

/// What is opened after the open message was archived, deleted or moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AfterRemoving {
    /// The next one: the older one, below.
    #[default]
    Next,
    /// The one above.
    Previous,
    /// Nothing.
    Nothing,
}

words!(AfterRemoving, [
    Self::Next => "next",
    Self::Previous => "previous",
    Self::Nothing => "nothing",
]);

/// How long the text and the files of mail are kept on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum KeepOffline {
    /// A month.
    OneMonth,
    /// Three months.
    #[default]
    ThreeMonths,
    /// A year.
    OneYear,
    /// For good.
    Everything,
}

words!(KeepOffline, [
    Self::OneMonth => "one_month",
    Self::ThreeMonths => "three_months",
    Self::OneYear => "one_year",
    Self::Everything => "everything",
]);

impl KeepOffline {
    /// How many months, or `None` for good.
    #[must_use]
    pub const fn months(self) -> Option<u32> {
        match self {
            Self::OneMonth => Some(1),
            Self::ThreeMonths => Some(3),
            Self::OneYear => Some(12),
            Self::Everything => None,
        }
    }
}

/// By what contacts are sorted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ContactSort {
    /// The first name.
    #[default]
    FirstName,
    /// The last name.
    LastName,
}

words!(ContactSort, [
    Self::FirstName => "first_name",
    Self::LastName => "last_name",
]);

/// The text sizes that can be chosen, in percent, and the step between them.
pub const TEXT_SIZES: RangeInclusive<u32> = 90..=150;
/// The step between two text sizes.
pub const TEXT_SIZE_STEP: u32 = 10;

fn is_text_size(percent: u32) -> bool {
    TEXT_SIZES.contains(&percent) && percent.is_multiple_of(TEXT_SIZE_STEP)
}

/// The user's settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
#[allow(clippy::struct_excessive_bools, reason = "each is a switch of its own")]
pub struct Settings {
    /// The folder pane's width as the user dragged it; `None` for the design's own.
    pub folder_pane_width: Option<u32>,
    /// The message list's width, the same way.
    pub list_pane_width: Option<u32>,
    /// Whether the folder pane is shown in a window wide enough for it.
    pub folder_pane_shown: bool,
    /// Whether the reading pane is shown beside the list in a window wide enough for it. Without it
    /// a message opens in the list's place.
    pub reading_pane_shown: bool,
    /// How tightly the lists are drawn.
    pub density: Density,
    /// Whether the message list shows the first words of each message.
    pub previews: bool,
    /// Whether the message list shows conversations
    /// ([`ListView::grouping`](my_mail_model::ListView::grouping)).
    pub conversations: bool,
    /// Whether new mail, and mail that could not be sent, is told of with a notification.
    pub notifications: bool,
    /// What a notification of new mail shows.
    pub notification_content: NotificationContent,
    /// Whether the next meeting is shown under the folders.
    pub next_meeting: bool,
    /// Whether the user is reminded of events at the time each asks for.
    pub reminders: bool,
    /// Whether the number of unread mail in the inboxes is on my-mail's icon (Windows, macOS).
    pub icon_number: bool,
    /// Light or dark.
    pub theme: ThemePreference,
    /// The accent colour.
    pub accent: AccentPreference,
    /// Whether messages with colours of their own are darkened in the dark theme.
    pub dark_messages: bool,
    /// The size of text in the whole window, in percent: one of [`TEXT_SIZES`].
    pub text_size: u32,
    /// How much moves.
    pub motion: MotionPreference,
    /// Whether the desktop draws the window's title bar.
    pub desktop_title_bar: bool,
    /// When a message that is shown counts as read.
    pub mark_read: MarkRead,
    /// What is opened after the open message left the list.
    pub after_removing: AfterRemoving,
    /// How long text and files are kept, in every account.
    pub keep_offline: KeepOffline,
    /// How large the bodies of messages are drawn, in percent: 50 to 200.
    pub body_zoom: u32,
    /// How long "Undo" is offered after Send.
    pub undo_send: UndoWindow,
    /// How large a message's own window is, as the user left the last one; `None` for the design's.
    pub message_window: Option<WindowSize>,
    /// Whether what the user writes is checked for its spelling.
    pub spelling: bool,
    /// The dictionaries that check it; `None` for those of the desktop's languages.
    pub spelling_languages: Option<SpellingLanguages>,
    /// By what contacts are sorted.
    pub contact_sort: ContactSort,
    /// Whether every mail that is written here is signed, where its account has a key.
    pub sign_mail: bool,
    /// Whether encrypting is offered when everybody a mail goes to can read it.
    pub offer_encryption: bool,
    /// Those of the calendar.
    pub calendar: CalendarSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            folder_pane_width: None,
            list_pane_width: None,
            folder_pane_shown: true,
            reading_pane_shown: true,
            density: Density::Comfortable,
            previews: true,
            conversations: true,
            notifications: true,
            notification_content: NotificationContent::Everything,
            next_meeting: true,
            reminders: true,
            icon_number: true,
            theme: ThemePreference::default(),
            accent: AccentPreference::default(),
            dark_messages: true,
            text_size: 100,
            motion: MotionPreference::default(),
            desktop_title_bar: false,
            mark_read: MarkRead::default(),
            after_removing: AfterRemoving::default(),
            keep_offline: KeepOffline::default(),
            body_zoom: 100,
            undo_send: UndoWindow::default(),
            message_window: None,
            spelling: true,
            spelling_languages: None,
            contact_sort: ContactSort::default(),
            sign_mail: false,
            offer_encryption: true,
            calendar: CalendarSettings::default(),
        }
    }
}

/// One setting with its new value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SettingChange {
    /// [`Settings::folder_pane_width`]; `None` goes back to the design's.
    FolderPaneWidth(Option<u32>),
    /// [`Settings::list_pane_width`]; `None` goes back to the design's.
    ListPaneWidth(Option<u32>),
    /// [`Settings::folder_pane_shown`].
    FolderPaneShown(bool),
    /// [`Settings::reading_pane_shown`].
    ReadingPaneShown(bool),
    /// [`Settings::density`].
    Density(Density),
    /// [`Settings::previews`].
    Previews(bool),
    /// [`Settings::conversations`].
    Conversations(bool),
    /// [`Settings::notifications`].
    Notifications(bool),
    /// [`Settings::notification_content`].
    NotificationContent(NotificationContent),
    /// [`Settings::next_meeting`].
    NextMeeting(bool),
    /// [`Settings::reminders`].
    Reminders(bool),
    /// [`Settings::icon_number`].
    IconNumber(bool),
    /// [`Settings::theme`].
    Theme(ThemePreference),
    /// [`Settings::accent`].
    Accent(AccentPreference),
    /// [`Settings::dark_messages`].
    DarkMessages(bool),
    /// [`Settings::text_size`].
    TextSize(u32),
    /// [`Settings::motion`].
    Motion(MotionPreference),
    /// [`Settings::desktop_title_bar`].
    DesktopTitleBar(bool),
    /// [`Settings::mark_read`].
    MarkRead(MarkRead),
    /// [`Settings::after_removing`].
    AfterRemoving(AfterRemoving),
    /// [`Settings::keep_offline`].
    KeepOffline(KeepOffline),
    /// [`Settings::body_zoom`].
    BodyZoom(u32),
    /// [`Settings::undo_send`].
    UndoSend(UndoWindow),
    /// [`Settings::message_window`].
    MessageWindow(WindowSize),
    /// [`Settings::spelling`].
    Spelling(bool),
    /// [`Settings::spelling_languages`].
    SpellingLanguages(Option<SpellingLanguages>),
    /// [`Settings::contact_sort`].
    ContactSort(ContactSort),
    /// [`Settings::sign_mail`].
    SignMail(bool),
    /// [`Settings::offer_encryption`].
    OfferEncryption(bool),
    /// One of [`Settings::calendar`].
    Calendar(CalendarChange),
}

const FOLDER_PANE_WIDTH: &str = "folder_pane_width";
const LIST_PANE_WIDTH: &str = "list_pane_width";
const FOLDER_PANE_SHOWN: &str = "folder_pane_shown";
const READING_PANE_SHOWN: &str = "reading_pane_shown";
const DENSITY: &str = "density";
const PREVIEWS: &str = "previews";
const CONVERSATIONS: &str = "conversations";
const NOTIFICATIONS: &str = "notifications";
const NOTIFICATION_CONTENT: &str = "notification_content";
const NEXT_MEETING: &str = "next_meeting";
const REMINDERS: &str = "reminders";
const ICON_NUMBER: &str = "icon_number";
const THEME: &str = "theme";
const ACCENT: &str = "accent";
const DARK_MESSAGES: &str = "dark_messages";
const TEXT_SIZE: &str = "text_size";
const MOTION: &str = "motion";
const DESKTOP_TITLE_BAR: &str = "desktop_title_bar";
const MARK_READ: &str = "mark_read";
const AFTER_REMOVING: &str = "after_removing";
const KEEP_OFFLINE: &str = "keep_offline";
const BODY_ZOOM: &str = "body_zoom";
const UNDO_SEND: &str = "undo_send_seconds";
const MESSAGE_WINDOW: &str = "message_window";
const SPELLING: &str = "spelling";
const SPELLING_LANGUAGES: &str = "spelling_languages";
const CONTACT_SORT: &str = "contact_sort";
const SIGN_MAIL: &str = "sign_mail";
const OFFER_ENCRYPTION: &str = "offer_encryption";
const CALENDAR: &str = "calendar";

impl Settings {
    /// The settings a file's JSON object says.
    pub(super) fn read(file: &Map<String, Value>) -> Self {
        let default = Self::default();
        let width = |name| {
            file.get(name)
                .and_then(Value::as_u64)
                .and_then(|width| u32::try_from(width).ok())
                .filter(|width| PANE_WIDTHS.contains(width))
        };
        let switch = |name, default| file.get(name).and_then(Value::as_bool).unwrap_or(default);
        let word = |name| file.get(name).and_then(Value::as_str);
        Self {
            folder_pane_width: width(FOLDER_PANE_WIDTH),
            list_pane_width: width(LIST_PANE_WIDTH),
            folder_pane_shown: switch(FOLDER_PANE_SHOWN, default.folder_pane_shown),
            reading_pane_shown: switch(READING_PANE_SHOWN, default.reading_pane_shown),
            density: match file.get(DENSITY).and_then(Value::as_str) {
                Some("compact") => Density::Compact,
                Some("comfortable") => Density::Comfortable,
                _ => default.density,
            },
            previews: switch(PREVIEWS, default.previews),
            conversations: switch(CONVERSATIONS, default.conversations),
            notifications: switch(NOTIFICATIONS, default.notifications),
            notification_content: file
                .get(NOTIFICATION_CONTENT)
                .and_then(Value::as_str)
                .and_then(|name| {
                    NotificationContent::ALL
                        .into_iter()
                        .find(|content| content.as_str() == name)
                })
                .unwrap_or(default.notification_content),
            next_meeting: switch(NEXT_MEETING, default.next_meeting),
            reminders: switch(REMINDERS, default.reminders),
            icon_number: switch(ICON_NUMBER, default.icon_number),
            theme: word(THEME)
                .and_then(|word| {
                    ThemePreference::ALL
                        .into_iter()
                        .find(|theme| theme.as_str() == word)
                })
                .unwrap_or(default.theme),
            accent: word(ACCENT)
                .and_then(AccentPreference::from_word)
                .unwrap_or(default.accent),
            text_size: file
                .get(TEXT_SIZE)
                .and_then(Value::as_u64)
                .and_then(|percent| u32::try_from(percent).ok())
                .filter(|percent| is_text_size(*percent))
                .unwrap_or(default.text_size),
            motion: word(MOTION)
                .and_then(MotionPreference::from_word)
                .unwrap_or(default.motion),
            dark_messages: switch(DARK_MESSAGES, default.dark_messages),
            desktop_title_bar: switch(DESKTOP_TITLE_BAR, default.desktop_title_bar),
            mark_read: word(MARK_READ)
                .and_then(MarkRead::from_word)
                .unwrap_or(default.mark_read),
            after_removing: word(AFTER_REMOVING)
                .and_then(AfterRemoving::from_word)
                .unwrap_or(default.after_removing),
            keep_offline: word(KEEP_OFFLINE)
                .and_then(KeepOffline::from_word)
                .unwrap_or(default.keep_offline),
            body_zoom: file
                .get(BODY_ZOOM)
                .and_then(Value::as_u64)
                .and_then(|zoom| u32::try_from(zoom).ok())
                .filter(|zoom| BODY_ZOOMS.contains(zoom))
                .unwrap_or(default.body_zoom),
            undo_send: file
                .get(UNDO_SEND)
                .and_then(Value::as_u64)
                .and_then(|seconds| {
                    UndoWindow::ALL
                        .into_iter()
                        .find(|window| window.duration().as_secs() == seconds)
                })
                .unwrap_or(default.undo_send),
            message_window: file.get(MESSAGE_WINDOW).and_then(|size| {
                let side = |name| u32::try_from(size.get(name)?.as_u64()?).ok();
                let kept = WindowSize {
                    width: side("width")?,
                    height: side("height")?,
                };
                kept.is_sane().then_some(kept)
            }),
            spelling: switch(SPELLING, default.spelling),
            spelling_languages: file
                .get(SPELLING_LANGUAGES)
                .and_then(Value::as_array)
                .and_then(|names| SpellingLanguages::new(names.iter().filter_map(Value::as_str))),
            contact_sort: word(CONTACT_SORT)
                .and_then(ContactSort::from_word)
                .unwrap_or(default.contact_sort),
            sign_mail: switch(SIGN_MAIL, default.sign_mail),
            offer_encryption: switch(OFFER_ENCRYPTION, default.offer_encryption),
            calendar: CalendarSettings::read(file.get(CALENDAR)),
        }
    }

    /// Writes the settings into a file's JSON object, leaving everything else in it alone.
    pub(super) fn write(&self, file: &mut Map<String, Value>) {
        for (name, width) in [
            (FOLDER_PANE_WIDTH, self.folder_pane_width),
            (LIST_PANE_WIDTH, self.list_pane_width),
        ] {
            match width {
                Some(width) => file.insert(name.to_owned(), width.into()),
                None => file.remove(name),
            };
        }
        match self.message_window {
            Some(WindowSize { width, height }) => {
                let size = serde_json::json!({ "width": width, "height": height });
                file.insert(MESSAGE_WINDOW.to_owned(), size)
            }
            None => file.remove(MESSAGE_WINDOW),
        };
        match &self.spelling_languages {
            Some(languages) => file.insert(
                SPELLING_LANGUAGES.to_owned(),
                languages.names().collect::<Vec<_>>().into(),
            ),
            None => file.remove(SPELLING_LANGUAGES),
        };
        for (name, value) in [
            (FOLDER_PANE_SHOWN, self.folder_pane_shown.into()),
            (READING_PANE_SHOWN, self.reading_pane_shown.into()),
            (DENSITY, self.density.as_str().into()),
            (PREVIEWS, self.previews.into()),
            (CONVERSATIONS, self.conversations.into()),
            (NOTIFICATIONS, self.notifications.into()),
            (
                NOTIFICATION_CONTENT,
                self.notification_content.as_str().into(),
            ),
            (NEXT_MEETING, self.next_meeting.into()),
            (REMINDERS, self.reminders.into()),
            (ICON_NUMBER, self.icon_number.into()),
            (THEME, self.theme.as_str().into()),
            (ACCENT, self.accent.as_str().into()),
            (DARK_MESSAGES, self.dark_messages.into()),
            (TEXT_SIZE, self.text_size.into()),
            (MOTION, self.motion.as_str().into()),
            (DESKTOP_TITLE_BAR, self.desktop_title_bar.into()),
            (MARK_READ, self.mark_read.as_str().into()),
            (AFTER_REMOVING, self.after_removing.as_str().into()),
            (KEEP_OFFLINE, self.keep_offline.as_str().into()),
            (BODY_ZOOM, self.body_zoom.into()),
            (UNDO_SEND, self.undo_send.duration().as_secs().into()),
            (SPELLING, self.spelling.into()),
            (CONTACT_SORT, self.contact_sort.as_str().into()),
            (SIGN_MAIL, self.sign_mail.into()),
            (OFFER_ENCRYPTION, self.offer_encryption.into()),
        ] {
            file.insert(name.to_owned(), value);
        }
        let calendar = file.entry(CALENDAR).or_insert(Value::Null);
        self.calendar.write(calendar);
    }

    /// The settings after `change`. A width, a zoom or a size that makes no sense changes nothing.
    #[must_use]
    pub fn after(mut self, change: SettingChange) -> Self {
        let sane = |width: &Option<u32>| width.is_none_or(|width| PANE_WIDTHS.contains(&width));
        match change {
            SettingChange::FolderPaneWidth(width) if sane(&width) => {
                self.folder_pane_width = width;
            }
            SettingChange::ListPaneWidth(width) if sane(&width) => self.list_pane_width = width,
            SettingChange::FolderPaneShown(shown) => self.folder_pane_shown = shown,
            SettingChange::ReadingPaneShown(shown) => self.reading_pane_shown = shown,
            SettingChange::Density(density) => self.density = density,
            SettingChange::Previews(shown) => self.previews = shown,
            SettingChange::Conversations(shown) => self.conversations = shown,
            SettingChange::Notifications(on) => self.notifications = on,
            SettingChange::NotificationContent(content) => self.notification_content = content,
            SettingChange::NextMeeting(shown) => self.next_meeting = shown,
            SettingChange::Reminders(wanted) => self.reminders = wanted,
            SettingChange::IconNumber(shown) => self.icon_number = shown,
            SettingChange::Theme(theme) => self.theme = theme,
            SettingChange::Accent(accent) => self.accent = accent,
            SettingChange::DarkMessages(on) => self.dark_messages = on,
            SettingChange::TextSize(percent) if is_text_size(percent) => self.text_size = percent,
            SettingChange::Motion(motion) => self.motion = motion,
            SettingChange::DesktopTitleBar(on) => self.desktop_title_bar = on,
            SettingChange::MarkRead(when) => self.mark_read = when,
            SettingChange::AfterRemoving(what) => self.after_removing = what,
            SettingChange::KeepOffline(time) => self.keep_offline = time,
            SettingChange::BodyZoom(zoom) if BODY_ZOOMS.contains(&zoom) => self.body_zoom = zoom,
            SettingChange::MessageWindow(size) if size.is_sane() => {
                self.message_window = Some(size);
            }
            // Out of its bounds.
            SettingChange::FolderPaneWidth(_)
            | SettingChange::ListPaneWidth(_)
            | SettingChange::TextSize(_)
            | SettingChange::BodyZoom(_)
            | SettingChange::MessageWindow(_) => {}
            SettingChange::UndoSend(window) => self.undo_send = window,
            SettingChange::Spelling(on) => self.spelling = on,
            SettingChange::SpellingLanguages(languages) => self.spelling_languages = languages,
            SettingChange::ContactSort(sort) => self.contact_sort = sort,
            SettingChange::SignMail(on) => self.sign_mail = on,
            SettingChange::OfferEncryption(on) => self.offer_encryption = on,
            SettingChange::Calendar(change) => self.calendar = self.calendar.after(change),
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use serde_json::json;

    use super::super::calendar::tests::any_settings;
    use super::*;

    fn object(value: Value) -> Map<String, Value> {
        let Value::Object(map) = value else {
            panic!("not an object");
        };
        map
    }

    #[test]
    fn nothing_written_is_the_default() {
        assert_eq!(Settings::read(&Map::new()), Settings::default());
    }

    #[test]
    fn a_value_that_makes_no_sense_is_the_default_and_spoils_no_other() {
        let file = object(json!({
            "folder_pane_width": "wide", "list_pane_width": 400, "folder_pane_shown": 1,
            "reading_pane_shown": "no",
            "density": "tiny", "previews": false, "conversations": null,
            "notifications": "off", "notification_content": "all of it", "next_meeting": 0, "reminders": "yes",
            "icon_number": "on",
            "theme": "blue", "accent": "#fff", "dark_messages": "dark", "text_size": 95, "motion": true,
            "desktop_title_bar": "yes", "mark_read": 3, "after_removing": "", "keep_offline": 12,
            "body_zoom": 49, "undo_send_seconds": 7, "message_window": { "width": 0, "height": 700 },
            "spelling": "yes", "spelling_languages": ["../etc", 3], "contact_sort": "company", "sign_mail": "always",
            "offer_encryption": 0, "calendar": 7
        }));
        let expected = Settings {
            list_pane_width: Some(400),
            previews: false,
            ..Settings::default()
        };
        assert_eq!(Settings::read(&file), expected);
        for width in [
            json!(0),
            json!(-5),
            json!(10_001),
            json!(3.5),
            json!(1_u64 << 40),
        ] {
            let file = object(json!({ "folder_pane_width": width }));
            assert_eq!(Settings::read(&file), Settings::default());
        }
    }

    #[test]
    fn every_change_changes_its_setting() {
        let mut settings = Settings::default();
        for change in [
            SettingChange::FolderPaneWidth(Some(250)),
            SettingChange::ListPaneWidth(Some(410)),
            SettingChange::FolderPaneShown(false),
            SettingChange::ReadingPaneShown(false),
            SettingChange::Density(Density::Compact),
            SettingChange::Previews(false),
            SettingChange::Conversations(false),
            SettingChange::Notifications(false),
            SettingChange::NotificationContent(NotificationContent::SenderOnly),
            SettingChange::NotificationContent(NotificationContent::NewMailOnly),
            SettingChange::NextMeeting(false),
            SettingChange::Reminders(false),
            SettingChange::IconNumber(false),
            SettingChange::Theme(ThemePreference::Dark),
            SettingChange::Accent(AccentPreference::Colour(AccentColour::Graphite)),
            SettingChange::DarkMessages(false),
            SettingChange::TextSize(130),
            SettingChange::Motion(MotionPreference::Reduced),
            SettingChange::DesktopTitleBar(true),
            SettingChange::MarkRead(MarkRead::Never),
            SettingChange::AfterRemoving(AfterRemoving::Previous),
            SettingChange::KeepOffline(KeepOffline::Everything),
            SettingChange::BodyZoom(125),
            SettingChange::UndoSend(UndoWindow::Off),
            SettingChange::UndoSend(UndoWindow::Seconds30),
            SettingChange::MessageWindow(WindowSize {
                width: 900,
                height: 700,
            }),
            SettingChange::Spelling(false),
            SettingChange::SpellingLanguages(SpellingLanguages::new(["tr_TR", "en_US"])),
            SettingChange::ContactSort(ContactSort::LastName),
            SettingChange::SignMail(true),
            SettingChange::OfferEncryption(false),
            SettingChange::Calendar(CalendarChange::Online(false)),
        ] {
            let after = settings.after(change);
            assert_ne!(after, settings, "{change:?}");
            assert_eq!(after.after(change), after);
            settings = after;
        }
        let expected = Settings {
            folder_pane_width: Some(250),
            list_pane_width: Some(410),
            folder_pane_shown: false,
            reading_pane_shown: false,
            density: Density::Compact,
            previews: false,
            conversations: false,
            notifications: false,
            notification_content: NotificationContent::NewMailOnly,
            next_meeting: false,
            reminders: false,
            icon_number: false,
            theme: ThemePreference::Dark,
            accent: AccentPreference::Colour(AccentColour::Graphite),
            dark_messages: false,
            text_size: 130,
            motion: MotionPreference::Reduced,
            desktop_title_bar: true,
            mark_read: MarkRead::Never,
            after_removing: AfterRemoving::Previous,
            keep_offline: KeepOffline::Everything,
            body_zoom: 125,
            undo_send: UndoWindow::Seconds30,
            message_window: Some(WindowSize {
                width: 900,
                height: 700,
            }),
            spelling: false,
            spelling_languages: SpellingLanguages::new(["tr_TR", "en_US"]),
            contact_sort: ContactSort::LastName,
            sign_mail: true,
            offer_encryption: false,
            calendar: CalendarSettings::default().after(CalendarChange::Online(false)),
        };
        assert_eq!(settings, expected);
    }

    #[test]
    fn a_change_to_nonsense_changes_nothing() {
        let settings = Settings::default()
            .after(SettingChange::FolderPaneWidth(Some(250)))
            .after(SettingChange::ListPaneWidth(Some(410)))
            .after(SettingChange::TextSize(130))
            .after(SettingChange::BodyZoom(125));
        assert_eq!(settings.folder_pane_width, Some(250));
        for nonsense in [Some(0), Some(10_001)] {
            assert_eq!(
                settings.after(SettingChange::FolderPaneWidth(nonsense)),
                settings
            );
            assert_eq!(
                settings.after(SettingChange::ListPaneWidth(nonsense)),
                settings
            );
        }
        for nonsense in [0, 80, 95, 160, u32::MAX] {
            assert_eq!(settings.after(SettingChange::TextSize(nonsense)), settings);
        }
        for nonsense in [0, 49, 201] {
            assert_eq!(settings.after(SettingChange::BodyZoom(nonsense)), settings);
        }
        for (width, height) in [(0, 700), (900, 99), (20_001, 700), (900, u32::MAX)] {
            let nonsense = SettingChange::MessageWindow(WindowSize { width, height });
            assert_eq!(settings.after(nonsense), settings);
        }
        let reset = settings.after(SettingChange::FolderPaneWidth(None));
        assert_eq!(reset.folder_pane_width, None);
    }

    /// Whoever had one of the five colours that are gone gets the nearest one, and the next save
    /// writes its word.
    #[test]
    fn an_accent_of_before_becomes_the_nearest_and_is_written_as_that() {
        for (old, colour, new) in [
            ("magenta", AccentColour::Purple, "purple"),
            ("olive", AccentColour::Green, "green"),
            ("prussian_green", AccentColour::Green, "green"),
            ("sage", AccentColour::Graphite, "graphite"),
            ("warty_brown", AccentColour::Orange, "orange"),
            ("orange", AccentColour::Orange, "orange"),
        ] {
            let mut file = object(json!({ "accent": old }));
            let settings = Settings::read(&file);
            assert_eq!(settings.accent, AccentPreference::Colour(colour), "{old}");
            settings
                .after(SettingChange::Previews(false))
                .write(&mut file);
            assert_eq!(file["accent"], new, "{old}");
            assert_eq!(Settings::read(&file).accent, settings.accent, "{old}");
        }
    }

    #[test]
    fn how_long_mail_is_kept_is_what_the_words_say() {
        assert_eq!(Settings::default().keep_offline.months(), Some(3));
        let months: Vec<_> = KeepOffline::ALL.iter().map(|time| time.months()).collect();
        assert_eq!(months, [Some(1), Some(3), Some(12), None]);
    }

    fn settings() -> impl Strategy<Value = Settings> {
        let width = || proptest::option::of(PANE_WIDTHS);
        let content = proptest::sample::select(NotificationContent::ALL.as_slice());
        let accent = proptest::option::of(proptest::sample::select(AccentColour::ALL.as_slice()));
        let look = (
            proptest::sample::select(ThemePreference::ALL.as_slice()),
            accent.prop_map(|colour| {
                colour.map_or(AccentPreference::System, AccentPreference::Colour)
            }),
            (9_u32..=15).prop_map(|tens| tens * 10),
            proptest::sample::select(MotionPreference::ALL),
        );
        let mail = (
            proptest::sample::select(MarkRead::ALL),
            proptest::sample::select(AfterRemoving::ALL),
            proptest::sample::select(KeepOffline::ALL),
            proptest::sample::select(UndoWindow::ALL.as_slice()),
            proptest::sample::select(ContactSort::ALL),
            any_settings(),
        );
        let size = proptest::option::of((WINDOW_SIDES, WINDOW_SIDES));
        let size = size.prop_map(|size| size.map(|(width, height)| WindowSize { width, height }));
        let widths = (width(), width(), size);
        let languages = proptest::sample::subsequence(vec!["tr_TR", "en_US", "de_DE"], 0..=3)
            .prop_map(SpellingLanguages::new);
        (
            widths,
            any::<[bool; 14]>(),
            content,
            BODY_ZOOMS,
            look,
            mail,
            languages,
        )
            .prop_map(
                |(widths, on, content, zoom, look, mail, languages)| Settings {
                    folder_pane_width: widths.0,
                    list_pane_width: widths.1,
                    folder_pane_shown: on[0],
                    reading_pane_shown: on[8],
                    density: if on[1] {
                        Density::Compact
                    } else {
                        Density::Comfortable
                    },
                    previews: on[2],
                    conversations: on[3],
                    notifications: on[4],
                    notification_content: content,
                    next_meeting: on[5],
                    reminders: on[10],
                    icon_number: on[9],
                    body_zoom: zoom,
                    theme: look.0,
                    accent: look.1,
                    dark_messages: on[13],
                    text_size: look.2,
                    motion: look.3,
                    desktop_title_bar: on[6],
                    mark_read: mail.0,
                    after_removing: mail.1,
                    keep_offline: mail.2,
                    undo_send: mail.3,
                    message_window: widths.2,
                    spelling: on[7],
                    spelling_languages: languages,
                    contact_sort: mail.4,
                    sign_mail: on[11],
                    offer_encryption: on[12],
                    calendar: mail.5,
                },
            )
    }

    proptest! {
        #[test]
        fn settings_are_read_as_written(first in settings(), second in settings()) {
            let mut file = object(json!({ "from_a_newer_version": [1, 2] }));
            first.write(&mut file);
            prop_assert_eq!(Settings::read(&file), first);
            second.write(&mut file);
            prop_assert_eq!(Settings::read(&file), second);
            prop_assert_eq!(&file["from_a_newer_version"], &json!([1, 2]));
        }
    }
}
