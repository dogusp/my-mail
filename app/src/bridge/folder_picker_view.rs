//! Choosing a folder to move to or to go to, and making one (DESIGN §3.13). Plain Rust, tested
//! without Qt; the folders and how they are found are the core's (`palette::Places`).

use std::path::PathBuf;

use my_mail_core::palette::{FolderHit, LabelHit};
use my_mail_core::{
    AccountId, ActionCommand, CategoryName, FolderId, FolderProblem, FolderRole, LabelId,
    ListScope, MailAction, category_colour_id, utf16_marks,
};

use super::acting::Acting;
use super::actions_text::folder_problem;
use super::import_view::may_take;
use super::shortcuts_view::heard;

/// More folders than anybody looks through; typing finds the others.
const MOST: usize = 2_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Purpose {
    #[default]
    Move,
    GoTo,
    /// For the rule editor: nothing happens to it.
    Choose,
    /// A copy of the message shown, which is a file.
    Copy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Page {
    #[default]
    Folders,
    Create,
    Inside,
}

/// What a row stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum To {
    /// The top of the account.
    Top,
    Folder(FolderId),
    Label(LabelId, CategoryName),
}

/// A row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line {
    to: To,
    /// The dot of a label; empty without a colour, `None` for a folder.
    pub(crate) colour: Option<&'static str>,
    pub(crate) heading: String,
    pub(crate) name: String,
    pub(crate) marks: String,
    pub(crate) place: String,
    pub(crate) depth: i32,
    pub(crate) spoken_name: String,
}

/// What the object shows besides the rows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) page: &'static str,
    pub(crate) title: &'static str,
    pub(crate) marked_row: i32,
    pub(crate) marked_text: String,
    pub(crate) empty_text: String,
    pub(crate) create_text: String,
    pub(crate) create_marked: bool,
    pub(crate) create_action_text: &'static str,
    pub(crate) new_name: String,
    pub(crate) new_place: String,
    pub(crate) problem: String,
}

/// What a choice does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Does {
    Act(MailAction),
    Open(FolderId),
    /// It was chosen, by this name.
    Chosen(FolderId, String),
    OpenLabel(LabelId),
    Send(ActionCommand),
    /// This file goes into this folder.
    Copy(PathBuf, FolderId),
}

#[derive(Debug, Default)]
pub(crate) struct FolderPickerView {
    purpose: Purpose,
    page: Page,
    query: String,
    lines: Vec<Line>,
    marked: Option<usize>,
    create_marked: bool,
    /// The account a new folder is made in.
    account: Option<AccountId>,
    /// The folders of this account only; `None`: of all.
    only: Option<AccountId>,
    new_name: String,
    parent: Option<FolderId>,
    problem: String,
    /// The folder that is being made: its request and name.
    asked: Option<(u64, String)>,
}

impl FolderPickerView {
    pub(crate) fn lines(&self) -> &[Line] {
        &self.lines
    }

    pub(crate) fn open(&mut self, purpose: Purpose, acting: &Acting) {
        *self = Self {
            purpose,
            account: match purpose {
                Purpose::Choose => acting.chooses_for,
                Purpose::Move | Purpose::GoTo | Purpose::Copy => {
                    acting.account(purpose == Purpose::Move)
                }
            },
            only: match purpose {
                Purpose::Move => acting.facts().account,
                Purpose::GoTo | Purpose::Copy => None,
                Purpose::Choose => acting.chooses_for,
            },
            ..Self::default()
        };
        self.fill(acting);
    }

    pub(crate) fn search(&mut self, text: &str, acting: &Acting) {
        text.clone_into(&mut self.query);
        self.fill(acting);
    }

