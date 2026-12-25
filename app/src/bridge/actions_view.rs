//! What `Actions` shows (DESIGN §3.12): the selection in words, the lines of the menus, the question
//! before something final, the folder whose name is typed, and what a drag would do. Plain Rust,
//! tested without Qt.

use my_mail_core::commands::{
    AccountRow, CommandId, FavouriteRow, MenuLine, PaneLine, PaneRow, Situation, command, label,
    main_menu, message_menu, more_menu, pane_menu, selected, several_actions,
};
use my_mail_core::{
    AccountId, ActionCommand, CategoryName, FolderId, FolderProblem, FolderRole, Question,
    QuestionKind, SelectionFacts, category_colour_id, drag_text, message_count, question_words,
};

use super::acting::{Acting, RowMarks};
use super::actions_text::{flagged, folder_problem, snoozed};
use super::commands_view::Naming;
use super::folders_view::Key;
use super::message_text::HERE;
use super::when::Calendar;

/// A line of a menu, a quick action, or a button of the selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) group: i32,
    pub(crate) command: &'static str,
    pub(crate) text: String,
    pub(crate) keys: &'static str,
    pub(crate) icon: &'static str,
    pub(crate) destructive: bool,
    /// It can be done now; what cannot rests.
    pub(crate) available: bool,
    /// It is so already (the flag is set).
    pub(crate) on: bool,
}

impl Entry {
    fn new(group: i32, command: &'static str, text: impl Into<String>, keys: &'static str) -> Self {
        Self {
            group,
            command,
            text: text.into(),
            keys,
            icon: "",
            destructive: false,
            available: true,
            on: false,
        }
    }
}

impl From<MenuLine> for Entry {
    fn from(line: MenuLine) -> Self {
        Self {
            group: i32::try_from(line.group).unwrap_or(0),
            command: line.command.id(),
            text: line.text,
            keys: line.keys,
            icon: line.icon,
            destructive: line.destructive,
            available: line.available,
            on: false,
        }
    }
}

impl From<PaneLine> for Entry {
    fn from(line: PaneLine) -> Self {
        Self {
            destructive: line.destructive,
            available: line.available,
            ..Self::new(
                i32::try_from(line.group).unwrap_or(0),
                line.id,
                line.text,
                line.keys,
            )
        }
    }
}

/// The object's properties.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) count: i32,
    pub(crate) selecting: bool,
    pub(crate) everything: bool,
    pub(crate) selected_text: String,
    pub(crate) select_all_text: String,
    pub(crate) several_text: String,
    pub(crate) several_note: String,
    pub(crate) several_actions: Vec<Entry>,
    pub(crate) asking: bool,
    pub(crate) question: [String; 3],
    pub(crate) edit_row: i32,
    pub(crate) edit_text: String,
    pub(crate) edit_problem: String,
    pub(crate) drag_text: String,
}

/// What is said over the message that is read (DESIGN §3.12, §3.13).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Notes {
    /// It is in Junk Email.
    pub(crate) junk: bool,
    /// "Flagged · due Friday 18 December".
    pub(crate) flag: String,
    /// "Back in Inbox tomorrow at 08:00".
    pub(crate) snooze: String,
    /// They are labels.
    pub(crate) labels: bool,
    /// Its categories, with their colours in `Theme`.
    pub(crate) categories: Vec<(CategoryName, &'static str)>,
}

/// The notes of the one message, or conversation, that is selected.
pub(crate) fn notes(acting: &Acting, calendar: &Calendar) -> Notes {
    let facts = acting.facts();
    if acting.choice().selecting || acting.agenda || acting.contacts || facts.messages == 0 {
        return Notes::default();
    }
    let known = facts
        .account
        .map_or(&[][..], |account| acting.categories(account));
    let categories = facts.categories.iter().map(|(name, _)| {
        let key = name.key();
        let one = known.iter().find(|one| one.name.key() == key);
        let colour = one.map_or("", |one| category_colour_id(one.colour));
        (name.clone(), colour)
    });
    Notes {
        junk: acting.situation().selected_in == Some(FolderRole::JunkEmail),
        flag: facts
            .flag_dates
            .map_or_else(String::new, |dates| flagged(dates, calendar)),
        snooze: facts
            .snoozed_until
            .map_or_else(String::new, |until| snoozed(until, calendar)),
        labels: facts
            .account
            .is_some_and(|account| acting.data.has_labels(account)),
        categories: categories.collect(),
    }
}

