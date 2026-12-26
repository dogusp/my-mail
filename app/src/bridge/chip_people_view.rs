//! The people of a group's chip while a mail is written (DESIGN §3.38): the chip's menu, and the panel under it, in which one sees who gets
//! the mail, or leaves somebody out of it. Plain Rust, tested without Qt; the desk of the mails holds it (`writing_desk.rs`).

use my_mail_core::writing::{Field, RecipientGroup};
use my_mail_core::{EmailAddress, Recipient, contacts::ContactGroupId};

use super::contacts_text::{MenuLine, people, spoken};
use super::group_people_view::Line;
use super::message_text::letters;
use super::reading_text::clean;
use super::writing_text::mailbox;

/// A line of the chip's menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Command {
    Show,
    LeaveOut,
    Open,
    Remove,
}

impl Command {
    pub(crate) fn of(name: &str) -> Option<Self> {
        match name {
            "show-people" => Some(Self::Show),
            "leave-out" => Some(Self::LeaveOut),
            "open-group" => Some(Self::Open),
            "remove" => Some(Self::Remove),
            _ => None,
        }
    }
}

fn count(people: &[Recipient]) -> u32 {
    u32::try_from(people.len()).unwrap_or(u32::MAX)
}

/// What can be done with this chip.
pub(crate) fn menu_of(group: &RecipientGroup) -> Vec<MenuLine> {
    let show = format!("Show the {}", people(count(group.people())));
    let mut menu = vec![MenuLine::new("1", "show-people", show, "")];
    // Of one alone nobody can be left out: that is Remove.
    if group.people().len() + group.left_out().len() > 1 {
        menu.push(MenuLine::new("1", "leave-out", "Leave somebody out…", ""));
    }
    menu.push(MenuLine::new("1", "open-group", "Open the group", ""));
    menu.push(MenuLine::new("2", "remove", "Remove", "Delete"));
    menu
}

/// What the panel shows besides the rows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) title: String,
    pub(crate) boxes: bool,
    pub(crate) marked_row: i32,
    pub(crate) marked_text: String,
    pub(crate) act_text: String,
    pub(crate) back_text: &'static str,
}

/// The panel, with the group as it was when it opened.
#[derive(Debug)]
pub(crate) struct ChipPeopleView {
    field: Field,
    group: RecipientGroup,
    /// Those who don't get the mail have no tick; otherwise there are no boxes, and only who gets it is shown.
    leaves: bool,
    /// By name, whether they get it or not: nobody moves while the boxes are pressed.
    people: Vec<(Recipient, bool)>,
    marked: usize,
}

impl ChipPeopleView {
    pub(crate) fn new(field: Field, group: RecipientGroup, leaves: bool) -> Self {
        let gets = group.people().iter().map(|one| (one.clone(), true));
        let out = group.left_out().iter().filter(|_| leaves);
        let mut people: Vec<_> = gets.chain(out.map(|one| (one.clone(), false))).collect();
        people.sort_by_cached_key(|(one, _)| one.label().to_lowercase());
        Self {
            field,
            group,
            leaves,
            people,
            marked: 0,
        }
    }

    pub(crate) fn lines(&self) -> Vec<Line> {
        let line = |(person, gets_it): &(Recipient, bool)| {
            let name = clean(person.label());
            let address = clean(person.address().as_str());
            let second = if name == address {
                String::new()
            } else {
                address
            };
            let state = match (self.leaves, gets_it) {
                (false, _) => "",
                (true, true) => "gets it",
                (true, false) => "left out",
            };
            Line {
                initials: letters(&mailbox(person)),
                state: if *gets_it { "on" } else { "off" },
                spoken_name: spoken(&[&name, &second, state]),
                name,
                second,
                ..Line::default()
            }
        };
        self.people.iter().map(line).collect()
    }

    pub(crate) fn face(&self) -> Face {
        let group = clean(self.group.name().as_str());
        let marked = self.lines().get(self.marked).cloned();
        Face {
            title: if self.leaves {
                format!("Who in {group} gets it")
            } else {
                format!("The {} in {group}", people(count(self.group.people())))
            },
            boxes: self.leaves,
            marked_row: marked
                .as_ref()
                .map_or(-1, |_| i32::try_from(self.marked).unwrap_or(i32::MAX)),
            marked_text: marked.map_or_else(String::new, |line| line.spoken_name),
            act_text: self.act_text(),
            back_text: "Cancel",
        }
    }

    /// Nothing where there is nothing to do: they are as they were, or nobody would be left.
    fn act_text(&self) -> String {
        match self.left_out() {
            None => String::new(),
            Some(out) if out.is_empty() => "Write to everybody".to_owned(),
            Some(out) => {
                let out = u32::try_from(out.len()).unwrap_or(u32::MAX);
                format!("Leave {} out", people(out))
            }
        }
    }