    fn fill(&mut self, acting: &Acting) {
        let inside = self.page == Page::Inside;
        let without = match (inside, self.purpose) {
            (true, _) | (false, Purpose::Choose | Purpose::Copy) => None,
            // They are there already.
            (false, Purpose::Move) => acting.facts().folder,
            (false, Purpose::GoTo) => match acting.list.scope {
                Some(ListScope::Folder(folder)) => Some(folder),
                _ => None,
            },
        };
        let only = if inside { self.account } else { self.only };
        let asked = !self.query.trim().is_empty();
        let to_open = !inside && self.purpose == Purpose::GoTo;
        let places = acting.places();
        let hits = places.pick(only, without, to_open, &self.query, MOST);
        self.lines.clear();
        if inside && !asked {
            self.lines.push(line(To::Top, top(acting, self.account)));
        }
        let mut before: Option<(bool, AccountId)> = None;
        let takes = |hit: &FolderHit| {
            let role = acting.data.folder(hit.folder).map(|(_, row)| row.role);
            self.purpose != Purpose::Copy || role.is_some_and(may_take)
        };
        let hits = hits.iter().filter(|hit| takes(hit));
        for hit in hits.filter(|hit| !(inside && hit.recent)) {
            let group = (hit.recent, hit.account);
            let new = before.replace(group).is_none_or(|before| {
                // Those used last are one group, whatever their accounts.
                before.0 != group.0 || (!group.0 && before.1 != group.1)
            });
            let heading = match (asked || !new, hit.recent) {
                (true, _) => "",
                (false, true) => "Recent",
                (false, false) => acting.data.name(hit.account),
            };
            let mut line = of_hit(hit, heading, asked, only.is_some());
            if !inside
                && self.purpose == Purpose::Move
                && hit.role == FolderRole::Archive
                && acting.data.has_labels(hit.account)
            {
                // At Gmail all of it is there already: what changes is the Inbox (DESIGN §3.36).
                line.name.push_str(OUT_OF_INBOX);
                line.spoken_name.push_str(OUT_OF_INBOX);
            }
            self.lines.push(line);
        }
        let has_labels = match self.purpose {
            // A label is of one account: mail of several has none in common to go to.
            Purpose::Move => only.is_some(),
            Purpose::GoTo => true,
            Purpose::Choose | Purpose::Copy => false,
        };
        if !inside && has_labels {
            self.add_labels(only, acting, asked);
        }
        self.create_marked = self.lines.is_empty() && self.can_create();
        self.marked = (!self.lines.is_empty()).then_some(0);
    }

    /// The labels, which one can go to, and which messages can get in place of the Inbox.
    fn add_labels(&mut self, only: Option<AccountId>, acting: &Acting, asked: bool) {
        let open = match (self.purpose, acting.list.scope) {
            (Purpose::GoTo, Some(ListScope::Label(label))) => Some(label),
            _ => None,
        };
        let mut before: Option<AccountId> = None;
        for hit in acting.places().pick_labels(only, open, &self.query, MOST) {
            let account = hit.label.account;
            let new = before.replace(account) != Some(account);
            let heading = match (new && !asked, only.is_some()) {
                (false, _) => String::new(),
                (true, true) => "Labels".to_owned(),
                (true, false) => format!("Labels in {}", acting.data.name(account)),
            };
            let place = if asked && only.is_none() {
                format!("in {}", acting.data.name(account))
            } else {
                String::new()
            };
            self.lines
                .push(of_label(hit, heading, place, asked, acting));
        }
    }

    /// Whether the line that makes a folder is under the others. A copy goes into one that is there.
    fn can_create(&self) -> bool {
        self.page == Page::Folders && self.purpose != Purpose::Copy
    }

    /// Moves the mark; the line that makes a folder is under the last.
    pub(crate) fn move_mark(&mut self, step: i32) {
        let Some(last) = self.lines.len().checked_sub(1) else {
            return;
        };
        let foot = self.can_create();
        let end = if foot { last + 1 } else { last };
        let at = self.marked.unwrap_or(end);
        let step = isize::try_from(step).unwrap_or(0);
        let mut to = at.saturating_add_signed(step).min(end);
        // A page down stops at the last folder first.
        if to == end && foot && at < last && step > 1 {
            to = last;
        }
        self.create_marked = foot && to == end;
        self.marked = (!self.create_marked).then_some(to);
    }