/// A folder's name being typed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Edit {
    naming: Naming,
    account: AccountId,
    text: String,
    problem: String,
    /// What was sent and waits for its answer.
    asked: Option<(u64, String)>,
}

#[derive(Debug, Default)]
pub(crate) struct ActionsView {
    question: Option<Question>,
    edit: Option<Edit>,
}

/// What became of a typed name.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Typed {
    /// The core is asked.
    Ask(ActionCommand),
    /// Nothing is to be done: the field closes.
    Close,
    /// It stays open.
    Stay,
}

impl ActionsView {
    /// The core asks before something final; a newer question replaces the one before.
    pub(crate) fn ask(&mut self, question: Question) {
        self.question = Some(question);
    }

    /// The answer, to be sent; and whether it deletes the selected messages.
    pub(crate) fn answer(&mut self, yes: bool) -> Option<(ActionCommand, bool)> {
        let question = self.question.take()?;
        let messages = yes && question.kind == QuestionKind::Messages;
        let answer = ActionCommand::Answer {
            question: question.question,
            yes,
        };
        Some((answer, messages))
    }

    /// A folder's name is typed from now on; false when the folder is gone.
    pub(crate) fn name(&mut self, naming: Naming, acting: &Acting) -> bool {
        let of = |folder: FolderId| acting.data.folder(folder);
        let edit = match naming {
            Naming::New(account) => Some((account, "New folder".to_owned())),
            Naming::Inside(folder) => of(folder).map(|(account, _)| (account, "New folder".into())),
            Naming::Rename(folder) => {
                of(folder).map(|(account, row)| (account, row.name.as_str().to_owned()))
            }
        };
        self.edit = edit.map(|(account, text)| Edit {
            naming,
            account,
            text,
            problem: String::new(),
            asked: None,
        });
        self.edit.is_some()
    }

    /// The name was typed.
    pub(crate) fn accept(&mut self, name: &str, request: u64) -> Typed {
        let Some(edit) = &mut self.edit else {
            return Typed::Stay;
        };
        if edit.asked.is_some() {
            return Typed::Stay;
        }
        let trimmed = name.trim();
        if matches!(edit.naming, Naming::Rename(_)) && trimmed == edit.text {
            self.edit = None;
            return Typed::Close;
        }
        // The same refusal again has to be told again.
        edit.problem.clear();
        let name = trimmed.to_owned();
        let command = match edit.naming {
            Naming::New(account) => ActionCommand::CreateFolder {
                request,
                account,
                parent: None,
                name: name.clone(),
                then_move: None,
            },
            Naming::Inside(folder) => ActionCommand::CreateFolder {
                request,
                account: edit.account,
                parent: Some(folder),
                name: name.clone(),
                then_move: None,
            },
            Naming::Rename(folder) => ActionCommand::RenameFolder {
                request,
                folder,
                name: name.clone(),
            },
        };
        edit.asked = Some((request, name));
        Typed::Ask(command)
    }

    /// The core's answer; true when the field closes.
    pub(crate) fn answered(
        &mut self,
        request: u64,
        result: &Result<FolderId, FolderProblem>,
    ) -> bool {
        let Some(edit) = &mut self.edit else {
            return false;
        };
        let Some((_, name)) = edit.asked.take_if(|(asked, _)| *asked == request) else {
            return false;
        };
        if let Err(problem) = result {
            edit.problem = folder_problem(problem, &name);
            return false;
        }
        self.edit = None;
        true
    }

