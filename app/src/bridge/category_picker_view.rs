//! The categories of the selected messages, new ones, and managing them (DESIGN §3.13). Plain Rust,
//! tested without Qt.

use my_mail_core::{
    AccountId, ActionCommand, CATEGORY_COLOURS, CategoryColour, CategoryName, CategoryProblem,
    LabelId, MailAction, category_colour, category_colour_id, message_count,
};

use super::acting::Acting;
use super::actions_text::category_problem;
use super::folder_picker_view::{Does, top};
use super::label_rows::{LabelRow, label_rows, none_text};
use super::shortcuts_view::{found, heard, marks};

/// A row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line {
    category: CategoryName,
    pub(crate) name: String,
    pub(crate) colour: &'static str,
    /// `on`, `off` or `some`.
    pub(crate) box_state: &'static str,
    pub(crate) count_text: String,
    pub(crate) marks: String,
    messages: u32,
    pub(crate) messages_text: String,
    pub(crate) spoken_name: String,
    /// What the list of them says of it besides: the folder list does not show the label.
    pub(crate) note: &'static str,
}

/// What the object shows besides the rows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) page: &'static str,
    /// The account has labels (Gmail): the same, with the other word.
    pub(crate) labels: bool,
    /// They are Outlook's categories, which it shows as well.
    pub(crate) outlook: bool,
    pub(crate) manage_title: String,
    pub(crate) marked_row: i32,
    pub(crate) marked_text: String,
    pub(crate) empty_text: String,
    pub(crate) create_text: String,
    pub(crate) create_action_text: &'static str,
    pub(crate) new_name: String,
    pub(crate) new_colour: &'static str,
    pub(crate) colour_text: String,
    pub(crate) problem: String,
    /// The label a new one goes in; empty for a category.
    pub(crate) new_place: String,
    /// Where it can go: the top, then every label.
    pub(crate) places: Vec<LabelRow>,
    pub(crate) places_empty: String,
}

#[derive(Debug, Default)]
pub(crate) struct CategoryPickerView {
    account: Option<AccountId>,
    /// The account has labels.
    labels: bool,
    /// The list is managed, not put on messages.
    managing: bool,
    creating: bool,
    query: String,
    lines: Vec<Line>,
    /// The row, or one of the two lines under the last.
    marked: usize,
    new_name: String,
    new_colour: &'static str,
    /// The label the new one goes in; `None`: into none.
    inside: Option<LabelId>,
    place_query: String,
    problem: String,
    asked: Option<(u64, String)>,
}

impl CategoryPickerView {
    pub(crate) fn lines(&self) -> &[Line] {
        &self.lines
    }

    pub(crate) fn open(&mut self, managing: bool, acting: &Acting) {
        *self = Self {
            account: acting.account(true),
            managing,
            new_colour: "red",
            ..Self::default()
        };
        self.labels = self
            .account
            .is_some_and(|account| acting.data.has_labels(account));
        self.fill(acting);
    }

    pub(crate) fn search(&mut self, text: &str, acting: &Acting) {
        text.clone_into(&mut self.query);
        self.marked = 0;
        self.fill(acting);
    }

    /// The rows as they are now; the mark stays where it is.
    pub(crate) fn fill(&mut self, acting: &Acting) {
        let query = self.query.trim();
        let facts = acting.facts();
        let categories = self
            .account
            .map_or(&[][..], |account| acting.categories(account));
        self.lines = categories
            .iter()
            .filter(|one| query.is_empty() || found(one.name.as_str(), query).is_some())
            .map(|one| {
                let key = one.name.key();
                let has = facts.categories.iter().find(|(name, _)| name.key() == key);
                let has = has.map_or(0, |(_, messages)| *messages);
                let count_text = match (facts.messages, has) {
                    (0 | 1, _) | (_, 0) => String::new(),
                    (all, has) if has >= all => format!("all {all}"),
                    (all, has) => format!("{has} of {all}"),
                };
                let name = one.name.to_string();
                Line {
                    category: one.name.clone(),
                    colour: category_colour_id(one.colour),
                    box_state: match has {
                        0 => "off",
                        has if has >= facts.messages => "on",
                        _ => "some",
                    },
                    marks: marks(&name, query),
                    messages: one.messages,
                    messages_text: message_count(one.messages),
                    note: if self.labels && !one.shown {
                        "Hidden in the folder list"
                    } else {
                        ""
                    },
                    spoken_name: if count_text.is_empty() {
                        name.clone()
                    } else {
                        format!("{name}, {count_text}")
                    },
                    count_text,
                    name,
                }
            })
            .collect();
        self.marked = self.marked.min(self.lines.len() + 1);
    }