    /// Those without a tick, when they are others than before and somebody has one.
    fn left_out(&self) -> Option<Vec<EmailAddress>> {
        let out = self.people.iter().filter(|(_, gets_it)| !gets_it);
        let out: Vec<&Recipient> = out.map(|(one, _)| one).collect();
        let before = self.group.left_out();
        let is_same =
            out.len() == before.len() && out.iter().all(|one| before.iter().any(|was| was == *one));
        let is_nobody_left = out.len() == self.people.len();
        (self.leaves && !is_same && !is_nobody_left)
            .then(|| out.into_iter().map(|one| one.address().clone()).collect())
    }

    /// What "Leave 2 people out" does.
    pub(crate) fn chosen(&self) -> Option<(Field, ContactGroupId, Vec<EmailAddress>)> {
        Some((self.field, self.group.id(), self.left_out()?))
    }

    pub(crate) fn move_mark(&mut self, step: i32) {
        let last = self.people.len().saturating_sub(1);
        let step = isize::try_from(step).unwrap_or(0);
        self.marked = self.marked.saturating_add_signed(step).min(last);
    }

    pub(crate) fn toggle(&mut self, row: i32) {
        let row = usize::try_from(row).ok().filter(|_| self.leaves);
        if let Some((at, (_, gets_it))) = row.and_then(|row| Some((row, self.people.get_mut(row)?)))
        {
            *gets_it = !*gets_it;
            self.marked = at;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(name: &str) -> Recipient {
        let address = format!("{}@example.com", name.to_lowercase());
        Recipient::new(name, address.parse().expect("an address"))
    }

    fn group(people: &[&str], left_out: &[&str]) -> RecipientGroup {
        let id = ContactGroupId::from_raw(3).expect("a number");
        let all = |names: &[&str]| names.iter().map(|name| person(name)).collect::<Vec<_>>();
        RecipientGroup::new(id, "Platform team", all(people), all(left_out))
    }

    fn rows(view: &ChipPeopleView) -> Vec<(String, &'static str)> {
        let lines = view.lines().into_iter();
        lines.map(|line| (line.name, line.state)).collect()
    }

    #[test]
    fn the_menu_says_how_many_there_are() {
        let texts = |group: &RecipientGroup| -> Vec<String> {
            menu_of(group).into_iter().map(|line| line.text).collect()
        };
        assert_eq!(
            texts(&group(&["Ann", "Ben"], &[])),
            [
                "Show the 2 people",
                "Leave somebody out…",
                "Open the group",
                "Remove"
            ]
        );
        assert_eq!(
            texts(&group(&["Ann"], &[])),
            ["Show the 1 person", "Open the group", "Remove"]
        );
        // Ben can be put back.
        assert_eq!(texts(&group(&["Ann"], &["Ben"])).len(), 4);
        for line in menu_of(&group(&["Ann", "Ben"], &[])) {
            assert!(Command::of(line.command).is_some(), "{}", line.command);
        }
        assert_eq!(Command::of("reply"), None);
    }

    #[test]
    fn who_gets_it_is_only_shown() {
        let mut view = ChipPeopleView::new(Field::To, group(&["Ben", "Ann"], &["Cem"]), false);
        assert_eq!(
            rows(&view),
            [("Ann".to_owned(), "on"), ("Ben".to_owned(), "on")]
        );
        let face = view.face();
        assert_eq!(
            (face.title.as_str(), face.boxes, face.marked_row),
            ("The 2 people in Platform team", false, 0)
        );
        assert_eq!(face.marked_text, "Ann, ann@example.com");
        view.toggle(0);
        assert_eq!(rows(&view)[0].1, "on");
        assert_eq!((view.chosen(), view.face().act_text.as_str()), (None, ""));
        view.move_mark(5);
        assert_eq!(view.face().marked_row, 1);
        view.move_mark(-5);
        assert_eq!(view.face().marked_row, 0);
    }

    #[test]
    fn whoever_has_no_tick_is_left_out() {
        let mut view = ChipPeopleView::new(Field::Cc, group(&["Dora", "Ann"], &["Ben"]), true);
        assert_eq!(view.face().title, "Who in Platform team gets it");
        assert_eq!(
            rows(&view),
            [
                ("Ann".to_owned(), "on"),
                ("Ben".to_owned(), "off"),
                ("Dora".to_owned(), "on")
            ]
        );
        assert_eq!(view.face().act_text, "", "nothing is different");
        view.toggle(-1);
        view.toggle(9);
        view.toggle(2);
        assert_eq!(view.face().act_text, "Leave 2 people out");
        assert_eq!(view.face().marked_text, "Dora, dora@example.com, left out");
        let (field, id, out) = view.chosen().expect("something to do");
        assert_eq!((field, id.raw()), (Field::Cc, 3));
        assert_eq!(
            out.iter().map(EmailAddress::as_str).collect::<Vec<_>>(),
            ["ben@example.com", "dora@example.com"]
        );
        view.toggle(0);
        assert_eq!(view.face().act_text, "", "nobody would be left");
        view.toggle(0);
        view.toggle(1);
        assert_eq!(view.face().act_text, "Leave 1 person out");
        view.toggle(2);
        assert_eq!(view.face().act_text, "Write to everybody");
        assert_eq!(view.chosen().expect("something to do").2, []);
    }
}
