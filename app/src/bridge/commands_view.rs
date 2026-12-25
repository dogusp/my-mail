//! What each command does here, and which can run now (ARCHITECTURE §9.3, §9.6). The commands, their
//! names and their keys are the core's one list (`my_mail_core::commands`, DESIGN §4.1); this says
//! where in the interface each does its work. Plain Rust, tested without Qt.

use my_mail_core::commands::{
    COMMANDS, Command, CommandId, KeyPlace, Keyboard, availability, flags, in_message_window,
    place_keys,
};
use my_mail_core::writing::{AnswerKind, DraftId};
use my_mail_core::{
    AccountId, ActionCommand, Classification, FlagChange, FolderId, FolderRole, HIDDEN_SUBJECT,
    InvitationAnswer, ListScope, MailAction, MessageId, ThemePreference,
};

use super::acting::Acting;

/// Commands of the window alone, which are not in the core's list: they have no key and no line in
/// the palette of their own.
pub(crate) const SELECT_MESSAGES: &str = "select-messages";
/// "Choose a date and time…" of the palette's snooze step.
pub(crate) const SNOOZE_DATE: &str = "snooze-date";
/// "Copy to a folder…" of a message that is a file, in the place of "Move to folder".
pub(crate) const COPY_TO_FOLDER: &str = "copy-to-folder";

/// Where a command does its work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Does {
    /// In the window: it is handed back to the view.
    Window,
    SyncNow,
    /// Focused to Other and back.
    SwitchTab,
    GoToInbox,
    /// The next message, or the one before.
    Step(isize),
    /// How large the bodies of messages are drawn.
    Zoom(Zoom),
    /// To the selected messages.
    Act(MailAction),
    /// In the core, about something else than the selected messages.
    Core(ActionCommand),
    /// Gives this message a window of its own.
    OpenWindow(MessageId),
    /// "Always do this with such mail…", about this message.
    MakeRule(MessageId),
    /// Goes on writing this draft, which only this computer has.
    GoOn(DraftId),
    /// Shows this message as it is on the wire.
    ViewSource(MessageId),
    /// Saves this message, whose subject is this, as a file.
    SaveAs(MessageId, String),
    /// A folder is chosen for a copy of the message shown, which is a file.
    CopyToFolder,
    /// What the toast offers to take back.
    UndoToast,
    /// Adds a folder to the favourites, or takes it out.
    Favourite(FolderId, bool),
    /// A folder's name is typed in the folder pane.
    Name(Naming),
    /// Answers the invitation shown.
    Answer(InvitationAnswer),
    /// Another time for it is chosen.
    ProposeTime,
    /// The pictures of the sender shown do not load by themselves any more.
    BlockPictures,
    Theme(ThemePreference),
    /// Hides or shows the reading pane.
    ReadingPane,
    /// Asks whose calendar is to be opened.
    SharedCalendar,
    /// Starts a mail from this account.
    Write(Option<AccountId>),
    /// Starts a reply to this message, or forwards it.
    Respond(MessageId, AnswerKind),
}

/// Which folder's name is typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Naming {
    /// A new one at the top of this account.
    New(AccountId),
    /// A new one inside this one.
    Inside(FolderId),
    /// Another name for this one.
    Rename(FolderId),
}

/// A step of the zoom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Zoom {
    In,
    Out,
    Reset,
}

/// The steps, in percent: those of the browsers, between the limits of DESIGN §3.1.
const ZOOMS: [u32; 11] = [50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200];

impl Zoom {
    /// The zoom after this step from `zoom`.
    pub(crate) fn from(self, zoom: u32) -> u32 {
        let next = match self {
            Self::In => ZOOMS.iter().find(|step| **step > zoom),
            Self::Out => ZOOMS.iter().rev().find(|step| **step < zoom),
            Self::Reset => Some(&100),
        };
        next.copied().unwrap_or(zoom)
    }
}

/// The commands the interface has, whatever is selected.
pub(crate) fn offered() -> impl Iterator<Item = &'static Command> {
    // Where nothing is selected, only what is not built is missing.
    let nothing = Acting::default();
    COMMANDS
        .iter()
        .filter(move |command| command.id == CommandId::MoveToInbox || nothing.offered(command.id))
}