    pub(crate) fn move_mark(&mut self, step: i32) {
        let step = isize::try_from(step).unwrap_or(0);
        let to = self.marked.saturating_add_signed(step);
        self.marked = to.min(self.lines.len() + 1);
    }

    /// Puts the category on all the messages, or takes it from them.
    pub(crate) fn toggle(&mut self, row: usize) -> Option<MailAction> {
        let line = self.lines.get(row)?;
        self.marked = row;
        let name = vec![line.category.clone()];
        let (add, remove) = if line.box_state == "on" {
            (Vec::new(), name)
        } else {
            (name, Vec::new())
        };
        Some(MailAction::Categories { add, remove })
    }

    /// The step that names a new one, with what was typed and a colour nobody has yet.
    pub(crate) fn start_create(&mut self, acting: &Acting) {
        self.query.trim().clone_into(&mut self.new_name);
        self.problem.clear();
        self.creating = true;
        self.inside = None;
        self.place_query.clear();
        let used = self
            .account
            .map_or(&[][..], |account| acting.categories(account));
        let free = CATEGORY_COLOURS.iter().find(|(name, ..)| {
            used.iter()
                .all(|one| category_colour_id(one.colour) != *name)
        });
        self.new_colour = free.map_or("red", |(name, ..)| name);
    }

    pub(crate) fn back(&mut self, acting: &Acting) {
        self.creating = false;
        self.problem.clear();
        self.query.clear();
        self.marked = 0;
        self.fill(acting);
    }

    pub(crate) fn choose_colour(&mut self, colour: &str) {
        if let Some((name, ..)) = CATEGORY_COLOURS.iter().find(|(name, ..)| *name == colour) {
            self.new_colour = name;
        }
    }

    /// Shows the places that fit what is typed.
    pub(crate) fn find_place(&mut self, text: &str) {
        text.clone_into(&mut self.place_query);
    }

    /// Where the new label can go. Nothing while none is made: nobody looks at it.
    fn places(&self, acting: &Acting) -> Vec<LabelRow> {
        if !(self.labels && self.creating) {
            return Vec::new();
        }
        let labels = self
            .account
            .map_or(&[][..], |account| acting.categories(account));
        let top = self
            .place_query
            .trim()
            .is_empty()
            .then(|| LabelRow::top(top(acting, self.account)));
        let rows = label_rows(labels, &self.place_query);
        top.into_iter().chain(rows).collect()
    }

    /// The new label goes into this row of the places.
    pub(crate) fn choose_place(&mut self, row: usize, acting: &Acting) {
        let places = self.places(acting);
        let Some(row) = places.get(row) else {
            return;
        };
        self.inside = row.id;
        self.problem.clear();
        self.place_query.clear();
    }

