//! What the command palette lists, marks and runs (DESIGN §3.4). What is found and in which order is
//! the core's (`palette`); this holds the step, the mark and the words. Plain Rust, tested without Qt.

use my_mail_core::commands::{COMMANDS, CommandId};
use my_mail_core::palette::{self, Hit, Palette, Target};
use my_mail_core::{
    AccountId, ActionCommand, FolderId, LabelId, MailAction, ThemePreference, TimeZone, Timestamp,
    utf16_marks,
};

use super::acting::Acting;
use super::shortcuts_view::{found, heard, marks};
use super::time_choices_view::snooze_choices;
use super::when::Calendar;

/// More lines than anybody reads.
const MOST: usize = 50;

/// What a line does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Does {
    Run(CommandId),
    Open(FolderId),
    OpenLabel(LabelId),
    OpenAccount(AccountId),
    Act(MailAction),
    Core(ActionCommand),
    Setting(String),
    /// Mail is searched for this.
    Search(String),
    /// The day and the time are chosen in the calendar.
    SnoozeDate,
}

/// A row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line {
    target: Option<Target>,
    does: Option<Does>,
    pub(crate) heading: String,
    pub(crate) icon: &'static str,
    pub(crate) name: String,
    pub(crate) marks: String,
    pub(crate) detail: String,
    pub(crate) keys: &'static str,
    pub(crate) available: bool,
    pub(crate) spoken_name: String,
}

/// What the object shows besides the rows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) placeholder: &'static str,
    pub(crate) chip: String,
    pub(crate) can_go_back: bool,
    pub(crate) step: &'static str,
    pub(crate) query: String,
    pub(crate) marked_row: i32,
    pub(crate) marked_text: String,
    pub(crate) empty_text: String,
    pub(crate) enter_text: &'static str,
}

#[derive(Debug, Default)]
pub(crate) struct CommandPaletteView {
    query: String,
    /// "Snooze…" was chosen: until when?
    snoozing: bool,
    chip: String,
    theme: ThemePreference,
    lines: Vec<Line>,
    marked: Option<usize>,
}

impl CommandPaletteView {
    pub(crate) fn lines(&self) -> &[Line] {
        &self.lines
    }

    pub(crate) fn open(&mut self, theme: ThemePreference, acting: &Acting) {
        *self = Self {
            theme,
            ..Self::default()
        };
        self.fill(acting);
    }

    /// Shows what fits what was typed; of the snooze step, the times by name.
    pub(crate) fn search(
        &mut self,
        text: &str,
        acting: &Acting,
        calendar: &Calendar,
        now: Timestamp,
        zone: &TimeZone,
    ) {
        text.clone_into(&mut self.query);
        if self.snoozing {
            self.fill_times(calendar, now, zone);
        } else {
            self.fill(acting);
        }
    }

    fn fill(&mut self, acting: &Acting) {
        let offered = COMMANDS
            .iter()
            .map(|command| command.id)
            // The palette is open: it does not list itself.
            .filter(|id| *id != CommandId::CommandPalette && acting.offered(*id))
            .collect();
        let palette = Palette::new(
            acting.situation(),
            acting.places(),
            acting.recents.clone(),
            offered,
        );
        let palette = if acting.in_window {
            palette.in_message_window()
        } else {
            palette
        };
        self.chip = palette.chip();
        let hits = palette.search(&self.query, MOST);
        let theme = self.theme;
        self.lines = hits
            .into_iter()
            .map(|hit| line(hit, theme, acting))
            .collect();
        self.mark_first();
    }

    fn fill_times(&mut self, calendar: &Calendar, now: Timestamp, zone: &TimeZone) {
        let query = self.query.trim();
        let choices = snooze_choices(calendar, now, zone).into_iter();
        let times = choices.map(|choice| Line {
            does: Some(Does::Act(choice.action())),
            ..plain("snooze", choice.text, choice.when)
        });
        let date = Line {
            does: Some(Does::SnoozeDate),
            ..plain("calendar", "Choose a date and time…", String::new())
        };
        self.lines = times
            .chain([date])
            .filter(|line| query.is_empty() || found(&line.name, query).is_some())
            .map(|line| Line {
                marks: marks(&line.name, query),
                ..line
            })
            .collect();
        self.mark_first();
    }

