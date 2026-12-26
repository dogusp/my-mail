//! What Settings → Appearance and Settings → Mail show (DESIGN §3.18, §3.19), and what a choice there
//! changes. Plain Rust, tested without Qt. The lists of choices are written in the views; an index is
//! a place in them.

use my_mail_core::{
    AccentColour, AccentPreference, AccountId, AfterRemoving, Command, Density, Event, KeepOffline,
    MailCommand, MailEvent, MarkRead, MotionPreference, ReadingEvent, SettingChange, Settings,
    StorageCommand, StorageEvent, TEXT_SIZE_STEP, TEXT_SIZES, ThemePreference,
};

use super::mail_data::MailData;
use super::reading_text::size;
use super::reading_view::{Notice, Offer};
use super::values::Switches;

/// What the object shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)] // one flag per property
pub(crate) struct Face {
    pub(crate) theme: i32,
    pub(crate) theme_note: &'static str,
    pub(crate) accent: i32,
    pub(crate) accent_note: &'static str,
    pub(crate) accent_colours: Vec<String>,
    pub(crate) density: i32,
    pub(crate) text_size: i32,
    pub(crate) text_size_text: String,
    pub(crate) can_text_shrink: bool,
    pub(crate) can_text_grow: bool,
    pub(crate) motion: i32,
    pub(crate) dark_messages: bool,
    pub(crate) desktop_title_bar: bool,
    pub(crate) conversations: bool,
    pub(crate) previews: bool,
    pub(crate) mark_read: i32,
    pub(crate) after_move: i32,
    pub(crate) focused_accounts: Vec<String>,
    pub(crate) focused_addresses: Vec<String>,
    pub(crate) focused_on: Switches,
    pub(crate) senders_text: String,
    pub(crate) keep_for: i32,
    pub(crate) keep_text: &'static str,
    pub(crate) space_text: String,
    pub(crate) space_warning: String,
    pub(crate) can_free_space: bool,
}

/// The room mail takes, as the core said it last.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Space {
    accounts: Vec<(AccountId, u64)>,
    free: Option<u64>,
    nearly_full: bool,
    /// Mail from before "Free up space" is not fetched ahead.
    freed: bool,
}

/// What the pages know besides the settings themselves.
#[derive(Debug, Default)]
pub(crate) struct PreferencesView {
    mail: MailData,
    /// Whether what is shown is dark: with "System", what the desktop is.
    dark: bool,
    focused: Vec<(AccountId, bool)>,
    senders: usize,
    space: Option<Space>,
    freeing: bool,
}

/// The place of `value` in `all`, as QML's `int`.
fn place<T: PartialEq>(all: &[T], value: &T) -> i32 {
    let at = all.iter().position(|one| one == value);
    at.and_then(|at| i32::try_from(at).ok()).unwrap_or(0)
}

fn at<T: Copy>(all: &[T], index: i32) -> Option<T> {
    all.get(usize::try_from(index).ok()?).copied()
}

/// "System", then every colour.
pub(crate) fn accent_names() -> Vec<&'static str> {
    let colours = AccentColour::ALL.iter().map(|colour| colour.name());
    std::iter::once("System").chain(colours).collect()
}

/// The swatch of each in the theme that is shown; the desktop's has none.
fn accent_colours(dark: bool) -> Vec<String> {
    let colours = AccentColour::ALL.iter().map(|colour| {
        let base = colour.base();
        if dark { base.dark } else { base.light }.to_string()
    });
    std::iter::once(String::new()).chain(colours).collect()
}

pub(crate) fn theme(index: i32) -> Option<SettingChange> {
    at(&ThemePreference::ALL, index).map(SettingChange::Theme)
}

pub(crate) fn accent(index: i32) -> Option<SettingChange> {
    let accent = match index {
        0 => AccentPreference::System,
        _ => AccentPreference::Colour(at(&AccentColour::ALL, index.checked_sub(1)?)?),
    };
    Some(SettingChange::Accent(accent))
}

const DENSITIES: [Density; 2] = [Density::Comfortable, Density::Compact];

pub(crate) fn density(index: i32) -> Option<SettingChange> {
    at(&DENSITIES, index).map(SettingChange::Density)
}

pub(crate) fn motion(index: i32) -> Option<SettingChange> {
    at(MotionPreference::ALL, index).map(SettingChange::Motion)
}

pub(crate) fn mark_read(index: i32) -> Option<SettingChange> {
    at(MarkRead::ALL, index).map(SettingChange::MarkRead)
}