    /// A row was chosen: what it does, if that is all; the picker is done then.
    pub(crate) fn choose(&mut self, row: usize, acting: &Acting) -> Option<Does> {
        let to = self.lines.get(row)?.to.clone();
        match (self.page, self.purpose, to) {
            (Page::Inside, _, to) => {
                self.parent = match to {
                    To::Folder(folder) => Some(folder),
                    To::Top | To::Label(..) => None,
                };
                self.page = Page::Create;
                self.problem.clear();
                self.query.clear();
                self.fill(acting);
                None
            }
            (Page::Folders, Purpose::Move, To::Folder(folder)) => {
                Some(Does::Act(MailAction::MoveTo(folder)))
            }
            (Page::Folders, Purpose::GoTo, To::Folder(folder)) => Some(Does::Open(folder)),
            (Page::Folders, Purpose::Move, To::Label(_, name)) => {
                Some(Does::Act(MailAction::MoveToLabel(name)))
            }
            (Page::Folders, Purpose::GoTo, To::Label(label, _)) => Some(Does::OpenLabel(label)),
            (Page::Folders, Purpose::Choose, To::Folder(folder)) => {
                Some(Does::Chosen(folder, self.lines[row].name.clone()))
            }
            (Page::Folders, Purpose::Copy, To::Folder(folder)) => {
                Some(Does::Copy(acting.file()?.path.clone(), folder))
            }
            _ => None,
        }
    }

    /// The step that names a new folder, with what was typed.
    pub(crate) fn start_create(&mut self) {
        self.query.trim().clone_into(&mut self.new_name);
        self.problem.clear();
        self.page = Page::Create;
    }

    pub(crate) fn choose_place(&mut self, acting: &Acting) {
        self.page = Page::Inside;
        self.query.clear();
        self.fill(acting);
    }

    pub(crate) fn back(&mut self, acting: &Acting) {
        self.page = match self.page {
            Page::Inside => Page::Create,
            Page::Create | Page::Folders => Page::Folders,
        };
        self.problem.clear();
        self.query.clear();
        self.fill(acting);
    }

    /// Makes the folder. The answer comes with `request`.
    pub(crate) fn create(&mut self, name: &str, request: u64, acting: &Acting) -> Option<Does> {
        if self.asked.is_some() {
            return None;
        }
        self.problem.clear();
        if name.trim().is_empty() {
            self.problem = folder_problem(&FolderProblem::NoName, name);
            return None;
        }
        self.asked = Some((request, name.to_owned()));
        Some(Does::Send(ActionCommand::CreateFolder {
            request,
            account: self.account?,
            parent: self.parent,
            name: name.to_owned(),
            then_move: match self.purpose {
                Purpose::Move => acting.selection(),
                Purpose::GoTo | Purpose::Choose | Purpose::Copy => None,
            },
        }))
    }

    /// The core's answer: whether the picker is done, and the folder that was made when it is chosen with that.
    pub(crate) fn answered(
        &mut self,
        request: u64,
        result: &Result<FolderId, FolderProblem>,
    ) -> (bool, Option<Does>) {
        let Some((_, name)) = self.asked.take_if(|(asked, _)| *asked == request) else {
            return (false, None);
        };
        match result {
            Ok(folder) => {
                let is_chosen = self.purpose == Purpose::Choose;
                let name = name.trim().to_owned();
                (true, is_chosen.then_some(Does::Chosen(*folder, name)))
            }
            Err(problem) => {
                self.problem = folder_problem(problem, &name);
                (false, None)
            }
        }
    }