    fn mark_first(&mut self) {
        self.marked = self.lines.iter().position(|line| line.available);
    }

    /// Moves the mark over the lines that can run.
    pub(crate) fn move_mark(&mut self, step: i32) {
        let (Some(marked), Some(last)) = (self.marked, self.lines.len().checked_sub(1)) else {
            return;
        };
        let step = isize::try_from(step).unwrap_or(0);
        let to = marked.saturating_add_signed(step).min(last);
        let can = |at: &usize| self.lines[*at].available;
        // The nearest one that can run, from there back to where the mark is.
        let found = if to >= marked {
            (marked..=to).rev().find(can)
        } else {
            (to..=marked).find(can)
        };
        self.marked = found.or(self.marked);
    }

    /// A line was chosen. `None`: it cannot run, or asks for more here.
    pub(crate) fn run(
        &mut self,
        row: usize,
        acting: &mut Acting,
        calendar: &Calendar,
        now: Timestamp,
        zone: &TimeZone,
    ) -> Option<Does> {
        let line = self.lines.get(row).filter(|line| line.available)?;
        let does = line.does.clone();
        if let Some(target) = line.target.clone() {
            acting.recents.used(target);
        }
        if line.target == Some(Target::SearchMail) {
            return Some(Does::Search(self.query.trim().to_owned()));
        }
        if does == Some(Does::Run(CommandId::Snooze)) {
            self.snoozing = true;
            self.query.clear();
            self.fill_times(calendar, now, zone);
            return None;
        }
        does
    }

    /// One step back, from the snooze times to the commands.
    pub(crate) fn back(&mut self, acting: &Acting) {
        self.snoozing = false;
        self.query.clear();
        self.fill(acting);
    }

    pub(crate) fn face(&self) -> Face {
        let marked = self.marked.and_then(|at| self.lines.get(at));
        let searches = marked.is_some_and(|line| line.target == Some(Target::SearchMail));
        let nothing = self.lines.is_empty() || searches;
        let query = self.query.trim();
        let empty_text = if nothing && !query.is_empty() {
            let what = if self.snoozing { "time" } else { "command" };
            format!("No {what} matches “{query}”")
        } else {
            String::new()
        };
        Face {
            placeholder: if self.snoozing {
                "Until when?"
            } else {
                "Type a command or a folder…"
            },
            chip: if self.snoozing {
                "Snooze".to_owned()
            } else {
                self.chip.clone()
            },
            can_go_back: self.snoozing,
            step: if self.snoozing { "snooze" } else { "" },
            query: self.query.clone(),
            marked_row: self
                .marked
                .and_then(|at| i32::try_from(at).ok())
                .unwrap_or(-1),
            marked_text: heard(
                &empty_text,
                marked.map_or("", |line| line.spoken_name.as_str()),
            ),
            empty_text,
            enter_text: match (self.snoozing, searches) {
                (true, _) => "snooze",
                (false, true) => "search",
                (false, false) => "run",
            },
        }
    }
}

fn plain(icon: &'static str, name: &str, detail: String) -> Line {
    Line {
        target: None,
        does: None,
        heading: String::new(),
        icon,
        name: name.to_owned(),
        marks: String::new(),
        keys: "",
        available: true,
        spoken_name: spoken(name, &detail),
        detail,
    }
}

fn spoken(name: &str, detail: &str) -> String {
    if detail.is_empty() {
        name.to_owned()
    } else {
        format!("{name}, {detail}")
    }
}