/// One row of the model for each key of each command.
pub(crate) fn rows() -> impl Iterator<Item = (&'static Command, &'static str)> {
    offered().flat_map(|command| command.own_keys().iter().map(move |keys| (command, *keys)))
}

/// Whether it can run now: nothing is done to a list that is not on screen.
pub(crate) fn ready(id: CommandId, acting: &Acting) -> bool {
    if acting.in_window && !in_message_window(id) {
        return false;
    }
    if acting.file().is_some() && id == CommandId::Move {
        // A copy of it goes into a folder.
        return !acting.data.accounts().is_empty();
    }
    match id {
        CommandId::NextMessage | CommandId::PreviousMessage => !acting.agenda,
        id => acting.offered(id) && availability(id, &acting.situation()).is_ok(),
    }
}

/// Whether a key does it now: among the contacts some keys are theirs (DESIGN §4.5, §4.7), whatever else they do. The calendar takes its own
/// where the keyboard is in it (`CalendarScreen.claims`).
pub(crate) fn key_ready(id: CommandId, keys: &str, acting: &Acting) -> bool {
    let is_theirs = acting.key_place() == Some(KeyPlace::Contacts)
        && taken_by(KeyPlace::Contacts, keys, Keyboard::OWN);
    !is_theirs && ready(id, acting)
}

/// Whether these keys are the place's own.
pub(crate) fn taken_by(place: KeyPlace, keys: &str, keyboard: Keyboard) -> bool {
    place_keys(place).any(|one| !one.in_form && one.keys_on(keyboard).contains(&keys))
}