pub(crate) fn after_move(index: i32) -> Option<SettingChange> {
    at(AfterRemoving::ALL, index).map(SettingChange::AfterRemoving)
}

pub(crate) fn keep_for(index: i32) -> Option<SettingChange> {
    at(KeepOffline::ALL, index).map(SettingChange::KeepOffline)
}

/// The smallest size of the text, the largest and the step between two, in percent.
pub(crate) fn text_sizes() -> [i32; 3] {
    [*TEXT_SIZES.start(), *TEXT_SIZES.end(), TEXT_SIZE_STEP]
        .map(|percent| percent.try_into().unwrap_or(i32::MAX))
}

/// So many steps larger or smaller; `None` at the ends.
pub(crate) fn text_size(settings: &Settings, steps: i32) -> Option<SettingChange> {
    let next = i64::from(settings.text_size) + i64::from(steps) * i64::from(TEXT_SIZE_STEP);
    let next = u32::try_from(next).ok()?;
    TEXT_SIZES
        .contains(&next)
        .then_some(SettingChange::TextSize(next))
}

impl PreferencesView {
    /// Takes in `event`: whether it changes what is shown, and what the toast says of it.
    pub(crate) fn apply(&mut self, event: &Event) -> (bool, Option<Notice>) {
        match event {
            Event::Appearance(appearance) => self.dark = appearance.dark,
            Event::Mail(MailEvent::Focused(accounts)) => self.focused.clone_from(accounts),
            Event::Reading(ReadingEvent::AllowedSenders(senders)) => self.senders = senders.len(),
            Event::Storage(event) => return (true, self.storage(event)),
            Event::Accounts(_) => return (self.mail.apply(event), None),
            _ => return (false, None),
        }
        (true, None)
    }

    pub(crate) fn dark(&mut self, dark: bool) {
        self.dark = dark;
    }

    fn storage(&mut self, event: &StorageEvent) -> Option<Notice> {
        match event {
            StorageEvent::Space {
                accounts,
                free,
                nearly_full,
                freed,
            } => {
                self.space = Some(Space {
                    accounts: accounts.clone(),
                    free: *free,
                    nearly_full: *nearly_full,
                    freed: *freed,
                });
                None
            }
            StorageEvent::Freed { bytes } => {
                self.freeing = false;
                Some(Notice {
                    text: format!(
                        "Freed {}. Your mail is still in your mailbox.",
                        size(*bytes)
                    ),
                    offer: None,
                    error: false,
                    undoable: false,
                })
            }
            StorageEvent::FreeUpFailed => {
                self.freeing = false;
                let again = Command::Storage(StorageCommand::FreeUp);
                Some(Notice {
                    text: "Couldn't free up space. Your mail is as it was.".to_owned(),
                    offer: Some(("Try again", Offer::Send(again))),
                    error: true,
                    undoable: false,
                })
            }
        }
    }

    /// "Free up space"; `None` while there is nothing to free, or it is being done.
    pub(crate) fn free_space(&mut self) -> Option<Command> {
        if !self.can_free() {
            return None;
        }
        self.freeing = true;
        Some(Command::Storage(StorageCommand::FreeUp))
    }

    fn can_free(&self) -> bool {
        let used = |space: &Space| space.accounts.iter().any(|(_, bytes)| *bytes > 0);
        !self.freeing && self.space.as_ref().is_some_and(used)
    }

    /// Turns Focused and Other on or off in the account at `index`.
    pub(crate) fn set_focused(&self, index: i32, on: bool) -> Option<Command> {
        let (account, _) = self.focused().nth(usize::try_from(index).ok()?)?;
        Some(Command::Mail(MailCommand::SetFocused { account, on }))
    }

    /// The accounts that have Focused and Other, without one that was removed a moment ago.
    fn focused(&self) -> impl Iterator<Item = (AccountId, bool)> {
        let here = |(id, _): &&(AccountId, bool)| self.mail.account(*id).is_some();
        self.focused.iter().filter(here).copied()
    }

    /// The address beside the account's name, when that is not the address already.
    fn address(&self, id: AccountId) -> String {
        let account = self.mail.account(id).map(|account| &account.address);
        account
            .filter(|address| *address != self.mail.name(id))
            .cloned()
            .unwrap_or_default()
    }