    pub(crate) fn face(&self, acting: &Acting) -> Face {
        let query = self.query.trim();
        let create_text = match (self.page, query.is_empty()) {
            (Page::Inside, _) => String::new(),
            _ if self.purpose == Purpose::Copy => String::new(),
            (_, true) => "New folder…".to_owned(),
            (_, false) => format!("Create “{query}”…"),
        };
        let marked = self.marked.and_then(|at| self.lines.get(at));
        let empty_text = if self.lines.is_empty() && !query.is_empty() {
            format!("No folder matches “{query}”.")
        } else {
            String::new()
        };
        Face {
            page: match self.page {
                Page::Folders => "folders",
                Page::Create => "create",
                Page::Inside => "inside",
            },
            title: match self.purpose {
                Purpose::Move => "Move to a folder",
                Purpose::GoTo => "Go to a folder",
                Purpose::Choose => "Choose a folder",
                Purpose::Copy => "Copy to a folder",
            },
            marked_row: self
                .marked
                .and_then(|at| i32::try_from(at).ok())
                .unwrap_or(-1),
            marked_text: match marked {
                Some(line) => line.spoken_name.clone(),
                None if self.create_marked => heard(&empty_text, &create_text),
                None => String::new(),
            },
            empty_text,
            create_marked: self.create_marked,
            create_text,
            create_action_text: match self.purpose {
                Purpose::Move => "Create and move",
                Purpose::GoTo | Purpose::Choose | Purpose::Copy => "Create",
            },
            new_name: self.new_name.clone(),
            new_place: self
                .parent
                .and_then(|folder| acting.data.folder(folder))
                .map_or_else(
                    || top(acting, self.account),
                    |(_, folder)| folder.name.as_str().to_owned(),
                ),
            problem: self.problem.clone(),
        }
    }
}

const OUT_OF_INBOX: &str = ", out of the Inbox";

/// `asked` as in [`of_hit`]: its whole name then.
fn of_label(hit: LabelHit, heading: String, place: String, asked: bool, acting: &Acting) -> Line {
    let LabelHit { label, marks } = hit;
    let colour = acting.data.label(label.id);
    let colour = colour.map_or("", |(_, one)| category_colour_id(one.colour));
    let whole = label.name.as_str();
    Line {
        colour: Some(colour),
        heading,
        marks: utf16_marks(whole, &marks),
        depth: if asked {
            0
        } else {
            i32::try_from(label.depth).unwrap_or(i32::MAX)
        },
        spoken_name: if place.is_empty() {
            whole.to_owned()
        } else {
            format!("{whole}, {place}")
        },
        name: if asked {
            whole.to_owned()
        } else {
            label.nested
        },
        place,
        to: To::Label(label.id, label.name),
    }
}

/// "Work (top level)".
pub(crate) fn top(acting: &Acting, account: Option<AccountId>) -> String {
    account.map_or_else(String::new, |account| {
        format!("{} (top level)", acting.data.name(account))
    })
}

fn line(to: To, name: String) -> Line {
    Line {
        to,
        colour: None,
        heading: String::new(),
        marks: String::new(),
        place: String::new(),
        depth: 0,
        spoken_name: name.clone(),
        name,
    }
}

/// `asked`: something is typed, so the tree is not drawn and each says where it is.
fn of_hit(hit: &FolderHit, heading: &str, asked: bool, one_account: bool) -> Line {
    let flat = asked || hit.recent;
    let place = if flat && !(one_account && hit.depth == 0) {
        format!("in {}", hit.inside)
    } else {
        String::new()
    };
    Line {
        to: To::Folder(hit.folder),
        colour: None,
        heading: heading.to_owned(),
        marks: utf16_marks(&hit.name, &hit.marks),
        depth: if flat {
            0
        } else {
            i32::try_from(hit.depth).unwrap_or(i32::MAX)
        },
        spoken_name: if place.is_empty() {
            hit.name.clone()
        } else {
            format!("{}, {place}", hit.name)
        },
        name: hit.name.clone(),
        place,
    }
}

#[cfg(test)]
mod tests {
    use super::super::acting::tests::{acting, choose, label_id, with_labels};
    use super::super::mail_data::tests::{folder, folder_id, tree};
    use super::*;

    fn names(view: &FolderPickerView) -> Vec<&str> {
        view.lines().iter().map(|line| line.name.as_str()).collect()
    }

    fn row(view: &FolderPickerView, name: &str) -> usize {
        let at = view.lines().iter().rposition(|line| line.name == name);
        at.expect("the folder is listed")
    }