    /// The name is not wanted; true when one was typed.
    pub(crate) fn cancel(&mut self) -> bool {
        self.edit.take().is_some()
    }

    pub(crate) fn face(&self, acting: &Acting) -> Face {
        let choice = acting.choice();
        let facts = acting.facts();
        let selecting = choice.selecting && !acting.agenda && !acting.contacts;
        let count = if selecting { selected(facts) } else { 0 };
        let mut face = Face {
            count: i32::try_from(count).unwrap_or(i32::MAX),
            selecting,
            everything: selecting && choice.everything,
            edit_row: -1,
            drag_text: drag_text(facts),
            ..Face::default()
        };
        if selecting {
            face.selected_text = format!("{count} selected");
            if !choice.everything {
                face.select_all_text = match choice.total {
                    Some(total) => format!("Select all {total}"),
                    None => "Select all".to_owned(),
                };
            }
            if count > 0 {
                face.several_text = format!("{} selected", message_count(count));
                face.several_note = note(facts, acting);
                let now = acting.situation();
                let actions = several_actions(&now, |id| acting.offered(id));
                face.several_actions = actions.into_iter().map(Entry::from).collect();
            }
        }
        if let Some(asked) = &self.question {
            face.asking = true;
            face.question = question_words(asked);
        }
        if let Some(edit) = &self.edit {
            let row = |key: Key| acting.pane.iter().position(|row| row.key == key);
            let at = match edit.naming {
                Naming::New(_) | Naming::Inside(_) => row(Key::New(edit.account)),
                Naming::Rename(folder) => {
                    row(Key::Folder(folder)).or_else(|| row(Key::Favourite(folder)))
                }
            };
            face.edit_row = at.and_then(|at| i32::try_from(at).ok()).unwrap_or(-1);
            face.edit_text.clone_from(&edit.text);
            face.edit_problem.clone_from(&edit.problem);
        }
        face
    }
}

/// "5 unread · all in Inbox".
fn note(facts: &SelectionFacts, acting: &Acting) -> String {
    if facts.messages == 0 {
        return HERE.to_owned();
    }
    let unread = match facts.unread {
        0 => "All read".to_owned(),
        unread if unread == facts.messages => "All unread".to_owned(),
        unread => format!("{unread} unread"),
    };
    let place = facts
        .folder
        .and_then(|folder| acting.data.folder(folder))
        .map(|(_, folder)| folder.name.as_str());
    match place {
        Some(place) if facts.messages > 1 => format!("{unread} · all in {place}"),
        Some(place) => format!("{unread} · in {place}"),
        None => format!("{unread} · in several folders"),
    }
}

/// The menu of the selected messages.
pub(crate) fn message_entries(acting: &Acting) -> Vec<Entry> {
    let lines = message_menu(&acting.situation(), |id| acting.offered(id));
    lines.into_iter().map(Entry::from).collect()
}

/// The main menu: what cannot be done now rests.
pub(crate) fn main_entries(acting: &Acting) -> Vec<Entry> {
    let lines = main_menu(&acting.situation(), |id| acting.offered(id));
    lines.into_iter().map(Entry::from).collect()
}

/// The toolbar's More menu.
pub(crate) fn more_entries(acting: &Acting) -> Vec<Entry> {
    let lines = more_menu(&acting.situation(), |id| acting.offered(id));
    lines
        .into_iter()
        .map(Entry::from)
        .map(|mut entry| {
            // One sender is named; several are blocked together.
            if entry.command == CommandId::BlockPictures.id()
                && let [sender] = &acting.allowed_senders[..]
            {
                entry.text = format!("Block pictures from {sender}");
            }
            entry
        })
        .collect()
}