    /// "Work 1.2 GB · Personal 320 MB · 48 GB free on this disk"; what is free is in the warning
    /// when it is little.
    fn space(&self) -> (String, String) {
        let Some(space) = &self.space else {
            return (String::new(), String::new());
        };
        let here = |(id, _): &&(AccountId, u64)| self.mail.account(*id).is_some();
        let used = space.accounts.iter().filter(here);
        let mut parts: Vec<String> = used
            .map(|(id, bytes)| format!("{} {}", self.mail.name(*id), size(*bytes)))
            .collect();
        let mut warning = String::new();
        if let Some(free) = space.free {
            if space.nearly_full {
                warning = format!("Only {} free on this disk", size(free));
            } else {
                parts.push(format!("{} free on this disk", size(free)));
            }
        }
        (parts.join(" · "), warning)
    }

    pub(crate) fn face(&self, settings: &Settings) -> Face {
        let (space_text, space_warning) = self.space();
        Face {
            theme: place(&ThemePreference::ALL, &settings.theme),
            theme_note: match (settings.theme, self.dark) {
                (ThemePreference::System, true) => {
                    "Your desktop is dark now, and my-mail follows it."
                }
                (ThemePreference::System, false) => {
                    "Your desktop is light now, and my-mail follows it."
                }
                (ThemePreference::Light, _) => "my-mail stays light, whatever your desktop does.",
                (ThemePreference::Dark, _) => "my-mail stays dark, whatever your desktop does.",
            },
            accent: match settings.accent {
                AccentPreference::System => 0,
                AccentPreference::Colour(colour) => 1 + place(&AccentColour::ALL, &colour),
            },
            accent_colours: accent_colours(self.dark),
            accent_note: match settings.accent {
                AccentPreference::System => "From your desktop",
                AccentPreference::Colour(colour) => colour.name(),
            },
            density: place(&DENSITIES, &settings.density),
            text_size: settings.text_size.try_into().unwrap_or(i32::MAX),
            text_size_text: format!("{}%", settings.text_size),
            can_text_shrink: text_size(settings, -1).is_some(),
            can_text_grow: text_size(settings, 1).is_some(),
            motion: place(MotionPreference::ALL, &settings.motion),
            dark_messages: settings.dark_messages,
            desktop_title_bar: settings.desktop_title_bar,
            conversations: settings.conversations,
            previews: settings.previews,
            mark_read: place(MarkRead::ALL, &settings.mark_read),
            after_move: place(AfterRemoving::ALL, &settings.after_removing),
            focused_accounts: self
                .focused()
                .map(|(id, _)| self.mail.name(id).to_owned())
                .collect(),
            focused_addresses: self.focused().map(|(id, _)| self.address(id)).collect(),
            focused_on: Switches(self.focused().map(|(_, on)| on).collect()),
            senders_text: match self.senders {
                0 => "None yet".to_owned(),
                1 => "1 person or address".to_owned(),
                many => format!("{many} people or addresses"),
            },
            keep_for: place(KeepOffline::ALL, &settings.keep_offline),
            keep_text: if self.space.as_ref().is_some_and(|space| space.freed) {
                "Mail that came after you freed up space opens without a connection."
            } else {
                "Newer mail opens without a connection."
            },
            space_text,
            space_warning,
            can_free_space: self.can_free(),
        }
    }
}

#[cfg(test)]
mod tests {
    use my_mail_core::{AccountKind, AllowedSender, Appearance, Timestamp};
    use my_mail_model::{ClaimedAddress, DisplayName};

    use super::super::mail_data::tests::account;
    use super::*;

    const GB: u64 = 1 << 30;

    fn view() -> (PreferencesView, AccountId, AccountId) {
        let work = account(AccountKind::WorkOrSchool, "alex@example.com");
        let own = account(AccountKind::Personal, "alex@example.org");
        let (first, second) = (work.id, own.id);
        let mut view = PreferencesView::default();
        assert!(view.apply(&Event::Accounts(vec![work, own])).0);
        (view, first, second)
    }

    #[test]
    fn every_choice_is_found_again_where_it_was_made() {
        type Chosen = fn(i32) -> Option<SettingChange>;
        type Shown = fn(&Face) -> i32;
        let cases: [(Chosen, i32, Shown); 7] = [
            (theme, 3, |face| face.theme),
            (accent, 9, |face| face.accent),
            (density, 2, |face| face.density),
            (motion, 3, |face| face.motion),
            (mark_read, 3, |face| face.mark_read),
            (after_move, 3, |face| face.after_move),
            (keep_for, 4, |face| face.keep_for),
        ];
        let view = PreferencesView::default();
        for (choose, count, shown) in cases {
            for index in 0..count {
                let change = choose(index).expect("a choice");
                let settings = Settings::default().after(change);
                assert_eq!(shown(&view.face(&settings)), index, "{change:?}");
            }
            for outside in [-1, count, i32::MIN, i32::MAX] {
                assert_eq!(choose(outside), None, "{outside}");
            }
        }
    }