/// What `id` does now; `None` when it cannot. `folder` is the folder it is about, where that is not
/// the open one.
pub(crate) fn does(id: CommandId, folder: Option<FolderId>, acting: &Acting) -> Option<Does> {
    use CommandId as C;
    let now = match folder {
        Some(folder) => acting.situation_of(folder),
        None => acting.situation(),
    };
    let ready = match folder {
        Some(_) => acting.offered(id) && availability(id, &now).is_ok(),
        None => ready(id, acting),
    };
    if !ready {
        return None;
    }
    let about = now.folder.as_ref().map(|folder| folder.id);
    Some(match id {
        C::SyncNow => Does::SyncNow,
        C::NextTab | C::PreviousTab => Does::SwitchTab,
        C::GoToInbox => Does::GoToInbox,
        C::NextMessage => Does::Step(1),
        C::PreviousMessage => Does::Step(-1),
        C::ZoomIn => Does::Zoom(Zoom::In),
        C::ZoomOut => Does::Zoom(Zoom::Out),
        C::ZoomReset => Does::Zoom(Zoom::Reset),
        C::Archive => Does::Act(MailAction::Archive),
        C::Delete => Does::Act(MailAction::Delete),
        C::DeleteForever => Does::Act(MailAction::DeleteForever),
        C::OpenWindow => match &now.selection.drafts_here[..] {
            [draft] if now.selection.messages == 0 => Does::GoOn(*draft),
            _ => Does::OpenWindow(acting.to_answer()?),
        },
        C::MakeRule => Does::MakeRule(acting.to_answer()?),
        C::ViewSource => Does::ViewSource(acting.to_answer()?),
        C::SaveAs => {
            let subject = &acting.facts().subject;
            let subject = match acting.file() {
                // It has its file's name again.
                Some(file) => file.name.rsplit_once('.').map_or("", |(stem, _)| stem),
                None if acting.facts().hides_subject => HIDDEN_SUBJECT,
                None => subject.as_ref().map_or("", |subject| subject.as_str()),
            };
            Does::SaveAs(acting.to_answer()?, subject.to_owned())
        }
        C::Move if acting.file().is_some() => Does::CopyToFolder,
        C::MoveToInbox => {
            let inbox = acting.data.inbox(acting.facts().account?)?;
            Does::Act(MailAction::MoveTo(inbox.id))
        }
        C::RemoveLabel => Does::Act(MailAction::Categories {
            add: Vec::new(),
            remove: vec![acting.open_label()?.name.clone()],
        }),
        C::Unsnooze => Does::Act(MailAction::Unsnooze),
        C::ToggleFlag => Does::Act(MailAction::Flag(if flags(&now) {
            FlagChange::Set
        } else {
            FlagChange::Clear
        })),
        C::MarkRead => Does::Act(MailAction::Read(true)),
        C::MarkUnread => Does::Act(MailAction::Read(false)),
        C::MoveToOther => Does::Act(MailAction::Focus(Classification::Other)),
        C::MoveToFocused => Does::Act(MailAction::Focus(Classification::Focused)),
        C::Junk => Does::Act(MailAction::Junk),
        C::NotJunk => Does::Act(MailAction::NotJunk),
        // An account that was removed is no step of the history; its toast is newer than any.
        C::Undo if acting.toast_undo => Does::UndoToast,
        C::Undo => Does::Core(ActionCommand::Undo { step: None }),
        C::AcceptInvitation => Does::Answer(InvitationAnswer::Accepted),
        C::TentativeInvitation => Does::Answer(InvitationAnswer::Tentative),
        C::DeclineInvitation => Does::Answer(InvitationAnswer::Declined),
        C::ProposeTime => Does::ProposeTime,
        C::BlockPictures => Does::BlockPictures,
        C::NewFolder => Does::Name(Naming::New(acting.account(false)?)),
        C::NewFolderInside => Does::Name(Naming::Inside(about?)),
        C::RenameFolder => Does::Name(Naming::Rename(about?)),
        C::DeleteFolder => Does::Core(ActionCommand::DeleteFolder { folder: about? }),
        C::EmptyFolder => Does::Core(ActionCommand::EmptyFolder { folder: about? }),
        C::MarkAllRead => {
            let scope = about.map(ListScope::Folder).or(now.list)?;
            Does::Core(ActionCommand::MarkAllRead { scope })
        }
        C::AddFavourite => Does::Favourite(about?, true),
        C::RemoveFavourite => Does::Favourite(about?, false),
        C::ToggleReadingPane => Does::ReadingPane,
        C::OpenSharedCalendar => Does::SharedCalendar,
        C::DarkTheme => Does::Theme(ThemePreference::Dark),
        C::LightTheme => Does::Theme(ThemePreference::Light),
        C::SystemTheme => Does::Theme(ThemePreference::System),
        C::NewMail => Does::Write(acting.account(false)),
        C::Reply => Does::Respond(acting.to_answer()?, AnswerKind::Reply),
        C::ReplyAll => Does::Respond(acting.to_answer()?, AnswerKind::ReplyAll),
        C::Forward => Does::Respond(acting.to_answer()?, AnswerKind::Forward),
        _ => Does::Window,
    })
}

/// Whether messages leave where they are with this: another one is selected then. A label's own list has them wherever they lie, but for
/// the bin and Spam, as long as they have the label.
pub(crate) fn takes_out(action: &MailAction, acting: &Acting) -> bool {
    if let Some(label) = acting.open_label() {
        let last_stop = |folder: FolderId| {
            acting.data.folder(folder).is_some_and(|(_, folder)| {
                matches!(
                    folder.role,
                    FolderRole::DeletedItems | FolderRole::JunkEmail
                )
            })
        };
        return match action {
            MailAction::Categories { remove, .. } => {
                remove.iter().any(|name| name.key() == label.name.key())
            }
            MailAction::MoveTo(folder) => last_stop(*folder),
            action => matches!(action, MailAction::Delete | MailAction::Junk),
        };
    }
    // In a folder of the user's, in Sent and in All Mail a label only comes on.
    if matches!(action, MailAction::MoveToLabel(_)) {
        return acting.leaves_for_a_label();
    }
    !matches!(
        action,
        MailAction::Read(_)
            | MailAction::Flag(_)
            | MailAction::Categories { .. }
            // It is asked about first.
            | MailAction::DeleteForever
    )
}

#[cfg(test)]
mod tests {
    use my_mail_core::commands::find;
    use my_mail_core::{CategoryName, Event, ReadingTarget};

    use super::super::acting::tests::{acting, choose, with_labels};
    use super::super::mail_data::tests::folder_id;
    use super::super::reading_room::Place;
    use super::*;