/// The menu of a row of the folder pane, or of the space under them (-1).
pub(crate) fn folder_entries(row: i32, acting: &Acting) -> Vec<Entry> {
    let menu = |row: &PaneRow<'_>| -> Vec<Entry> {
        let lines = pane_menu(row, |id| acting.offered(id));
        lines.into_iter().map(Entry::from).collect()
    };
    let Some(at) = acting.pane_row(row) else {
        let account = acting.account(false);
        return menu(&PaneRow::Space(
            account.map(|account| acting.data.name(account)),
        ));
    };
    match at.key {
        Key::AllInboxes => {
            let unread = acting.data.favourites();
            menu(&PaneRow::AllInboxes(unread.map_or(0, |favourites| {
                favourites.counts.all_inboxes_unread
            })))
        }
        Key::Flagged | Key::Drafts => menu(&PaneRow::Gathered),
        Key::Favourite(folder) => {
            let shown = acting.shown_favourites();
            menu(&PaneRow::Favourite(FavouriteRow {
                unread: acting.folder_facts(folder).map_or(0, |one| one.unread),
                first: shown.first().is_none_or(|one| *one == folder),
                last: shown.last().is_none_or(|one| *one == folder),
            }))
        }
        Key::Folder(folder) => menu(&PaneRow::Folder(&acting.situation_of(folder))),
        Key::Account(account) => {
            let accounts = acting.data.accounts();
            menu(&PaneRow::Account(AccountRow {
                expanded: at.expanded,
                has_folders: acting.data.tree(account).is_some(),
                unread: acting.data.has_unread(account),
                needs_sign_in: at.needs_sign_in,
                first: accounts.first().is_none_or(|one| one.id == account),
                last: accounts.last().is_none_or(|one| one.id == account),
            }))
        }
        Key::Label(label) => {
            let label = acting.data.label(label);
            menu(&PaneRow::Label(label.map_or(0, |(_, one)| one.unread)))
        }
        Key::Loading(_) | Key::New(_) | Key::Labels(_) | Key::Outbox => Vec::new(),
    }
}

/// What the pointer finds on a row of the list: archive, delete and flag. A draft that only this computer
/// has is deleted, and nothing else.
pub(crate) fn quick_actions(row: i32, acting: &Acting) -> Vec<Entry> {
    let RowMarks { flagged, here } = acting.row_marks(row);
    let open = acting.situation().folder;
    let now = Situation {
        selection: SelectionFacts {
            messages: 1,
            flagged: u32::from(flagged),
            ..SelectionFacts::default()
        },
        selected_in: open.as_ref().map(|folder| folder.role),
        selected_in_trash: open.is_some_and(|folder| folder.in_trash),
        ..Situation::default()
    };
    let archived = now.selected_in == Some(FolderRole::Archive);
    [CommandId::Archive, CommandId::Delete, CommandId::ToggleFlag]
        .into_iter()
        .filter(|id| !(archived && *id == CommandId::Archive))
        .filter(|id| !here || *id == CommandId::Delete)
        .map(|id| {
            let one = command(id);
            Entry {
                icon: one.icon,
                on: id == CommandId::ToggleFlag && flagged,
                ..Entry::new(0, id.id(), label(id, &now), one.shown_keys())
            }
        })
        .collect()
}

/// "Move to Projects", with the folder's name marked; nothing where a drop is not taken.
pub(crate) fn drop_text(row: i32, acting: &Acting) -> (String, String) {
    acting
        .takes(row)
        .map_or_else(Default::default, |(_, name)| my_mail_core::drop_text(name))
}

#[cfg(test)]
mod tests {
    use my_mail_core::writing::DraftId;
    use my_mail_core::{Activity, Day, FlagDates, ListScope, QuestionId, Selection, Timestamp};

    use super::super::acting::PaneRow as PaneRowOf;
    use super::super::acting::tests::{acting, choose};
    use super::super::mail_data::tests::{activity, folder_id, sync};
    use super::super::when::tests::{NOW, calendar};
    use super::*;