    #[test]
    fn the_accents_are_the_desktops_and_ours_with_their_colours() {
        assert_eq!(
            accent_names(),
            [
                "System", "Blue", "Purple", "Pink", "Red", "Orange", "Yellow", "Green", "Graphite"
            ]
        );
        let mut view = PreferencesView::default();
        let colours = |view: &PreferencesView| view.face(&Settings::default()).accent_colours;
        let light = colours(&view);
        assert_eq!(light.len(), 9);
        assert_eq!(
            (&*light[0], &*light[1], &*light[8]),
            ("", "#0088ff", "#8e8e93")
        );
        view.dark(true);
        let dark = colours(&view);
        assert_eq!(
            (&*dark[0], &*dark[1], &*dark[8]),
            ("", "#0091ff", "#8e8e93")
        );
        let note = |index| {
            let settings = Settings::default().after(accent(index).expect("a colour"));
            view.face(&settings).accent_note
        };
        assert_eq!(note(0), "From your desktop");
        assert_eq!(note(5), "Orange");
    }

    #[test]
    fn the_note_says_what_the_desktop_is_now() {
        let mut view = PreferencesView::default();
        let note = |view: &PreferencesView, index| {
            let settings = Settings::default().after(theme(index).expect("a theme"));
            view.face(&settings).theme_note
        };
        assert_eq!(
            note(&view, 0),
            "Your desktop is light now, and my-mail follows it."
        );
        let dark = Appearance {
            dark: true,
            ..Appearance::default()
        };
        assert!(view.apply(&Event::Appearance(dark)).0);
        assert_eq!(
            note(&view, 0),
            "Your desktop is dark now, and my-mail follows it."
        );
        assert_eq!(
            note(&view, 1),
            "my-mail stays light, whatever your desktop does."
        );
        assert_eq!(
            note(&view, 2),
            "my-mail stays dark, whatever your desktop does."
        );
    }

    #[test]
    fn the_text_grows_and_shrinks_to_its_ends() {
        let view = PreferencesView::default();
        let mut settings = Settings::default();
        let face = view.face(&settings);
        assert_eq!(face.text_size_text, "100%");
        assert_eq!((face.text_size, text_sizes()), (100, [90, 150, 10]));
        assert!(face.can_text_shrink && face.can_text_grow);
        settings = settings.after(text_size(&settings, -1).expect("smaller"));
        assert_eq!(text_size(&settings, -1), None);
        assert!(!view.face(&settings).can_text_shrink);
        for _ in 0..6 {
            settings = settings.after(text_size(&settings, 1).expect("larger"));
        }
        let face = view.face(&settings);
        assert_eq!(face.text_size_text, "150%");
        assert_eq!(face.text_size, 150);
        assert!(!face.can_text_grow);
        assert_eq!(text_size(&settings, i32::MAX), None);
        assert_eq!(text_size(&settings, i32::MIN), None);
    }

    #[test]
    fn focused_and_other_is_for_each_account() {
        let (mut view, work, own) = view();
        let focused = Event::Mail(MailEvent::Focused(vec![(work, true), (own, false)]));
        assert!(view.apply(&focused).0);
        let face = view.face(&Settings::default());
        assert_eq!(face.focused_accounts, ["Work", "Personal"]);
        assert_eq!(
            face.focused_addresses,
            ["alex@example.com", "alex@example.org"]
        );
        assert_eq!(face.focused_on, Switches(vec![true, false]));
        assert_eq!(
            view.set_focused(1, true),
            Some(Command::Mail(MailCommand::SetFocused {
                account: own,
                on: true
            }))
        );
        assert_eq!(view.set_focused(2, true), None);
        assert_eq!(view.set_focused(-1, true), None);

        // The first one is removed while the page is open, before the core counts anew.
        let left = account(AccountKind::Personal, "alex@example.org");
        let left = my_mail_core::AccountSummary { id: own, ..left };
        assert!(view.apply(&Event::Accounts(vec![left])).0);
        assert_eq!(
            view.face(&Settings::default()).focused_accounts,
            ["Personal"]
        );
        assert!(matches!(
            view.set_focused(0, true),
            Some(Command::Mail(MailCommand::SetFocused { account, .. })) if account == own
        ));
    }