    #[test]
    fn those_used_last_come_first_then_the_tree() {
        let (mut acting, work, _) = acting();
        choose(&mut acting, work.id, 1, 2);
        let mut view = FolderPickerView::default();
        view.open(Purpose::Move, &acting);
        let headings: Vec<_> = view
            .lines()
            .iter()
            .filter(|line| !line.heading.is_empty())
            .map(|line| (line.heading.as_str(), line.name.as_str()))
            .collect();
        assert_eq!(headings[0], ("Recent", "Projects"));
        assert_eq!(headings.len(), 2, "one account");
        assert_eq!(view.lines()[1].place, "in Projects");
        assert_eq!(view.lines()[1].spoken_name, "Q4 reports, in Projects");
        let nested = &view.lines()[row(&view, "Q4 reports")];
        assert_eq!((nested.depth, nested.place.as_str()), (1, ""));
        assert!(!names(&view).contains(&"Inbox"), "they are there already");
        assert!(!names(&view).contains(&"Snoozed"));
        assert!(!names(&view).contains(&"Travel"), "another account's");
        let to = row(&view, "Clients");
        assert_eq!(
            view.choose(to, &acting),
            Some(Does::Act(MailAction::MoveTo(folder_id(7))))
        );
        assert_eq!(view.choose(999, &acting), None);
        // Going somewhere: every account.
        view.open(Purpose::GoTo, &acting);
        assert_eq!(view.face(&acting).title, "Go to a folder");
        assert!(names(&view).contains(&"Snoozed"), "it can be looked at");
        let to = row(&view, "Travel");
        assert_eq!(view.choose(to, &acting), Some(Does::Open(folder_id(23))));
    }

    #[test]
    fn the_rule_editor_gets_a_folder_of_its_account() {
        let (mut acting, work, home) = acting();
        // Whatever is selected.
        choose(&mut acting, work.id, 1, 1);
        acting.chooses_for = Some(home.id);
        let mut view = FolderPickerView::default();
        view.open(Purpose::Choose, &acting);
        assert_eq!(view.face(&acting).title, "Choose a folder");
        assert!(!names(&view).contains(&"Projects"), "another account's");
        let to = row(&view, "Travel");
        assert_eq!(
            view.choose(to, &acting),
            Some(Does::Chosen(folder_id(23), "Travel".to_owned()))
        );
        // A new one is chosen when it is made.
        view.start_create();
        assert_eq!(view.face(&acting).create_action_text, "Create");
        assert!(matches!(
            view.create("Trips ", 5, &acting),
            Some(Does::Send(ActionCommand::CreateFolder { account, then_move: None, .. }))
                if account == home.id
        ));
        assert_eq!(view.answered(4, &Ok(folder_id(40))), (false, None));
        assert_eq!(
            view.answered(5, &Ok(folder_id(40))),
            (true, Some(Does::Chosen(folder_id(40), "Trips".to_owned())))
        );
    }

    #[test]
    fn a_file_is_copied_into_a_folder_that_is_there() {
        let (mut acting, ..) = acting();
        let message = my_mail_core::MessageId::from_raw(7).unwrap();
        acting.in_window = true;
        acting.reading = Some(my_mail_core::ReadingTarget::Message(message));
        acting.files = vec![super::super::acting::OpenFile {
            message,
            path: "/files/offer.eml".into(),
            name: "offer.eml".to_owned(),
        }];
        let mut view = FolderPickerView::default();
        view.open(Purpose::Copy, &acting);
        let face = view.face(&acting);
        assert_eq!((face.title, &*face.create_text), ("Copy to a folder", ""));
        assert!(names(&view).contains(&"Clients") && names(&view).contains(&"Travel"));
        let to = row(&view, "Clients");
        assert_eq!(
            view.choose(to, &acting),
            Some(Does::Copy("/files/offer.eml".into(), folder_id(7)))
        );
        view.search("nothing like it", &acting);
        let face = view.face(&acting);
        assert!(view.lines().is_empty() && !face.create_marked);
        view.move_mark(1);
        assert!(!view.face(&acting).create_marked);
    }