fn line(hit: Hit, theme: ThemePreference, acting: &Acting) -> Line {
    let detail = match (&hit.unavailable, &hit.also) {
        (Some(why), _) => why.to_string(),
        (None, Some(word)) => format!("also: {word}"),
        (None, None) => palette::now(&hit.target, theme).map_or(hit.place, str::to_owned),
    };
    let does = match &hit.target {
        Target::Command(id) => Some(Does::Run(*id)),
        Target::GoToFolder(folder) => Some(Does::Open(*folder)),
        Target::MoveToFolder(folder) => Some(Does::Act(MailAction::MoveTo(*folder))),
        Target::GoToLabel(label) => Some(Does::OpenLabel(*label)),
        Target::MoveToLabel(label) => acting
            .data
            .label(*label)
            .map(|(_, label)| Does::Act(MailAction::MoveToLabel(label.name.clone()))),
        Target::EmptyFolder(folder) => {
            Some(Does::Core(ActionCommand::EmptyFolder { folder: *folder }))
        }
        Target::GoToAccount(account) => Some(Does::OpenAccount(*account)),
        Target::Setting(id) => Some(Does::Setting(id.clone())),
        Target::SearchMail => Some(Does::Run(CommandId::Search)),
        // What the core may learn to find later.
        _ => None,
    };
    Line {
        target: Some(hit.target),
        does,
        heading: hit.heading.unwrap_or_default(),
        icon: hit.icon,
        marks: utf16_marks(&hit.name, &hit.marks),
        keys: hit.keys,
        available: hit.unavailable.is_none(),
        spoken_name: spoken(&hit.name, &detail),
        name: hit.name,
        detail,
    }
}

#[cfg(test)]
mod tests {
    use super::super::acting::tests::{acting, choose, label_id, with_labels};
    use super::super::mail_data::tests::folder_id;
    use super::super::when::tests::{NOW, calendar};
    use super::*;

    fn now() -> Timestamp {
        Timestamp::from_unix_millis(NOW)
    }

    fn type_in(view: &mut CommandPaletteView, text: &str, acting: &Acting) {
        view.search(text, acting, &calendar(NOW), now(), &TimeZone::UTC);
    }

    fn run(view: &mut CommandPaletteView, name: &str, acting: &mut Acting) -> Option<Does> {
        let row = view.lines().iter().position(|line| line.name == name);
        let row = row.unwrap_or_else(|| panic!("{name} is listed"));
        view.run(row, acting, &calendar(NOW), now(), &TimeZone::UTC)
    }

    fn opened(messages: u32) -> (Acting, CommandPaletteView) {
        let (mut acting, work, _) = acting();
        if messages > 0 {
            choose(&mut acting, work.id, 1, messages);
        }
        let mut view = CommandPaletteView::default();
        view.open(ThemePreference::System, &acting);
        (acting, view)
    }

    #[test]
    fn it_starts_with_what_fits_the_message() {
        let (mut acting, mut view) = opened(1);
        let face = view.face();
        assert_eq!(face.placeholder, "Type a command or a folder…");
        assert_eq!((face.marked_row, face.enter_text), (0, "run"));
        assert_eq!(view.lines()[0].heading, "For this message");
        assert_eq!(
            run(&mut view, "Archive", &mut acting),
            Some(Does::Run(CommandId::Archive))
        );
        // It is listed as used last.
        view.open(ThemePreference::System, &acting);
        assert_eq!(view.lines()[0].heading, "Recent");
        assert_eq!(view.lines()[0].name, "Archive");
        let (_, several) = opened(12);
        assert_eq!(several.face().chip, "12 messages");
    }