    #[test]
    fn two_accounts_of_a_kind_have_their_address_once() {
        let one = account(AccountKind::WorkOrSchool, "alex@example.com");
        let two = account(AccountKind::WorkOrSchool, "alex@example.net");
        let ids = vec![(one.id, true), (two.id, true)];
        let mut view = PreferencesView::default();
        view.apply(&Event::Accounts(vec![one, two]));
        view.apply(&Event::Mail(MailEvent::Focused(ids)));
        let face = view.face(&Settings::default());
        assert_eq!(
            face.focused_accounts,
            ["alex@example.com", "alex@example.net"]
        );
        assert_eq!(face.focused_addresses, ["", ""]);
    }

    #[test]
    fn the_senders_are_counted() {
        let mut view = PreferencesView::default();
        let text = |view: &PreferencesView| view.face(&Settings::default()).senders_text;
        assert_eq!(text(&view), "None yet");
        let sender = |address: &str| AllowedSender {
            name: DisplayName::new("Harbour Books"),
            address: ClaimedAddress::new(address),
            allowed_at: Timestamp::from_unix_millis(0),
        };
        let mut senders = vec![sender("news@example.net")];
        view.apply(&Event::Reading(ReadingEvent::AllowedSenders(
            senders.clone(),
        )));
        assert_eq!(text(&view), "1 person or address");
        senders.push(sender("mara@example.com"));
        view.apply(&Event::Reading(ReadingEvent::AllowedSenders(senders)));
        assert_eq!(text(&view), "2 people or addresses");
    }

    #[test]
    fn what_opens_without_a_connection_is_true_after_space_was_freed() {
        let (mut view, work, _) = view();
        let text = |view: &PreferencesView| view.face(&Settings::default()).keep_text;
        assert_eq!(text(&view), "Newer mail opens without a connection.");
        for (freed, says) in [
            (
                true,
                "Mail that came after you freed up space opens without a connection.",
            ),
            (false, "Newer mail opens without a connection."),
        ] {
            view.apply(&Event::Storage(StorageEvent::Space {
                accounts: vec![(work, 0)],
                free: None,
                nearly_full: false,
                freed,
            }));
            assert_eq!(text(&view), says);
        }
    }

    #[test]
    fn the_space_is_told_and_freed_once() {
        let (mut view, work, own) = view();
        let face = |view: &PreferencesView| view.face(&Settings::default());
        assert_eq!(face(&view).space_text, "");
        assert_eq!(view.free_space(), None, "nothing is known yet");
        let space = |used: u64, free, nearly_full| {
            Event::Storage(StorageEvent::Space {
                accounts: vec![(work, used), (own, used / 4)],
                free,
                nearly_full,
                freed: false,
            })
        };
        view.apply(&space(2 * GB, Some(48 * GB), false));
        assert_eq!(
            face(&view).space_text,
            "Work 2 GB · Personal 512 MB · 48 GB free on this disk"
        );
        assert_eq!(face(&view).space_warning, "");
        view.apply(&space(2 * GB, None, false));
        assert_eq!(face(&view).space_text, "Work 2 GB · Personal 512 MB");
        view.apply(&space(2 * GB, Some(GB), true));
        assert_eq!(face(&view).space_text, "Work 2 GB · Personal 512 MB");
        assert_eq!(face(&view).space_warning, "Only 1 GB free on this disk");

        assert!(face(&view).can_free_space);
        let free = Some(Command::Storage(StorageCommand::FreeUp));
        assert_eq!(view.free_space(), free);
        assert!(!face(&view).can_free_space);
        assert_eq!(view.free_space(), None, "it is being done");
        let (_, told) = view.apply(&Event::Storage(StorageEvent::Freed { bytes: GB }));
        assert_eq!(
            told.expect("a toast").text,
            "Freed 1 GB. Your mail is still in your mailbox."
        );
        assert_eq!(view.free_space(), free);
        let (_, told) = view.apply(&Event::Storage(StorageEvent::FreeUpFailed));
        let told = told.expect("a toast");
        assert!(told.error);
        assert!(matches!(told.offer, Some(("Try again", Offer::Send(_)))));
        view.apply(&space(0, Some(GB), true));
        assert!(!face(&view).can_free_space, "nothing is kept");
    }

    #[test]
    fn what_is_not_of_the_pages_changes_nothing() {
        let mut view = PreferencesView::default();
        let other = Event::Mail(MailEvent::Favourites(my_mail_core::Favourites::default()));
        assert_eq!(view.apply(&other), (false, None));
    }
}