    /// The name of the label the new one goes in, as long as that is there.
    fn inside<'a>(&self, acting: &'a Acting) -> Option<&'a str> {
        let (_, label) = acting.data.label(self.inside?)?;
        Some(label.name.as_str())
    }

    pub(crate) fn create(&mut self, name: &str, request: u64, acting: &Acting) -> Option<Does> {
        if self.asked.is_some() {
            return None;
        }
        self.problem.clear();
        if name.trim().is_empty() {
            self.problem = category_problem(&CategoryProblem::NoName, name, self.labels);
            return None;
        }
        // Gmail knows a label's place only by its name (DESIGN §3.36).
        let name = match self.inside(acting) {
            Some(parent) => format!("{parent}/{}", name.trim()),
            None => name.to_owned(),
        };
        let command = ActionCommand::CreateCategory {
            request,
            account: self.account?,
            name: name.clone(),
            colour: category_colour(self.new_colour).unwrap_or(CategoryColour::NONE),
            add_to: if self.managing {
                None
            } else {
                acting.selection()
            },
        };
        self.asked = Some((request, name));
        Some(Does::Send(command))
    }

    /// The core's answer; true when it was made.
    pub(crate) fn answered(&mut self, request: u64, result: &Result<(), CategoryProblem>) -> bool {
        let Some((_, name)) = self.asked.take_if(|(asked, _)| *asked == request) else {
            return false;
        };
        if let Err(problem) = result {
            self.problem = category_problem(problem, &name, self.labels);
        }
        result.is_ok()
    }

    pub(crate) fn recolour(&self, row: usize, colour: &str) -> Option<ActionCommand> {
        Some(ActionCommand::RecolourCategory {
            account: self.account?,
            name: self.lines.get(row)?.category.clone(),
            colour: category_colour(colour)?,
        })
    }

    /// A label is asked about before it goes, as it goes at Gmail too (DESIGN §3.36).
    pub(crate) fn delete_question(&self, row: usize) -> Option<String> {
        let line = self.lines.get(row).filter(|_| self.labels)?;
        let stay = if line.messages == 1 { "stays" } else { "stay" };
        Some(format!(
            "Delete the label {}?\nIts {} {stay} in All Mail.",
            line.name, line.messages_text
        ))
    }

    pub(crate) fn delete(&self, row: usize) -> Option<ActionCommand> {
        Some(ActionCommand::DeleteCategory {
            account: self.account?,
            name: self.lines.get(row)?.category.clone(),
        })
    }

    pub(crate) fn face(&self, acting: &Acting) -> Face {
        let query = self.query.trim();
        let labels = self.labels;
        let create_text = if query.is_empty() {
            if labels {
                "New label…"
            } else {
                "New category…"
            }
            .to_owned()
        } else {
            format!("Create “{query}”…")
        };
        let spoken = CATEGORY_COLOURS
            .iter()
            .find(|(name, ..)| *name == self.new_colour)
            .map_or_else(String::new, |(_, name, _)| name.to_lowercase());
        let empty_text = if self.lines.is_empty() && !query.is_empty() {
            let word = if labels { "label" } else { "category" };
            format!("No {word} matches “{query}”.")
        } else {
            String::new()
        };
        let places = self.places(acting);
        Face {
            new_place: if labels {
                self.inside(acting)
                    .map_or_else(|| top(acting, self.account), str::to_owned)
            } else {
                String::new()
            },
            places_empty: none_text(&places, &self.place_query),
            places,
            page: if self.creating {
                "create"
            } else {
                "categories"
            },
            labels,
            outlook: self
                .account
                .is_some_and(|account| acting.data.has_outlook_categories(account)),
            manage_title: self.account.map_or_else(
                || "Categories".to_owned(),
                |account| {
                    let word = if labels { "Labels" } else { "Categories" };
                    format!("{word} in {}", acting.data.name(account))
                },
            ),
            marked_row: i32::try_from(self.marked).unwrap_or(-1),
            marked_text: match self.lines.get(self.marked) {
                Some(line) => line.spoken_name.clone(),
                None if self.marked == self.lines.len() => heard(&empty_text, &create_text),
                None if labels => "Manage labels…".to_owned(),
                None => "Manage categories…".to_owned(),
            },
            empty_text,
            create_text,
            create_action_text: if self.managing {
                "Create"
            } else {
                "Create and add"
            },
            new_name: self.new_name.clone(),
            new_colour: self.new_colour,
            colour_text: format!("Colour: {spoken}"),
            problem: self.problem.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use my_mail_core::{
        AccountCategories, ActionEvent, Category, Event, LabelId, MailEvent, SelectionFacts,
    };

    use super::super::acting::tests::{acting, choose};
    use super::super::mail_data::tests::labels_of;
    use super::*;

    fn name(name: &str) -> CategoryName {
        CategoryName::new(name).expect("a name")
    }

    /// Two messages of Work selected; "Clients" on one, "Travel" on both.
    fn with_categories() -> (Acting, CategoryPickerView) {
        let (mut acting, work, _) = acting();
        let one = |text, preset: u8, messages| Category {
            id: LabelId::from_raw(i64::from(preset) + 1).expect("an id"),
            name: name(text),
            colour: CategoryColour::preset(preset).expect("a preset"),
            messages,
            unread: 0,
            shown: true,
        };
        let list = AccountCategories {
            account: work.id,
            tags: my_mail_core::Tags::Categories,
            categories: vec![
                one("Clients", 0, 1),
                one("Finance", 1, 64),
                one("Travel", 11, 23),
            ],
        };
        acting.apply(&Event::Mail(MailEvent::Did(ActionEvent::Categories(list))));
        choose(&mut acting, work.id, 1, 2);
        let mut choice = acting.choice().clone();
        choice.known = SelectionFacts {
            categories: vec![(name("clients"), 1), (name("Travel"), 2)],
            ..choice.known
        };
        choice.selection = None;
        acting.choose(choice.clone());
        let mut view = CategoryPickerView::default();
        view.open(false, &acting);
        (acting, view)
    }

    /// The same names, at an account that has labels.
    fn become_labels(acting: &mut Acting) {
        let account = acting.data.accounts()[0].id;
        let categories = acting.categories(account).to_vec();
        acting.apply(&labels_of(account, categories));
    }

    #[test]
    fn a_new_label_can_go_in_another() {
        let (mut acting, mut view) = with_categories();
        view.start_create(&acting);
        let face = view.face(&acting);
        assert_eq!(
            (face.new_place.as_str(), face.places.len()),
            ("", 0),
            "a category lies in nothing"
        );
        become_labels(&mut acting);
        view.open(false, &acting);
        assert_eq!(view.face(&acting).places.len(), 0, "nobody looks at them");
        view.start_create(&acting);
        let top = top(&acting, Some(acting.data.accounts()[0].id));
        let face = view.face(&acting);
        assert_eq!(face.new_place, top);
        let names: Vec<&str> = face.places.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, [top.as_str(), "Clients", "Finance", "Travel"]);
        view.find_place("tra");
        assert_eq!(
            view.face(&acting).places.len(),
            1,
            "the top is not looked for"
        );
        view.choose_place(0, &acting);
        assert_eq!(view.face(&acting).new_place, "Travel");
        let Some(Does::Send(ActionCommand::CreateCategory { name, .. })) =
            view.create(" Norway ", 7, &acting)
        else {
            panic!("it is made");
        };
        assert_eq!(name, "Travel/Norway");
        // Into none again; and a place that is gone is none.
        view.choose_place(0, &acting);
        assert_eq!(view.face(&acting).new_place, top);
        view.find_place("xyz");
        assert_eq!(view.face(&acting).places_empty, "No label matches “xyz”.");
        view.choose_place(3, &acting);
        assert_eq!(view.face(&acting).new_place, top, "there is no such row");
        view.find_place("");
        view.choose_place(3, &acting);
        assert_eq!(view.face(&acting).new_place, "Travel");
        let account = acting.data.accounts()[0].id;
        acting.apply(&labels_of(account, Vec::new()));
        assert_eq!(view.face(&acting).new_place, top);
    }

    #[test]
    fn gmail_has_labels_in_place_of_categories() {
        let (mut acting, mut view) = with_categories();
        assert_eq!(view.delete_question(1), None);
        assert!(view.face(&acting).outlook);
        become_labels(&mut acting);
        view.open(true, &acting);
        assert!(view.face(&acting).labels && !view.face(&acting).outlook);
        assert!(view.face(&acting).manage_title.starts_with("Labels in "));
        assert_eq!(view.face(&acting).create_text, "New label…");
        let asked = |row| view.delete_question(row).expect("a label is asked about");
        assert_eq!(
            asked(1),
            "Delete the label Finance?\nIts 64 messages stay in All Mail."
        );
        assert_eq!(
            asked(0),
            "Delete the label Clients?\nIts 1 message stays in All Mail."
        );
        view.move_mark(9);
        assert_eq!(view.face(&acting).marked_text, "Manage labels…");
        view.search("xyz", &acting);
        assert_eq!(view.face(&acting).empty_text, "No label matches “xyz”.");
        assert_eq!(view.create(" ", 1, &acting), None);
        assert_eq!(view.face(&acting).problem, "Give the label a name.");
    }

    #[test]
    fn a_label_that_the_folder_list_does_not_show_says_so() {
        let (mut acting, mut view) = with_categories();
        let account = acting.data.accounts()[0].id;
        let mut labels = acting.categories(account).to_vec();
        labels[1].shown = false;
        // A category has no place there: nothing is said of it.
        let told = |tags| AccountCategories {
            account,
            tags,
            categories: labels.clone(),
        };
        let mut notes = |tags| -> Vec<&'static str> {
            let event = ActionEvent::Categories(told(tags));
            acting.apply(&Event::Mail(MailEvent::Did(event)));
            view.open(true, &acting);
            view.lines().iter().map(|line| line.note).collect()
        };
        assert_eq!(notes(my_mail_core::Tags::Categories), ["", "", ""]);
        assert_eq!(
            notes(my_mail_core::Tags::Labels),
            ["", "Hidden in the folder list", ""]
        );
    }

    #[test]
    fn the_boxes_say_how_many_have_it() {
        let (acting, mut view) = with_categories();
        let rows: Vec<_> = view
            .lines()
            .iter()
            .map(|line| (line.name.as_str(), line.box_state, line.count_text.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                ("Clients", "some", "1 of 2"),
                ("Finance", "off", ""),
                ("Travel", "on", "all 2"),
            ]
        );
        assert_eq!(view.lines()[2].colour, "dark-steel");
        assert_eq!(view.lines()[0].messages_text, "1 message");
        assert_eq!(view.lines()[0].spoken_name, "Clients, 1 of 2");
        assert_eq!(
            view.toggle(0),
            Some(MailAction::Categories {
                add: vec![name("Clients")],
                remove: Vec::new()
            })
        );
        assert_eq!(
            view.toggle(2),
            Some(MailAction::Categories {
                add: Vec::new(),
                remove: vec![name("Travel")]
            })
        );
        assert_eq!(view.face(&acting).marked_row, 2);
        assert_eq!(view.toggle(9), None);
    }

    #[test]
    fn the_mark_goes_on_to_the_two_lines_under_the_list() {
        let (acting, mut view) = with_categories();
        for (step, row, text) in [
            (0, 0, "Clients, 1 of 2"),
            (3, 3, "New category…"),
            (1, 4, "Manage categories…"),
            (5, 4, "Manage categories…"),
            (-9, 0, "Clients, 1 of 2"),
        ] {
            view.move_mark(step);
            let face = view.face(&acting);
            assert_eq!((face.marked_row, face.marked_text.as_str()), (row, text));
        }
        view.search("FIN", &acting);
        assert_eq!(view.lines().len(), 1);
        assert_eq!(view.lines()[0].marks, "0+3");
        view.search("xyz", &acting);
        let face = view.face(&acting);
        assert_eq!(face.empty_text, "No category matches “xyz”.");
        assert_eq!(face.marked_text, "No category matches “xyz”. Create “xyz”…");
    }

    #[test]
    fn a_new_one_gets_a_free_colour_and_goes_on_the_messages() {
        let (mut acting, mut view) = with_categories();
        let account = acting.account(true).expect("an account");
        choose(&mut acting, account, 1, 2);
        view.search("Offsite", &acting);
        view.start_create(&acting);
        let face = view.face(&acting);
        assert_eq!((face.page, face.new_name.as_str()), ("create", "Offsite"));
        assert_eq!(face.new_colour, "brown", "red and orange are taken");
        assert_eq!(face.colour_text, "Colour: brown");
        view.choose_colour("dark-teal");
        view.choose_colour("pink");
        assert_eq!(view.face(&acting).colour_text, "Colour: dark teal");
        assert_eq!(view.create("", 1, &acting), None);
        assert_eq!(view.face(&acting).problem, "Give the category a name.");
        let Some(Does::Send(ActionCommand::CreateCategory { colour, add_to, .. })) =
            view.create("Offsite", 2, &acting)
        else {
            panic!("it is made");
        };
        assert_eq!(colour.number(), Some(20));
        assert_eq!(add_to, acting.selection());
        assert_eq!(view.create("Offsite", 3, &acting), None, "once");
        assert!(!view.answered(2, &Err(CategoryProblem::NameTaken)));
        assert_eq!(
            view.face(&acting).problem,
            "There is already a category called Offsite."
        );
        assert!(!view.answered(2, &Ok(())), "it was answered");
        view.create("Offsite 2", 4, &acting);
        assert!(view.answered(4, &Ok(())));
    }

    #[test]
    fn managing_changes_the_list_only() {
        let (acting, mut view) = with_categories();
        view.open(true, &acting);
        let face = view.face(&acting);
        assert_eq!(face.create_action_text, "Create");
        assert!(face.manage_title.starts_with("Categories in "));
        assert!(matches!(
            view.recolour(1, "blue"),
            Some(ActionCommand::RecolourCategory { colour, .. }) if colour.number() == Some(7)
        ));
        assert_eq!(view.recolour(1, "pink"), None);
        assert!(matches!(
            view.delete(0),
            Some(ActionCommand::DeleteCategory { .. })
        ));
        assert_eq!(view.delete(7), None);
        view.start_create(&acting);
        assert!(matches!(
            view.create("New", 1, &acting),
            Some(Does::Send(ActionCommand::CreateCategory {
                add_to: None,
                ..
            }))
        ));
        view.back(&acting);
        assert_eq!(view.face(&acting).page, "categories");
    }
}