    #[test]
    fn typing_finds_commands_and_folders() {
        let (mut acting, mut view) = opened(1);
        type_in(&mut view, "projects", &acting);
        assert_eq!(
            run(&mut view, "Move to Projects", &mut acting),
            Some(Does::Act(MailAction::MoveTo(folder_id(8))))
        );
        assert_eq!(
            run(&mut view, "Go to Projects", &mut acting),
            Some(Does::Open(folder_id(8)))
        );
        type_in(&mut view, "trash", &acting);
        let delete = &view.lines()[0];
        assert_eq!(
            (delete.name.as_str(), delete.detail.as_str()),
            ("Delete", "also: trash")
        );
        assert_eq!(delete.spoken_name, "Delete, also: trash");
        type_in(&mut view, "dark", &acting);
        assert_eq!(view.lines()[0].detail, "now: System");
        assert_eq!(view.lines()[0].marks, "8+4");
        type_in(&mut view, "xyz", &acting);
        let face = view.face();
        assert_eq!(face.empty_text, "No command matches “xyz”");
        // It can be searched for in the mail instead.
        assert_eq!(
            (face.marked_row, face.marked_text.as_str()),
            (0, "No command matches “xyz”. Search mail for “xyz”")
        );
        view.move_mark(1);
        assert_eq!(view.face().marked_row, 0);
    }

    #[test]
    fn what_is_no_command_is_searched_for_in_the_mail() {
        let (mut acting, mut view) = opened(1);
        type_in(&mut view, " xyz ", &acting);
        assert_eq!(view.face().enter_text, "search");
        assert_eq!(
            run(&mut view, "Search mail for “xyz”", &mut acting),
            Some(Does::Search("xyz".to_owned()))
        );
    }

    #[test]
    fn what_cannot_run_says_why_and_is_not_marked() {
        let (mut acting, mut view) = opened(0);
        type_in(&mut view, "undo", &acting);
        let undo = &view.lines()[0];
        assert!(!undo.available);
        assert_eq!(undo.detail, "Nothing to undo yet");
        assert_eq!(view.face().marked_row, -1);
        assert_eq!(run(&mut view, "Undo", &mut acting), None);
        type_in(&mut view, "re", &acting);
        let last = view.lines().iter().rposition(|line| line.available);
        view.move_mark(1000);
        assert_eq!(
            view.face().marked_row,
            i32::try_from(last.expect("some can run")).expect("few")
        );
        view.move_mark(-1000);
        assert_eq!(view.face().marked_row, 0);
    }

    #[test]
    fn snooze_asks_until_when() {
        let (mut acting, mut view) = opened(1);
        assert_eq!(run(&mut view, "Snooze…", &mut acting), None);
        let face = view.face();
        assert_eq!((face.chip.as_str(), face.step), ("Snooze", "snooze"));
        assert_eq!(
            (face.placeholder, face.enter_text),
            ("Until when?", "snooze")
        );
        assert!(face.can_go_back);
        assert_eq!(view.lines()[1].detail, "Fri 08:00");
        assert!(matches!(
            run(&mut view, "Tomorrow", &mut acting),
            Some(Does::Act(MailAction::Snooze(_)))
        ));
        assert_eq!(
            run(&mut view, "Choose a date and time…", &mut acting),
            Some(Does::SnoozeDate)
        );
        type_in(&mut view, "week", &acting);
        assert_eq!(view.lines()[0].name, "This weekend");
        assert_eq!(view.lines()[0].marks, "5+4");
        type_in(&mut view, "xyz", &acting);
        assert_eq!(view.face().empty_text, "No time matches “xyz”");
        assert_eq!(view.face().marked_text, "No time matches “xyz”.");
        view.back(&acting);
        assert_eq!(view.face().step, "");
        assert!(view.lines().iter().any(|line| line.name == "Archive"));
    }

    #[test]
    fn labels_are_places_too() {
        let (mut acting, home) = with_labels();
        choose(&mut acting, home.id, 21, 1);
        let mut view = CommandPaletteView::default();
        view.open(ThemePreference::System, &acting);
        type_in(&mut view, "receipts", &acting);
        assert_eq!(
            run(&mut view, "Move to Receipts", &mut acting),
            Some(Does::Act(MailAction::MoveToLabel(
                my_mail_core::CategoryName::new("Receipts").expect("a name")
            )))
        );
        assert_eq!(
            run(&mut view, "Go to Receipts", &mut acting),
            Some(Does::OpenLabel(label_id(32)))
        );
    }
}