    #[test]
    fn typing_finds_and_offers_to_make_one() {
        let (mut acting, work, _) = acting();
        choose(&mut acting, work.id, 1, 1);
        let mut view = FolderPickerView::default();
        view.open(Purpose::Move, &acting);
        view.search("rep", &acting);
        assert_eq!(names(&view), ["Q4 reports"]);
        assert_eq!(view.lines()[0].marks, "3+3");
        assert_eq!(view.lines()[0].place, "in Projects");
        let face = view.face(&acting);
        assert_eq!(face.create_text, "Create “rep”…");
        assert_eq!((face.marked_row, face.create_marked), (0, false));
        view.move_mark(1);
        let face = view.face(&acting);
        assert_eq!((face.marked_row, face.create_marked), (-1, true));
        assert_eq!(face.marked_text, "Create “rep”…");
        view.move_mark(1);
        view.move_mark(-1);
        assert_eq!(view.face(&acting).marked_row, 0);
        view.search("Offsite 2027", &acting);
        let face = view.face(&acting);
        assert_eq!(face.empty_text, "No folder matches “Offsite 2027”.");
        assert!(face.create_marked);
        assert_eq!(
            face.marked_text,
            "No folder matches “Offsite 2027”. Create “Offsite 2027”…"
        );
        view.move_mark(-1);
        assert!(view.face(&acting).create_marked, "there is nothing else");
        view.start_create();
        assert_eq!(view.face(&acting).new_name, "Offsite 2027");
    }

    #[test]
    fn a_page_down_stops_at_the_last_folder() {
        let (mut acting, work, _) = acting();
        choose(&mut acting, work.id, 1, 1);
        let mut view = FolderPickerView::default();
        view.open(Purpose::Move, &acting);
        let last = i32::try_from(view.lines().len()).expect("few") - 1;
        view.move_mark(100);
        assert_eq!(view.face(&acting).marked_row, last);
        view.move_mark(100);
        assert!(view.face(&acting).create_marked);
        view.move_mark(-100);
        assert_eq!(view.face(&acting).marked_row, 0);
    }

    #[test]
    fn a_new_folder_has_a_name_and_a_place() {
        let (mut acting, work, _) = acting();
        choose(&mut acting, work.id, 1, 2);
        let mut view = FolderPickerView::default();
        view.open(Purpose::Move, &acting);
        view.start_create();
        assert!(view.face(&acting).new_place.ends_with(" (top level)"));
        view.choose_place(&acting);
        let face = view.face(&acting);
        assert_eq!((face.page, face.create_text.as_str()), ("inside", ""));
        assert!(names(&view)[0].ends_with(" (top level)"));
        assert_eq!(view.lines()[1].heading, "Work", "nothing under Recent");
        let to = row(&view, "Clients");
        assert_eq!(view.choose(to, &acting), None);
        let face = view.face(&acting);
        assert_eq!((face.page, face.new_place.as_str()), ("create", "Clients"));
        assert_eq!(view.create("  ", 1, &acting), None);
        assert_eq!(view.face(&acting).problem, "Give the folder a name.");
        let Some(Does::Send(ActionCommand::CreateFolder {
            request: 2,
            parent,
            then_move,
            ..
        })) = view.create("Offsite", 2, &acting)
        else {
            panic!("a folder is made");
        };
        assert_eq!(parent, Some(folder_id(7)));
        assert_eq!(then_move, acting.selection());
        assert_eq!(view.create("Offsite", 3, &acting), None, "once");
        assert_eq!(
            view.answered(9, &Ok(folder_id(30))),
            (false, None),
            "another's"
        );
        assert_eq!(
            view.answered(2, &Err(FolderProblem::NameTaken)),
            (false, None)
        );
        assert_eq!(
            view.face(&acting).problem,
            "There is already a folder called Offsite here."
        );
        view.create("Offsite 2", 4, &acting);
        assert_eq!(view.answered(4, &Ok(folder_id(30))), (true, None));
        view.back(&acting);
        assert_eq!(view.face(&acting).page, "folders");
    }