    #[test]
    fn every_key_of_what_is_built_has_its_row() {
        let ids: Vec<&str> = rows().map(|(command, _)| command.id.id()).collect();
        for id in [
            "archive",
            "undo",
            "move",
            "command-palette",
            "shortcuts",
            "sync-now",
        ] {
            assert!(ids.contains(&id), "{id}");
        }
        assert!(ids.contains(&"new-mail") && ids.contains(&"reply"));
        assert!(offered().any(|command| command.id == CommandId::ViewSource));
        // A key belongs to one command.
        let mut keys: Vec<&str> = rows().map(|(_, keys)| keys).collect();
        let all = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), all);
        assert!(offered().all(|command| find(command.id.id()).is_some()));
    }

    #[test]
    fn nothing_is_stepped_through_under_the_agenda() {
        let (mut acting, ..) = acting();
        assert!(ready(CommandId::NextMessage, &acting));
        assert_eq!(
            does(CommandId::PreviousMessage, None, &acting),
            Some(Does::Step(-1))
        );
        acting.agenda = true;
        assert!(!ready(CommandId::NextMessage, &acting));
        assert_eq!(does(CommandId::NextTab, None, &acting), None);
        assert_eq!(does(CommandId::SyncNow, None, &acting), Some(Does::SyncNow));
    }

    #[test]
    fn some_keys_are_the_contacts_while_they_are_shown() {
        let (mut acting, work, _) = acting();
        choose(&mut acting, work.id, 1, 1);
        assert!(key_ready(CommandId::NewMail, "Ctrl+N", &acting));
        assert!(key_ready(CommandId::Delete, "Delete", &acting));
        acting.contacts = true;
        assert!(!key_ready(CommandId::NewMail, "Ctrl+N", &acting));
        for keys in ["Ctrl+N", "Ctrl+R", "F2", "Delete"] {
            assert!(
                taken_by(KeyPlace::Contacts, keys, Keyboard::Linux),
                "{keys}"
            );
        }
        assert!(taken_by(KeyPlace::Contacts, "Backspace", Keyboard::Mac));
        assert!(
            !taken_by(KeyPlace::Contacts, "Ctrl+S", Keyboard::Mac),
            "only its form's"
        );
        assert!(key_ready(CommandId::NewMail, "Ctrl+Shift+M", &acting));
        assert!(ready(CommandId::NewMail, &acting), "the palette offers it");
        assert!(ready(CommandId::NextMessage, &acting), "the next person");
        // The messages under them are left alone.
        for id in [CommandId::Archive, CommandId::Delete, CommandId::Reply] {
            assert!(!ready(id, &acting), "{id:?}");
        }
        // A window of a message in front has its own keys.
        acting.in_window = true;
        assert!(key_ready(CommandId::NewMail, "Ctrl+N", &acting));
    }

    #[test]
    fn the_reading_pane_is_hidden_where_there_is_one() {
        let (mut acting, ..) = acting();
        let toggled = |acting: &Acting| does(CommandId::ToggleReadingPane, None, acting);
        assert_eq!(toggled(&acting), Some(Does::ReadingPane));
        acting.agenda = true;
        assert_eq!(toggled(&acting), None);
        acting.agenda = false;
        acting.one_pane = true;
        assert_eq!(toggled(&acting), None);
        for id in [
            CommandId::AutomaticReplies,
            CommandId::ImportExport,
            CommandId::About,
        ] {
            assert_eq!(does(id, None, &acting), Some(Does::Window));
        }
        let has_main_menu = !crate::system::is_mac();
        assert_eq!(
            does(CommandId::MainMenu, None, &acting),
            has_main_menu.then_some(Does::Window)
        );
        assert_eq!(
            offered().any(|command| command.id == CommandId::MainMenu),
            has_main_menu,
            "a Mac has its menu bar in its place"
        );
        acting.in_window = true;
        assert_eq!(
            does(CommandId::MainMenu, None, &acting),
            None,
            "F10 is the main window's"
        );
    }

    #[test]
    fn a_colleague_s_calendar_is_opened_from_everywhere_in_the_main_window() {
        let (mut acting, _, home) = acting();
        let does_it = |acting: &Acting| does(CommandId::OpenSharedCalendar, None, acting);
        assert_eq!(does_it(&acting), Some(Does::SharedCalendar));
        acting.agenda = true;
        assert_eq!(does_it(&acting), Some(Does::SharedCalendar));
        acting.in_window = true;
        assert_eq!(does_it(&acting), None);
        acting.in_window = false;
        acting.apply(&Event::Accounts(vec![home]));
        assert_eq!(does_it(&acting), None, "no account has it");
    }

    #[test]
    fn commands_act_on_what_is_selected() {
        let (mut acting, work, _) = acting();
        assert_eq!(does(CommandId::Archive, None, &acting), None);
        choose(&mut acting, work.id, 1, 2);
        let act = |id| does(id, None, &acting);
        assert_eq!(
            act(CommandId::Archive),
            Some(Does::Act(MailAction::Archive))
        );
        assert_eq!(
            act(CommandId::ToggleFlag),
            Some(Does::Act(MailAction::Flag(FlagChange::Set)))
        );
        assert_eq!(act(CommandId::MarkRead), None, "they are");
        assert_eq!(
            act(CommandId::MarkUnread),
            Some(Does::Act(MailAction::Read(false)))
        );
        assert_eq!(act(CommandId::MoveToInbox), None, "they are there");
        assert_eq!(act(CommandId::Move), Some(Does::Window));
        assert_eq!(act(CommandId::Reply), None);
        acting.did(&MailAction::Flag(FlagChange::Set));
        assert_eq!(
            does(CommandId::ToggleFlag, None, &acting),
            Some(Does::Act(MailAction::Flag(FlagChange::Clear)))
        );
        choose(&mut acting, work.id, 2, 1);
        assert_eq!(
            does(CommandId::MoveToInbox, None, &acting),
            Some(Does::Act(MailAction::MoveTo(folder_id(1))))
        );
    }

    #[test]
    fn what_is_read_is_saved_and_its_source_shown() {
        let (mut acting, work, _) = acting();
        assert_eq!(does(CommandId::ViewSource, None, &acting), None);
        assert_eq!(does(CommandId::MakeRule, None, &acting), None);
        choose(&mut acting, work.id, 1, 1);
        let read = MessageId::from_raw(7).unwrap();
        acting.reading = Some(ReadingTarget::Message(read));
        let mut choice = acting.choice().clone();
        choice.selection = Some(my_mail_core::Selection::Messages(vec![read]));
        choice.known.subject = Some(my_mail_core::Subject::new("Plans"));
        acting.choose(choice);
        for in_window in [false, true] {
            acting.in_window = in_window;
            assert_eq!(
                does(CommandId::ViewSource, None, &acting),
                Some(Does::ViewSource(read))
            );
            assert_eq!(
                does(CommandId::SaveAs, None, &acting),
                Some(Does::SaveAs(read, "Plans".to_owned()))
            );
        }
        // The file stays encrypted, and its name doesn't tell what is inside.
        let mut choice = acting.choice().clone();
        choice.known.hides_subject = true;
        // What is known of a selection that stays is not heard again.
        acting.choose(super::super::acting::Choice::default());
        acting.choose(choice);
        assert_eq!(
            does(CommandId::SaveAs, None, &acting),
            Some(Does::SaveAs(read, "Encrypted message".to_owned()))
        );
        assert_eq!(
            does(CommandId::MakeRule, None, &acting),
            None,
            "over the main window"
        );
        acting.in_window = false;
        assert_eq!(
            does(CommandId::MakeRule, None, &acting),
            Some(Does::MakeRule(read))
        );
        choose(&mut acting, work.id, 1, 2);
        assert_eq!(does(CommandId::SaveAs, None, &acting), None, "one only");
    }

    #[test]
    fn a_message_that_is_a_file_is_answered_saved_and_copied() {
        let (mut acting, ..) = acting();
        let read = MessageId::from_raw(7).unwrap();
        acting.reading = Some(ReadingTarget::Message(read));
        acting.files = vec![super::super::acting::OpenFile {
            message: read,
            path: "/files/offer 2014.eml".into(),
            name: "offer 2014.eml".to_owned(),
        }];
        assert!(acting.file().is_none(), "the main window shows no files");
        acting.in_window = true;
        // As the hub does it when a window comes to the front.
        acting.choose(super::super::acting::Choice {
            selection: Some(my_mail_core::Selection::Messages(vec![read])),
            ..Default::default()
        });
        let does = |id| does(id, None, &acting);
        assert_eq!(
            does(CommandId::Reply),
            Some(Does::Respond(read, AnswerKind::Reply))
        );
        assert_eq!(does(CommandId::Move), Some(Does::CopyToFolder));
        assert_eq!(
            does(CommandId::SaveAs),
            Some(Does::SaveAs(read, "offer 2014".to_owned()))
        );
        assert_eq!(does(CommandId::ViewSource), Some(Does::ViewSource(read)));
        for id in [
            CommandId::Archive,
            CommandId::Delete,
            CommandId::Snooze,
            CommandId::ToggleFlag,
            CommandId::MarkRead,
            CommandId::MarkUnread,
            CommandId::Categories,
        ] {
            assert_eq!(does(id), None, "{id:?}");
            assert!(!acting.offered(id) && !ready(id, &acting));
        }
        assert!(acting.offered(CommandId::Forward) && !acting.offered(CommandId::Move));
    }

    #[test]
    fn what_is_read_is_answered_and_new_mail_is_from_the_account_looked_at() {
        let (mut acting, work, home) = acting();
        assert_eq!(
            does(CommandId::Reply, None, &acting),
            None,
            "nothing is read"
        );
        assert!(!ready(CommandId::Forward, &acting));
        choose(&mut acting, home.id, 21, 1);
        let read = MessageId::from_raw(7).unwrap();
        acting.reading = Some(ReadingTarget::Message(read));
        for (id, kind) in [
            (CommandId::Reply, AnswerKind::Reply),
            (CommandId::ReplyAll, AnswerKind::ReplyAll),
            (CommandId::Forward, AnswerKind::Forward),
        ] {
            assert_eq!(does(id, None, &acting), Some(Does::Respond(read, kind)));
        }
        let new = |acting: &Acting| does(CommandId::NewMail, None, acting);
        assert_eq!(new(&acting), Some(Does::Write(Some(work.id))));
        acting.list.scope = Some(ListScope::Folder(folder_id(21)));
        assert_eq!(new(&acting), Some(Does::Write(Some(home.id))));
        choose(&mut acting, work.id, 1, 1);
        acting.agenda = true;
        assert!(new(&acting).is_some(), "from anywhere");
        assert_eq!(
            does(CommandId::Reply, None, &acting),
            None,
            "it is not on screen"
        );
        acting.agenda = false;
        acting.place = Place::Outbox;
        assert_eq!(does(CommandId::Reply, None, &acting), None);
        assert_eq!(does(CommandId::Archive, None, &acting), None);
    }

    #[test]
    fn a_window_of_a_message_has_what_is_done_with_it() {
        let (mut acting, work, _) = acting();
        assert_eq!(
            does(CommandId::OpenWindow, None, &acting),
            None,
            "none is open"
        );
        choose(&mut acting, work.id, 1, 1);
        assert!(ready(CommandId::Archive, &acting));
        assert!(ready(CommandId::CommandPalette, &acting));
        acting.in_window = true;
        for id in [
            CommandId::Archive,
            CommandId::Delete,
            CommandId::NewMail,
            CommandId::ZoomIn,
            CommandId::CommandPalette,
            CommandId::Shortcuts,
        ] {
            assert!(ready(id, &acting), "{id:?}");
        }
        for id in [
            CommandId::OpenWindow,
            CommandId::NextMessage,
            CommandId::NextTab,
            CommandId::Search,
            CommandId::NewFolder,
            CommandId::GoToFolder,
            CommandId::OpenSettings,
        ] {
            assert!(!ready(id, &acting), "{id:?} is the main window's");
        }
    }

    #[test]
    fn folder_commands_act_on_the_open_folder_or_the_one_named() {
        let (acting, work, _) = acting();
        assert_eq!(
            does(CommandId::RenameFolder, None, &acting),
            None,
            "the Inbox"
        );
        let clients = folder_id(7);
        let of = |id| does(id, Some(clients), &acting);
        assert_eq!(
            of(CommandId::RenameFolder),
            Some(Does::Name(Naming::Rename(clients)))
        );
        assert_eq!(
            of(CommandId::NewFolderInside),
            Some(Does::Name(Naming::Inside(clients)))
        );
        assert_eq!(
            of(CommandId::DeleteFolder),
            Some(Does::Core(ActionCommand::DeleteFolder { folder: clients }))
        );
        assert_eq!(
            of(CommandId::AddFavourite),
            Some(Does::Favourite(clients, true))
        );
        assert_eq!(of(CommandId::RemoveFavourite), None);
        assert_eq!(
            does(CommandId::NewFolder, None, &acting),
            Some(Does::Name(Naming::New(work.id)))
        );
        assert_eq!(
            does(CommandId::MarkAllRead, None, &acting),
            Some(Does::Core(ActionCommand::MarkAllRead {
                scope: ListScope::Folder(folder_id(1))
            }))
        );
    }

    #[test]
    fn undo_takes_back_what_the_toast_offers_first() {
        let (mut acting, ..) = acting();
        assert_eq!(does(CommandId::Undo, None, &acting), None);
        acting.toast_undo = true;
        assert_eq!(does(CommandId::Undo, None, &acting), Some(Does::UndoToast));
    }

    #[test]
    fn only_what_moves_messages_takes_them_out() {
        let (acting, ..) = acting();
        assert!(takes_out(&MailAction::Archive, &acting));
        assert!(takes_out(&MailAction::MoveTo(folder_id(1)), &acting));
        for stays in [
            MailAction::Read(true),
            MailAction::Flag(FlagChange::Set),
            MailAction::DeleteForever,
        ] {
            assert!(!takes_out(&stays, &acting), "{stays:?}");
        }
    }

    #[test]
    fn the_zoom_goes_in_steps_between_its_ends() {
        assert_eq!(Zoom::In.from(100), 110);
        assert_eq!(Zoom::Out.from(100), 90);
        assert_eq!(Zoom::In.from(105), 110);
        assert_eq!(Zoom::Out.from(50), 50);
        assert_eq!(Zoom::In.from(200), 200);
        assert_eq!(Zoom::Reset.from(175), 100);
    }

    #[test]
    fn a_label_comes_off_in_its_own_list_and_takes_the_message_out() {
        let (mut acting, home) = with_labels();
        choose(&mut acting, home.id, 21, 1);
        let travel = CategoryName::new("Travel").expect("a name");
        let remove = |name: &CategoryName| MailAction::Categories {
            add: Vec::new(),
            remove: vec![name.clone()],
        };
        assert_eq!(
            does(CommandId::RemoveLabel, None, &acting),
            Some(Does::Act(remove(&travel)))
        );
        // The list has the label's messages wherever they are.
        assert!(!takes_out(&MailAction::Archive, &acting));
        assert!(!takes_out(
            &MailAction::MoveToLabel(travel.clone()),
            &acting
        ));
        assert!(!takes_out(&MailAction::MoveTo(folder_id(23)), &acting));
        assert!(takes_out(&MailAction::Delete, &acting));
        assert!(takes_out(&MailAction::Junk, &acting));
        assert!(
            takes_out(&MailAction::MoveTo(folder_id(22)), &acting),
            "into the bin"
        );
        assert!(takes_out(&remove(&travel), &acting));
        let other = CategoryName::new("Receipts").expect("a name");
        assert!(!takes_out(&remove(&other), &acting));
        // In a folder it is the other way round.
        acting.list.scope = Some(my_mail_core::ListScope::Folder(folder_id(21)));
        assert_eq!(does(CommandId::RemoveLabel, None, &acting), None);
        assert!(takes_out(&MailAction::MoveToLabel(travel.clone()), &acting));
        assert!(!takes_out(&remove(&travel), &acting));
        choose(&mut acting, home.id, 22, 2);
        assert!(
            takes_out(&MailAction::MoveToLabel(travel.clone()), &acting),
            "out of the bin"
        );
        choose(&mut acting, home.id, 23, 3);
        assert!(
            !takes_out(&MailAction::MoveToLabel(travel), &acting),
            "it stays there"
        );
    }
}