    fn commands(entries: &[Entry]) -> Vec<&'static str> {
        entries.iter().map(|entry| entry.command).collect()
    }

    #[test]
    fn several_messages_are_said_in_words() {
        let (mut acting, work, _) = acting();
        let view = ActionsView::default();
        assert_eq!(view.face(&acting).edit_row, -1);
        choose(&mut acting, work.id, 1, 12);
        let face = view.face(&acting);
        assert_eq!((face.count, face.selecting), (12, true));
        assert_eq!(face.selected_text, "12 selected");
        assert_eq!(face.select_all_text, "Select all 214");
        assert_eq!(face.several_text, "12 messages selected");
        assert_eq!(face.several_note, "All read · all in Inbox");
        assert_eq!(face.drag_text, "12 messages");
        assert_eq!(face.several_actions[0].command, "archive");
        let mut choice = acting.choice().clone();
        choice.known.unread = 5;
        choice.known.folder = None;
        choice.everything = true;
        choice.total = None;
        choice.selection = None;
        acting.choose(choice.clone());
        let face = view.face(&acting);
        assert_eq!(face.several_note, "5 unread · in several folders");
        assert_eq!(face.select_all_text, "", "they are all selected");
        choice.everything = false;
        acting.choose(choice);
        assert_eq!(view.face(&acting).select_all_text, "Select all");
        acting.agenda = true;
        assert_eq!(view.face(&acting).count, 0);
    }

    #[test]
    fn drafts_of_this_computer_are_counted_and_only_deleted() {
        let (mut acting, work, _) = acting();
        let draft = |id| DraftId::from_raw(id).unwrap();
        choose(&mut acting, work.id, 1, 0);
        let mut choice = acting.choice().clone();
        choice.selecting = true;
        choice.known.drafts_here = vec![draft(4), draft(5)];
        choice.selection = None;
        acting.choose(choice.clone());
        let face = ActionsView::default().face(&acting);
        assert_eq!((face.count, face.selected_text.as_str()), (2, "2 selected"));
        assert_eq!(face.several_text, "2 messages selected");
        assert_eq!(face.several_note, "On this computer");
        assert_eq!(face.drag_text, "", "they go nowhere");
        // With messages of the server.
        choice.known.messages = 3;
        choice.selection = Some(Selection::Messages(Vec::new()));
        acting.choose(choice);
        let face = ActionsView::default().face(&acting);
        assert_eq!(face.count, 5);
        let actions = commands(&face.several_actions);
        assert!(actions.contains(&"archive") && actions.contains(&"delete"));
    }

    #[test]
    fn one_message_is_no_selection_of_several() {
        let (mut acting, work, _) = acting();
        choose(&mut acting, work.id, 1, 1);
        let face = ActionsView::default().face(&acting);
        assert_eq!((face.count, face.selecting), (0, false));
        assert_eq!(face.several_text, "");
        assert_eq!(face.drag_text, "(No subject)");
        assert!(commands(&message_entries(&acting)).contains(&"archive"));
    }

    #[test]
    fn the_main_menu_rests_where_every_account_is_signed_out() {
        let (mut acting, work, home) = acting();
        let lines = |acting: &Acting| {
            let entries = main_entries(acting);
            let line = |entry: &Entry| (entry.command, entry.icon, entry.available);
            entries.iter().map(line).collect::<Vec<_>>()
        };
        assert_eq!(
            lines(&acting),
            [
                ("sync-now", "retry", true),
                ("command-palette", "command", true),
                ("automatic-replies", "away", true),
                ("import-export", "save", true),
                ("open-settings", "settings", true),
                ("shortcuts", "keyboard", true),
                ("new-version", "new-version", true),
                ("about", "info", true),
            ]
        );
        for account in [&work, &home] {
            acting.apply(&sync(account, activity(Activity::NeedsSignIn)));
        }
        assert_eq!(lines(&acting)[0], ("sync-now", "retry", false));
        assert_eq!(lines(&acting).len(), 8);
    }

    #[test]
    fn the_more_menu_names_the_sender_whose_pictures_load() {
        let (mut acting, work, _) = acting();
        choose(&mut acting, work.id, 1, 1);
        assert!(!commands(&more_entries(&acting)).contains(&"block-pictures"));
        acting.allowed_senders = vec!["Aiko".to_owned()];
        let entries = more_entries(&acting);
        let block = entries
            .iter()
            .find(|entry| entry.command == "block-pictures");
        assert_eq!(
            block.map(|entry| entry.text.as_str()),
            Some("Block pictures from Aiko")
        );
    }

    #[test]
    fn the_message_read_says_what_was_done_with_it() {
        let calendar = calendar(NOW);
        let (mut acting, work, _) = acting();
        choose(&mut acting, work.id, 1, 1);
        assert_eq!(notes(&acting, &calendar), Notes::default());
        let mut choice = acting.choice().clone();
        let today = Day::new(2026, 12, 17).unwrap();
        choice.known.flag_dates = Some(FlagDates::until(today, today));
        choice.known.snoozed_until = Some(Timestamp::from_unix_millis(NOW));
        choice.known.categories = vec![(CategoryName::new("Unlisted").unwrap(), 1)];
        choice.selection = None;
        acting.choose(choice.clone());
        let all = notes(&acting, &calendar);
        assert!(all.flag.starts_with("Flagged · due "));
        assert!(all.snooze.starts_with("Back in Inbox "));
        assert_eq!(
            all.categories,
            [(CategoryName::new("Unlisted").unwrap(), "")]
        );
        assert!(!all.junk);
        choice.selecting = true;
        acting.choose(choice);
        assert_eq!(notes(&acting, &calendar), Notes::default());
    }

    #[test]
    fn every_row_of_the_pane_has_its_menu() {
        let (mut acting, ..) = acting();
        acting.list.unread = 7;
        let of = |row| folder_entries(row, &acting);
        assert_eq!(commands(&of(-1)), ["new-folder", "add-account"]);
        assert!(of(-1)[0].text.starts_with("New folder in "));
        assert_eq!(commands(&of(0)), ["open", "mark-all-read"]);
        assert_eq!(
            commands(&of(1)),
            [
                "open",
                "mark-all-read",
                "move-up",
                "move-down",
                "show-in-account",
                "remove-favourite"
            ]
        );
        assert!(!of(1)[1].available, "nothing is unread there");
        assert!(!of(1)[2].available && !of(1)[3].available, "it is alone");
        assert_eq!(
            commands(&of(2)),
            [
                "expand",
                "mark-all-read",
                "new-folder",
                "automatic-replies",
                "sign-in-again",
                "move-up",
                "move-down",
                "account-settings"
            ]
        );
        let rests: Vec<bool> = of(2).iter().map(|entry| entry.available).collect();
        assert_eq!(rests, [true, true, true, true, false, false, true, true]);
        assert_eq!(commands(&of(3))[0], "open");
        assert!(!commands(&of(3)).contains(&"rename-folder"), "the Inbox");
        assert!(commands(&of(6)).contains(&"rename-folder"));
    }

    #[test]
    fn favourites_move_among_themselves() {
        let (mut acting, work, _) = acting();
        let row = |folder| PaneRowOf {
            key: Key::Favourite(folder_id(folder)),
            account: Some(work.id),
            expanded: false,
            needs_sign_in: false,
        };
        acting.pane = [8, 3, 6].map(row).to_vec();
        let can = |at| {
            let entries = folder_entries(at, &acting);
            let of = |id| entries.iter().any(|one| one.command == id && one.available);
            (of("move-up"), of("move-down"))
        };
        assert_eq!(
            [can(0), can(1), can(2)],
            [(false, true), (true, true), (true, false)]
        );
        let beside = |folder, step| acting.favourite_beside(folder_id(folder), step);
        assert_eq!(beside(3, -1), Some(folder_id(8)));
        assert_eq!(beside(3, 1), Some(folder_id(6)));
        assert_eq!(
            (beside(8, -1), beside(6, 1), beside(1, 1)),
            (None, None, None)
        );
    }

    #[test]
    fn the_quick_actions_are_those_of_the_row() {
        let (mut acting, ..) = acting();
        let marks = |flagged, here| RowMarks { flagged, here };
        acting.rows = (
            0,
            vec![marks(false, false), marks(true, false), marks(false, true)],
        );
        let entries = quick_actions(1, &acting);
        assert_eq!(commands(&entries), ["archive", "delete", "toggle-flag"]);
        assert!(entries[2].on && entries[2].text == "Clear flag");
        assert!(!quick_actions(0, &acting)[2].on);
        assert_eq!(commands(&quick_actions(2, &acting)), ["delete"], "a draft");
        acting.list.scope = Some(ListScope::Folder(folder_id(2)));
        assert_eq!(
            commands(&quick_actions(0, &acting)),
            ["delete", "toggle-flag"]
        );
    }

    #[test]
    fn a_drop_says_where_it_goes() {
        let (mut acting, work, _) = acting();
        choose(&mut acting, work.id, 1, 2);
        assert_eq!(
            drop_text(6, &acting),
            ("Move to Clients".to_owned(), "8+7".to_owned())
        );
        assert_eq!(drop_text(3, &acting), (String::new(), String::new()));
    }

    #[test]
    fn a_question_is_answered_once() {
        let mut view = ActionsView::default();
        assert_eq!(view.answer(true), None);
        let question = Question {
            question: QuestionId(3),
            kind: QuestionKind::Messages,
            messages: 3,
        };
        view.ask(question.clone());
        let face = view.face(&Acting::default());
        assert!(face.asking);
        assert_eq!(face.question[0], "Delete 3 messages permanently?");
        let yes = ActionCommand::Answer {
            question: QuestionId(3),
            yes: true,
        };
        assert_eq!(view.answer(true), Some((yes, true)));
        assert_eq!(view.answer(true), None);
        view.ask(question);
        assert_eq!(view.answer(false).map(|(_, deletes)| deletes), Some(false));
    }

    #[test]
    fn a_folder_is_named_in_its_row() {
        let (mut acting, work, _) = acting();
        let mut view = ActionsView::default();
        assert!(!view.name(Naming::Rename(folder_id(99)), &acting));
        assert!(view.name(Naming::Rename(folder_id(7)), &acting));
        let face = view.face(&acting);
        assert_eq!((face.edit_row, face.edit_text.as_str()), (6, "Clients"));
        assert_eq!(view.accept("Clients ", 1), Typed::Close, "nothing changed");
        view.name(Naming::Rename(folder_id(7)), &acting);
        let Typed::Ask(ActionCommand::RenameFolder {
            request: 2, name, ..
        }) = view.accept(" Customers ", 2)
        else {
            panic!("it is renamed");
        };
        assert_eq!(name, "Customers");
        assert_eq!(view.accept("Customers", 3), Typed::Stay, "once");
        assert!(!view.answered(9, &Ok(folder_id(7))));
        assert!(!view.answered(2, &Err(FolderProblem::NameTaken)));
        assert_eq!(
            view.face(&acting).edit_problem,
            "There is already a folder called Customers here."
        );
        view.accept("Customers 2", 4);
        assert_eq!(view.face(&acting).edit_problem, "");
        assert!(view.answered(4, &Ok(folder_id(7))));
        assert!(!view.cancel());
        // A new one has a row of its own.
        view.name(Naming::Inside(folder_id(7)), &acting);
        assert_eq!(view.face(&acting).edit_row, -1, "not in the pane yet");
        let mut row = acting.pane[7].clone();
        row.key = Key::New(work.id);
        acting.pane.insert(7, row);
        assert_eq!(view.face(&acting).edit_row, 7);
        assert!(matches!(
            view.accept("Old", 5),
            Typed::Ask(ActionCommand::CreateFolder {
                parent: Some(_),
                ..
            })
        ));
        assert!(view.cancel());
        assert_eq!(view.accept("Old", 6), Typed::Stay);
        view.name(Naming::New(work.id), &acting);
        assert!(matches!(
            view.accept("Old", 7),
            Typed::Ask(ActionCommand::CreateFolder { parent: None, .. })
        ));
    }
}