    #[test]
    fn a_folder_made_on_the_way_somewhere_takes_nothing_along() {
        let (mut acting, work, _) = acting();
        choose(&mut acting, work.id, 1, 2);
        let mut view = FolderPickerView::default();
        view.open(Purpose::GoTo, &acting);
        view.start_create();
        assert_eq!(view.face(&acting).create_action_text, "Create");
        let Some(Does::Send(ActionCommand::CreateFolder {
            then_move: None, ..
        })) = view.create("Offsite", 1, &acting)
        else {
            panic!("nothing is moved");
        };
    }

    #[test]
    fn labels_come_after_the_folders() {
        let (mut acting, home) = with_labels();
        choose(&mut acting, home.id, 21, 1);
        let mut view = FolderPickerView::default();
        view.open(Purpose::Move, &acting);
        let first = view
            .lines()
            .iter()
            .position(|line| line.heading == "Labels");
        let first = first.expect("the labels have a heading");
        assert_eq!(names(&view)[first..], ["Receipts", "Travel"]);
        assert!(
            view.lines()[..first]
                .iter()
                .all(|line| line.colour.is_none())
        );
        assert_eq!(view.lines()[first].colour, Some(""));
        let travel = CategoryName::new("Travel").expect("a name");
        assert_eq!(
            view.choose(first + 1, &acting),
            Some(Does::Act(MailAction::MoveToLabel(travel)))
        );
        view.search("rec", &acting);
        let at = row(&view, "Receipts");
        assert_eq!(
            (view.lines()[at].marks.as_str(), &*view.lines()[at].place),
            ("0+3", "")
        );

        // Somewhere to go: with the account in the heading, and not the one that is open.
        view.open(Purpose::GoTo, &acting);
        let heading = format!("Labels in {}", acting.data.name(home.id));
        let first = view.lines().iter().position(|line| line.heading == heading);
        let first = first.expect("the labels have a heading");
        assert_eq!(names(&view)[first..], ["Receipts"]);
        assert_eq!(
            view.choose(first, &acting),
            Some(Does::OpenLabel(label_id(32)))
        );
        view.search("rec", &acting);
        let at = row(&view, "Receipts");
        assert!(view.lines()[at].spoken_name.starts_with("Receipts, in "));
        // A new folder goes into a folder.
        view.start_create();
        view.choose_place(&acting);
        assert!(!names(&view).contains(&"Receipts"));
    }

    #[test]
    fn mail_of_several_accounts_is_offered_no_label() {
        let (mut acting, home) = with_labels();
        choose(&mut acting, home.id, 21, 2);
        let mut choice = acting.choice().clone();
        choice.selection = None;
        choice.known.account = None;
        choice.known.folder = None;
        acting.choose(choice);
        assert_eq!(acting.facts().account, None);
        let mut view = FolderPickerView::default();
        let is_label = |line: &Line| line.colour.is_some();
        view.open(Purpose::Move, &acting);
        assert!(!view.lines().is_empty(), "the folders are there");
        assert!(!view.lines().iter().any(is_label));
        view.search("receipts", &acting);
        assert!(!view.lines().iter().any(is_label), "nor is one found");
        // Going to one has nothing to do with what is selected.
        view.open(Purpose::GoTo, &acting);
        assert!(view.lines().iter().any(is_label));
    }

    #[test]
    fn at_gmail_the_archive_only_takes_out_of_the_inbox() {
        let (mut acting, home) = with_labels();
        let all_mail = vec![
            folder(21, "Inbox", FolderRole::Inbox, 3),
            folder(24, "All Mail", FolderRole::Archive, 0),
        ];
        acting.apply(&tree(&home, all_mail));
        choose(&mut acting, home.id, 21, 1);
        let mut view = FolderPickerView::default();
        view.open(Purpose::Move, &acting);
        assert_eq!(view.lines()[0].name, "All Mail, out of the Inbox");
        assert_eq!(view.lines()[0].spoken_name, "All Mail, out of the Inbox");
        view.open(Purpose::GoTo, &acting);
        assert!(names(&view).contains(&"All Mail"));
    }
}
