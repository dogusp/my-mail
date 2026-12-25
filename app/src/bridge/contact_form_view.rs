//! The form for a contact, "New contact" and "Edit" (DESIGN §3.37): what is typed, what there is room for where it is kept, and what is in
//! the way of saving. Plain Rust, tested without Qt.
//!
//! What was typed is a [`FormCard`] beside the one that was seen. When the contact changes elsewhere meanwhile, the core sends the form again
//! and [`merged`] puts what was typed on top of it.

use my_mail_core::AccountId;
use my_mail_core::contacts::{
    ContactAbilities, ContactCard, ContactChat, ContactDay, ContactEmail, ContactField,
    ContactGroupId, ContactId, ContactLabel, ContactPage, ContactPhone, ContactPlaceId,
    ContactPostal, ContactsCommand, ContactsEvent, Entry, Form, FormCard, FormPlace, FormState,
    FormTrouble, ShownGroup, has_room, kinds, merged, merged_again, troubles,
};

use super::contacts_doing::{Does, NewContact};
use super::contacts_text::{self as words, Action, Bar, listed, server};
use super::mail_data::MailData;
use super::when::Calendar;

/// Lines the user added have numbers from here on; the core knows them all by 0.
const ADDED: u32 = 1 << 31;

/// A choice in a drop-down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Choice {
    pub(crate) id: String,
    pub(crate) text: String,
    pub(crate) chosen: bool,
}

/// A line of the addresses, numbers or pages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Typed {
    pub(crate) id: String,
    pub(crate) value: String,
    pub(crate) kinds: Vec<Choice>,
    pub(crate) problem: String,
    pub(crate) locked: bool,
}

/// A postal address with its parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Postal {
    pub(crate) id: String,
    /// Each with its id, its label and what it says.
    pub(crate) parts: Vec<(&'static str, &'static str, String)>,
    pub(crate) kinds: Vec<Choice>,
}

/// What can still be added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Chip {
    pub(crate) id: &'static str,
    pub(crate) text: &'static str,
}

/// The ids of the added fields that show.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Shown(pub(crate) Vec<&'static str>);

/// What the form shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)] // one flag per property
pub(crate) struct Face {
    pub(crate) state: &'static str,
    pub(crate) window_title: String,
    pub(crate) is_new: bool,
    pub(crate) starts_at: &'static str,
    pub(crate) keep_in: String,
    pub(crate) places: Vec<Choice>,
    pub(crate) place_problem: String,
    pub(crate) shared_text: String,
    pub(crate) given: String,
    pub(crate) family: String,
    pub(crate) company: String,
    pub(crate) job: String,
    pub(crate) name_problem: String,
    pub(crate) emails: Vec<Typed>,
    pub(crate) can_add_email: bool,
    pub(crate) email_note: String,
    pub(crate) phones: Vec<Typed>,
    pub(crate) can_add_phone: bool,
    pub(crate) phone_note: String,
    pub(crate) chips: Vec<Chip>,
    pub(crate) shown: Shown,
    pub(crate) postals: Vec<Postal>,
    pub(crate) birthday: String,
    pub(crate) birthday_problem: String,
    pub(crate) nickname: String,
    pub(crate) websites: Vec<Typed>,
    pub(crate) notes: String,
    pub(crate) groups_text: String,
    pub(crate) groups: Vec<Choice>,
    pub(crate) locked_note: String,
    pub(crate) problem_field: &'static str,
    pub(crate) problem_id: String,
    pub(crate) notice: Bar,
    pub(crate) can_save: bool,
    pub(crate) changed: bool,
}

/// Whose form it is.
#[derive(Clone, PartialEq, Eq)]
enum Origin {
    New(Box<NewContact>),
    There(ContactId),
}

/// A form that was closed with something typed in it: whose it was and all that was typed, for the Undo of "Changes discarded".
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ClosedForm {
    origin: Origin,
    paper: Paper,
}

impl std::fmt::Debug for ClosedForm {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // What is typed is nobody's business.
        formatter.debug_struct("ClosedForm").finish_non_exhaustive()
    }
}

/// The form.
#[derive(Default)]
pub(crate) struct FormView {
    data: MailData,
    /// Its number; the next one is higher.
    number: u64,
    /// Whose it is; `None` when none is open.
    origin: Option<Origin>,
    /// It was closed and is opened again, and the core has not said yet how it is by now.
    is_back: bool,
    is_saving: bool,
    /// What was in the way of saving, until it is typed again.
    troubles: Vec<FormTrouble>,
    paper: Paper,
    /// Another form was opened while this one was being saved: its number, and what is in it if that comes to nothing.
    leaving: Option<(u64, ClosedForm)>,
    effects: Vec<Does>,
}

/// What stands in a form.
#[derive(Clone, PartialEq, Eq, Default)]
struct Paper {
    starts_at: &'static str,
    /// What the core said last; what was seen when it was typed.
    form: Option<Form>,
    typed: FormCard,
    next_added: u32,
    /// The birthday as it is typed, until it is left alone or saved; `None` as long as nobody typed there.
    birthday: Option<String>,
    place: Option<ContactPlaceId>,
    groups: Vec<ContactGroupId>,
    /// The added fields that show.
    shown: Vec<&'static str>,
    has_bad_day: bool,
    conflicts: Vec<ContactField>,
    /// The form changed elsewhere, and this is what it says now where both changed the same.
    other: Option<FormCard>,
}

/// "New contact", or "Edit Lena Fischer"; whoever has no name is called by the address.
fn window_title(form: &Form) -> String {
    if form.contact.is_none() {
        return "New contact".to_owned();
    }
    let name = form.card.name.full();
    let address = form.card.emails.first().map(|one| &one.value.address);
    let name = if name.is_empty() {
        address.cloned().unwrap_or_default()
    } else {
        name
    };
    format!("Edit {name}").trim_end().to_owned()
}

/// The parts of a postal address, in the order they are typed in.
const PARTS: [(&str, &str); 5] = [
    ("street", "Street"),
    ("code", "Postcode"),
    ("city", "City"),
    ("region", "Region"),
    ("country", "Country"),
];

fn part<'a>(address: &'a mut ContactPostal, id: &str) -> Option<&'a mut String> {
    Some(match id {
        "street" => &mut address.street,
        "code" => &mut address.code,
        "city" => &mut address.city,
        "region" => &mut address.region,
        "country" => &mut address.country,
        _ => return None,
    })
}

/// A line of a list as the form handles it, whatever it is.
trait Listed: Sized {
    fn new(label: ContactLabel) -> Self;
    fn list(card: &FormCard) -> &Vec<Entry<Self>>;
    fn list_mut(card: &mut FormCard) -> &mut Vec<Entry<Self>>;
    fn label(&mut self) -> &mut ContactLabel;
    fn is_blank(&self) -> bool;
}

macro_rules! listed {
    ($type:ty, $list:ident, $new:expr, $blank:expr) => {
        impl Listed for $type {
            fn new(label: ContactLabel) -> Self {
                $new(label)
            }
            fn list(card: &FormCard) -> &Vec<Entry<Self>> {
                &card.$list
            }
            fn list_mut(card: &mut FormCard) -> &mut Vec<Entry<Self>> {
                &mut card.$list
            }
            fn label(&mut self) -> &mut ContactLabel {
                &mut self.label
            }
            fn is_blank(&self) -> bool {
                $blank(self)
            }
        }
    };
}
listed!(
    ContactEmail,
    emails,
    |label| Self {
        address: String::new(),
        label,
        is_preferred: false
    },
    |one: &Self| one.address.trim().is_empty()
);
listed!(
    ContactPhone,
    phones,
    |label| Self {
        number: String::new(),
        label,
        is_preferred: false
    },
    |one: &Self| one.number.trim().is_empty()
);
listed!(
    ContactPage,
    pages,
    |label| Self {
        address: String::new(),
        label
    },
    |one: &Self| one.address.trim().is_empty()
);
listed!(
    ContactChat,
    chats,
    |label| Self {
        address: String::new(),
        service: String::new(),
        label
    },
    |one: &Self| one.address.trim().is_empty()
);
listed!(
    ContactPostal,
    addresses,
    |label| Self {
        po_box: String::new(),
        extended: String::new(),
        street: String::new(),
        city: String::new(),
        region: String::new(),
        code: String::new(),
        country: String::new(),
        label,
    },
    |one: &Self| words::postal(one).is_empty()
);

/// The number of a line in the words of a view, and the other way round.
fn handle(id: u32) -> String {
    id.to_string()
}

/// As the core has it: what the user added is new.
fn for_core(card: &FormCard) -> FormCard {
    fn plain<T: Listed>(card: &mut FormCard) {
        for entry in T::list_mut(card) {
            if entry.id >= ADDED {
                entry.id = 0;
            }
        }
    }
    let mut card = card.clone();
    plain::<ContactEmail>(&mut card);
    plain::<ContactPhone>(&mut card);
    plain::<ContactPostal>(&mut card);
    plain::<ContactPage>(&mut card);
    plain::<ContactChat>(&mut card);
    card
}

/// The same without the lines that say nothing, to see whether something was typed.
fn said(card: &FormCard) -> FormCard {
    fn without_blanks<T: Listed>(card: &mut FormCard) {
        T::list_mut(card).retain(|entry| !entry.value.is_blank());
    }
    let mut card = for_core(card);
    without_blanks::<ContactEmail>(&mut card);
    without_blanks::<ContactPhone>(&mut card);
    without_blanks::<ContactPostal>(&mut card);
    without_blanks::<ContactPage>(&mut card);
    without_blanks::<ContactChat>(&mut card);
    card
}

const fn in_words(count: usize) -> &'static str {
    match count {
        1 => "one",
        2 => "two",
        3 => "three",
        _ => "no more",
    }
}

/// So many of something, in words: "three addresses".
fn so_many(count: usize, one: &str, more: &str) -> String {
    format!(
        "{} {}",
        in_words(count),
        if count == 1 { one } else { more }
    )
}

impl FormView {
    pub(crate) fn take_effects(&mut self) -> Vec<Does> {
        std::mem::take(&mut self.effects)
    }

    fn ask(&mut self, command: ContactsCommand) {
        self.effects.push(Does::Send(command));
    }

    pub(crate) fn set_data(&mut self, data: &MailData) {
        self.data.clone_from(data);
    }

    // ----- Opening -----

    /// An empty form with the next number.
    fn begin(&mut self, origin: Option<Origin>, paper: Paper) -> u64 {
        self.number += 1;
        (self.origin, self.paper) = (origin, paper);
        (self.is_back, self.is_saving) = (false, false);
        self.troubles.clear();
        self.number
    }

    fn blank(starts_at: &'static str) -> Paper {
        Paper {
            starts_at,
            next_added: ADDED,
            ..Paper::default()
        }
    }

    /// The open form makes room for another. Nothing that was typed is lost by it: the toast brings it back.
    fn make_room(&mut self) {
        let is_changed = self.is_changed();
        let Some(origin) = self.origin.take().filter(|_| is_changed) else {
            return;
        };
        let paper = std::mem::take(&mut self.paper);
        let closed = ClosedForm { origin, paper };
        if self.is_saving {
            self.leaving = Some((self.number, closed));
        } else {
            self.effects.push(Does::Discarded(Box::new(closed)));
        }
    }

    pub(crate) fn edit(&mut self, contact: ContactId, starts_at: &'static str) {
        self.make_room();
        self.begin(Some(Origin::There(contact)), Self::blank(starts_at));
        self.ask_for_it();
    }

    pub(crate) fn start_new(&mut self, new: NewContact) {
        self.make_room();
        self.begin(Some(Origin::New(Box::new(new))), Self::blank(""));
        self.ask_for_it();
    }

    /// Undo of "Changes discarded": the form as it was closed, whatever was opened since. What came in from elsewhere meanwhile goes under
    /// it as soon as the core has said so.
    pub(crate) fn again(&mut self, closed: ClosedForm) {
        self.make_room();
        let ClosedForm { origin, mut paper } = closed;
        if let Some(form) = &mut paper.form {
            form.state = FormState::Loading;
        }
        self.begin(Some(origin), paper);
        self.is_back = true;
        self.ask_for_it();
    }

    fn ask_for_it(&mut self) {
        let form = self.number;
        let command = match &self.origin {
            Some(Origin::There(contact)) => ContactsCommand::Edit {
                form,
                contact: *contact,
            },
            Some(Origin::New(new)) => ContactsCommand::New {
                form,
                card: Box::new(new.card.clone()),
                account: new.account,
            },
            None => ContactsCommand::CloseForm,
        };
        self.ask(command);
    }

    pub(crate) fn apply(&mut self, event: &ContactsEvent) {
        match event {
            ContactsEvent::Form(form) if form.form == self.number => self.form_told(form),
            ContactsEvent::Saved { form, contact } if *form == self.number => {
                let is_new = self
                    .paper
                    .form
                    .as_ref()
                    .is_some_and(|form| form.contact.is_none());
                self.begin(None, Self::blank(""));
                self.effects.push(Does::Finished);
                if let Some(contact) = contact.filter(|_| is_new) {
                    self.effects.push(Does::Person(contact));
                }
            }
            ContactsEvent::NotSaved { form, troubles } if *form == self.number => {
                self.is_saving = false;
                self.troubles.clone_from(troubles);
                self.effects.push(Does::Raise);
            }
            ContactsEvent::Saved { form, .. } | ContactsEvent::NotSaved { form, .. } => {
                let is_it = |(number, _): &(u64, _)| number == form;
                if let Some((_, closed)) = self.leaving.take_if(|left| is_it(left))
                    && matches!(event, ContactsEvent::NotSaved { .. })
                {
                    self.effects.push(Does::Discarded(Box::new(closed)));
                }
            }
            _ => {}
        }
    }

    fn form_told(&mut self, next: &Form) {
        let Some(before) = self.paper.form.replace(next.clone()) else {
            self.paper.typed = next.card.clone();
            self.paper.place = next.place;
            self.paper.groups = next
                .groups
                .iter()
                .filter(|(_, on)| *on)
                .map(|(group, _)| group.id)
                .collect();
            self.number_added();
            self.show_what_is_there();
            return;
        };
        self.is_saving = false;
        let is_back = std::mem::take(&mut self.is_back);
        // Groups the user left alone are as they are now.
        for (group, on) in &next.groups {
            let was = before
                .groups
                .iter()
                .find(|(one, _)| one.id == group.id)
                .is_some_and(|(_, on)| *on);
            let is_chosen = self.paper.groups.contains(&group.id);
            if is_chosen == was && was != *on {
                self.choose_group(group.id, *on);
            }
        }
        self.paper
            .groups
            .retain(|group| next.groups.iter().any(|(one, _)| one.id == *group));
        if !next
            .places
            .iter()
            .any(|one| Some(one.place.id) == self.paper.place)
        {
            self.paper.place = next.place;
        }
        if before.card == next.card {
            return;
        }
        let known: Vec<FormCard> = vec![self.paper.typed.clone()];
        let put_together = if is_back { merged_again } else { merged };
        let merged = put_together(&before.card, &for_core(&self.paper.typed), &next.card);
        self.paper.typed = merged.card;
        for before in &known {
            self.number_as(before);
        }
        self.number_added();
        self.show_what_is_there();
        for field in merged.conflicts {
            if !self.paper.conflicts.contains(&field) {
                self.paper.conflicts.push(field);
            }
        }
        self.paper.other = (!self.paper.conflicts.is_empty()).then(|| next.card.clone());
    }

    /// Lines that were added keep the numbers they had, so that the keyboard stays where it is.
    fn number_as(&mut self, before: &FormCard) {
        fn same<T: Listed + PartialEq>(now: &mut FormCard, before: &FormCard) {
            let mut added: Vec<&Entry<T>> = T::list(before)
                .iter()
                .filter(|entry| entry.id >= ADDED)
                .collect();
            for entry in T::list_mut(now).iter_mut().filter(|entry| entry.id == 0) {
                if let Some(at) = added.iter().position(|one| one.value == entry.value) {
                    entry.id = added.remove(at).id;
                }
            }
        }
        same::<ContactEmail>(&mut self.paper.typed, before);
        same::<ContactPhone>(&mut self.paper.typed, before);
        same::<ContactPostal>(&mut self.paper.typed, before);
        same::<ContactPage>(&mut self.paper.typed, before);
        same::<ContactChat>(&mut self.paper.typed, before);
    }

    fn number_added(&mut self) {
        fn number<T: Listed>(card: &mut FormCard, next: &mut u32) {
            for entry in T::list_mut(card).iter_mut().filter(|entry| entry.id == 0) {
                entry.id = *next;
                *next += 1;
            }
        }
        let next = &mut self.paper.next_added;
        number::<ContactEmail>(&mut self.paper.typed, next);
        number::<ContactPhone>(&mut self.paper.typed, next);
        number::<ContactPostal>(&mut self.paper.typed, next);
        number::<ContactPage>(&mut self.paper.typed, next);
        number::<ContactChat>(&mut self.paper.typed, next);
    }

    /// Fields that say something show; an address and a number have a line in any case.
    fn show_what_is_there(&mut self) {
        let has = [
            (
                "birthday",
                self.paper.typed.birthday != ContactDay::Unsaid
                    || self.paper.starts_at == "birthday",
            ),
            ("nickname", !self.paper.typed.nickname.is_empty()),
            ("notes", !self.paper.typed.notes.is_empty()),
            ("group", !self.paper.groups.is_empty()),
        ];
        for (id, _) in has.into_iter().filter(|(_, has)| *has) {
            if !self.paper.shown.contains(&id) {
                self.paper.shown.push(id);
            }
        }
        if self.paper.typed.emails.is_empty() {
            self.add::<ContactEmail>(ContactField::Emails);
        }
        if self.paper.typed.phones.is_empty() {
            self.add::<ContactPhone>(ContactField::Phones);
        }
    }

    // ----- Where it is kept -----

    /// The places it is written to: the chosen one of somebody new, all of somebody who is there.
    fn writes_to(&self) -> Vec<&FormPlace> {
        let Some(form) = &self.paper.form else {
            return Vec::new();
        };
        let is_it =
            |one: &&FormPlace| form.contact.is_some() || Some(one.place.id) == self.paper.place;
        form.places.iter().filter(is_it).collect()
    }

    fn abilities(&self) -> Vec<ContactAbilities> {
        self.writes_to().into_iter().map(|one| one.can).collect()
    }

    fn server(&self) -> &'static str {
        // The one that has limits is the one whose words are needed.
        let places = self.writes_to();
        let limited = places
            .iter()
            .find(|one| one.can.limits.is_some())
            .or(places.first());
        limited.map_or("The server", |one| server(&self.data, one.place.account))
    }

    /// The kinds a line can have in any of the places.
    fn kinds_of(&self, field: ContactField) -> Vec<ContactLabel> {
        let mut all: Vec<ContactLabel> = Vec::new();
        let mut places = self.abilities();
        places.sort_by_key(|can| std::cmp::Reverse(kinds(can, field).len()));
        for can in &places {
            for kind in kinds(can, field) {
                if !all.contains(kind) {
                    all.push(kind.clone());
                }
            }
        }
        all
    }

    fn is_locked(&self, field: ContactField) -> bool {
        self.paper
            .form
            .as_ref()
            .is_some_and(|form| form.locked.contains(&field))
    }

    /// The kind a new line begins with: the first there is room for, or `None` when there is none at all.
    fn free_kind(&self, field: ContactField) -> Option<ContactLabel> {
        if self.is_locked(field) {
            return None;
        }
        let mut kinds = self.kinds_of(field);
        if kinds.is_empty() {
            kinds.push(ContactLabel::Other);
        }
        let places = self.abilities();
        let card = for_core(&self.paper.typed);
        kinds
            .into_iter()
            .find(|kind| has_room(&places, &card, field, kind))
    }

    fn add<T: Listed>(&mut self, field: ContactField) {
        let Some(label) = self.free_kind(field) else {
            return;
        };
        let id = self.paper.next_added;
        self.paper.next_added += 1;
        T::list_mut(&mut self.paper.typed).push(Entry {
            id,
            value: T::new(label),
        });
    }

    /// What there is no room for, in every place it is written to.
    fn no_room(&self) -> Vec<FormTrouble> {
        let card = for_core(&self.paper.typed);
        let mut places = self.abilities().into_iter();
        let matters = |trouble: &FormTrouble| {
            matches!(
                trouble,
                FormTrouble::NoRoom { .. } | FormTrouble::NoSuchKind { .. }
            )
        };
        let Some(first) = places.next() else {
            return Vec::new();
        };
        let mut found: Vec<FormTrouble> = troubles(&first, &card)
            .into_iter()
            .filter(matters)
            .collect();
        for can in places {
            let other = troubles(&can, &card);
            found.retain(|trouble| other.contains(trouble));
        }
        found
    }

    // ----- What is shown -----

    pub(crate) fn face(&self, calendar: &Calendar) -> Face {
        let Some(form) = &self.paper.form else {
            return Face {
                state: "loading",
                starts_at: self.paper.starts_at,
                ..Face::default()
            };
        };
        let state = match form.state {
            FormState::Loading => "loading",
            FormState::Gone => "gone",
            FormState::Ready if self.is_saving => "saving",
            FormState::Ready => "ready",
        };
        let is_new = form.contact.is_none();
        let rooms = self.no_room();
        let mut all = rooms.clone();
        all.extend(
            self.troubles
                .iter()
                .filter(|trouble| !rooms.contains(trouble))
                .copied(),
        );
        let problem = |field, line| self.line_problem(&all, field, line);
        let has = |which: fn(&FormTrouble) -> bool| all.iter().any(which);
        let name_problem = if has(|one| matches!(one, FormTrouble::Nobody)) {
            "Give the contact a name or an address."
        } else {
            ""
        };
        let needs_year = has(|one| matches!(one, FormTrouble::NeedsYear));
        let (problem_field, problem_id) = self.first_problem(&all);
        let choices = self.place_choices();
        let groups = self.group_choices();
        let chosen: Vec<&str> = groups
            .iter()
            .filter(|one| one.chosen)
            .map(|one| &*one.text)
            .collect();
        Face {
            state,
            window_title: window_title(form),
            is_new,
            starts_at: self.paper.starts_at,
            keep_in: choices
                .iter()
                .find(|one| one.chosen)
                .map(|one| one.text.clone())
                .unwrap_or_default(),
            places: if choices.len() > 1 {
                choices
            } else {
                Vec::new()
            },
            place_problem: if is_new && form.places.is_empty() {
                "None of your accounts keeps contacts.".to_owned()
            } else {
                String::new()
            },
            shared_text: self.shared_text(form),
            given: self.paper.typed.name.given.clone(),
            family: self.paper.typed.name.family.clone(),
            company: self.paper.typed.company.clone(),
            job: self.paper.typed.job_title.clone(),
            name_problem: name_problem.to_owned(),
            emails: self.lines::<ContactEmail>(ContactField::Emails, |one| &one.address, &problem),
            can_add_email: self.free_kind(ContactField::Emails).is_some(),
            email_note: self.email_note(),
            phones: self.lines::<ContactPhone>(ContactField::Phones, |one| &one.number, &problem),
            can_add_phone: self.free_kind(ContactField::Phones).is_some(),
            phone_note: self.phone_note(),
            chips: self.chips(!groups.is_empty()),
            shown: Shown(self.paper.shown.clone()),
            postals: self.postals(),
            birthday: self
                .paper
                .birthday
                .clone()
                .unwrap_or_else(|| words::birthday(&self.paper.typed.birthday, calendar)),
            birthday_problem: self.birthday_problem(needs_year),
            nickname: self.paper.typed.nickname.clone(),
            websites: self.lines::<ContactPage>(ContactField::Pages, |one| &one.address, &problem),
            notes: self.paper.typed.notes.clone(),
            groups_text: chosen.join(", "),
            groups,
            locked_note: self.locked_note(form),
            problem_field,
            problem_id,
            notice: self.notice(calendar),
            can_save: state == "ready" && rooms.is_empty() && !form.places.is_empty(),
            changed: self.is_changed(),
        }
    }

    fn birthday_problem(&self, needs_year: bool) -> String {
        if self.paper.has_bad_day {
            "Write the day like 2 February or 2 February 1990.".to_owned()
        } else if needs_year {
            format!("{} keeps no birthday without its year.", self.server())
        } else {
            String::new()
        }
    }

    /// Why no address can be added.
    fn email_note(&self) -> String {
        let field = ContactField::Emails;
        let limits = self.writes_to().iter().find_map(|one| one.can.limits);
        match limits {
            Some(limits) if !self.is_locked(field) && self.free_kind(field).is_none() => {
                let most = so_many(limits.emails, "address", "addresses");
                format!("{} keeps {most} for a person.", self.server())
            }
            _ => String::new(),
        }
    }

    /// Why no number can be added.
    fn phone_note(&self) -> String {
        let field = ContactField::Phones;
        if self.is_locked(field) || self.free_kind(field).is_some() {
            return String::new();
        }
        format!("{} has no room for another number.", self.server())
    }

    fn locked_note(&self, form: &Form) -> String {
        if form.locked.is_empty() {
            return String::new();
        }
        let place = form.places.first();
        let server = place.map_or("The server", |one| server(&self.data, one.place.account));
        format!("{server} sent only a part of this, so it can't be changed here.")
    }

    fn place_choices(&self) -> Vec<Choice> {
        let Some(form) = self
            .paper
            .form
            .as_ref()
            .filter(|form| form.contact.is_none())
        else {
            return Vec::new();
        };
        let choice = |one: &FormPlace| Choice {
            id: String::new(),
            text: words::place(&self.data, &one.place),
            chosen: Some(one.place.id) == self.paper.place,
        };
        form.places.iter().map(choice).collect()
    }

    fn shared_text(&self, form: &Form) -> String {
        if form.contact.is_none() || form.places.len() < 2 {
            return String::new();
        }
        let account = |one: &FormPlace| self.data.name(one.place.account).to_owned();
        let mut names: Vec<String> = form.places.iter().map(account).collect();
        names.dedup();
        if names.len() < form.places.len() {
            // Two address books of one account.
            names = form
                .places
                .iter()
                .map(|one| words::place(&self.data, &one.place))
                .collect();
        }
        let names: Vec<String> = names.into_iter().map(|name| format!("in {name}")).collect();
        let to = if names.len() == 2 {
            "both"
        } else {
            "all of them"
        };
        format!(
            "This person is {}. Changes go to {to}; an address or number stays where it is.",
            listed(&names)
        )
    }

    fn lines<T: Listed + Clone>(
        &self,
        field: ContactField,
        text: fn(&T) -> &String,
        problem: &dyn Fn(ContactField, usize) -> String,
    ) -> Vec<Typed> {
        let locked = self.is_locked(field);
        let lines = T::list(&self.paper.typed).iter().enumerate();
        lines
            .map(|(at, entry)| Typed {
                id: handle(entry.id),
                value: text(&entry.value).clone(),
                kinds: self.kind_choices(field, entry.value.clone().label()),
                problem: problem(field, at),
                locked,
            })
            .collect()
    }

    fn kind_choices(&self, field: ContactField, own: &ContactLabel) -> Vec<Choice> {
        let mut kinds = self.kinds_of(field);
        if kinds.is_empty() {
            return Vec::new();
        }
        if !kinds.contains(own) {
            // One's own word for it, or a kind of the other place.
            kinds.push(own.clone());
        }
        let choice = |kind: &ContactLabel| {
            let text = words::kind(kind).to_owned();
            Choice {
                id: text.to_lowercase(),
                text,
                chosen: kind == own,
            }
        };
        kinds.iter().map(choice).collect()
    }

    fn postals(&self) -> Vec<Postal> {
        let one = |entry: &Entry<ContactPostal>| {
            let mut address = entry.value.clone();
            let says = |(id, label)| {
                (
                    id,
                    label,
                    part(&mut address, id)
                        .map(|text| text.clone())
                        .unwrap_or_default(),
                )
            };
            let parts = PARTS.into_iter().map(says).collect();
            let kinds = self.kind_choices(ContactField::Addresses, &entry.value.label);
            Postal {
                id: handle(entry.id),
                parts,
                kinds,
            }
        };
        self.paper.typed.addresses.iter().map(one).collect()
    }

    fn chips(&self, has_groups: bool) -> Vec<Chip> {
        let shows = |id: &str| self.paper.shown.contains(&id);
        let chip = |id, text| Chip { id, text };
        let mut chips = Vec::new();
        if self.free_kind(ContactField::Addresses).is_some() {
            chips.push(chip("postal", "Postal address"));
        }
        for (id, text, field) in [
            ("birthday", "Birthday", ContactField::Birthday),
            ("nickname", "Nickname", ContactField::Nickname),
        ] {
            if !shows(id) && !self.is_locked(field) {
                chips.push(chip(id, text));
            }
        }
        if self.free_kind(ContactField::Pages).is_some() {
            chips.push(chip("website", "Website"));
        }
        if !shows("notes") && !self.is_locked(ContactField::Notes) {
            chips.push(chip("notes", "Notes"));
        }
        if !shows("group") && has_groups {
            chips.push(chip("group", "Group"));
        }
        chips
    }

    /// The groups of the accounts it is written to.
    fn choosable(&self) -> Vec<&ShownGroup> {
        let accounts: Vec<AccountId> = self
            .writes_to()
            .iter()
            .map(|one| one.place.account)
            .collect();
        let groups = self
            .paper
            .form
            .iter()
            .flat_map(|form| &form.groups)
            .map(|(group, _)| group);
        groups
            .filter(|group| accounts.contains(&group.account))
            .collect()
    }

    fn group_choices(&self) -> Vec<Choice> {
        let groups = self.choosable();
        let is_one = groups
            .iter()
            .all(|group| group.account == groups[0].account);
        let choice = |group: &&ShownGroup| Choice {
            id: String::new(),
            text: if is_one {
                group.name.clone()
            } else {
                format!("{} · {}", group.name, self.data.name(group.account))
            },
            chosen: self.paper.groups.contains(&group.id),
        };
        groups.iter().map(choice).collect()
    }

    fn notice(&self, calendar: &Calendar) -> Bar {
        let Some(other) = &self.paper.other else {
            return Bar::default();
        };
        let (typed, now) = (
            ContactCard::from(&self.paper.typed),
            ContactCard::from(other),
        );
        Bar {
            id: "elsewhere".to_owned(),
            icon: "info",
            title: "",
            text: words::changed_elsewhere(
                &self.paper.conflicts,
                Some(&typed),
                Some(&now),
                calendar,
            ),
            actions: vec![
                Action::new("take", "Take that over", "", "link"),
                Action::new("keep", "Keep mine", "", "link"),
            ],
        }
    }

    fn line_problem(&self, all: &[FormTrouble], field: ContactField, line: usize) -> String {
        let mut found = all.iter().filter_map(|trouble| match trouble {
            FormTrouble::NotAnAddress { line: at }
                if field == ContactField::Emails && *at == line =>
            {
                let typed = self
                    .paper
                    .typed
                    .emails
                    .get(line)
                    .map_or("", |entry| entry.value.address.trim());
                Some(wrong_address(typed).to_owned())
            }
            FormTrouble::NoRoom {
                field: of,
                line: at,
                most,
            } if *of == field && *at == line => Some(self.no_room_text(field, line, *most)),
            FormTrouble::NoSuchKind {
                field: of,
                line: at,
            } if *of == field && *at == line => Some(format!(
                "{} doesn't keep this kind. Choose another one.",
                self.server()
            )),
            _ => None,
        });
        found.next().unwrap_or_default()
    }

    fn no_room_text(&self, field: ContactField, line: usize, most: usize) -> String {
        let what = match field {
            ContactField::Phones => {
                let kind = self
                    .paper
                    .typed
                    .phones
                    .get(line)
                    .map_or(&ContactLabel::Mobile, |entry| &entry.value.label);
                let kind = words::kind(kind).to_lowercase();
                so_many(most, &format!("{kind} number"), &format!("{kind} numbers"))
            }
            ContactField::Pages => so_many(most, "website", "websites"),
            _ => so_many(most, "address", "addresses"),
        };
        format!("{} keeps {what} for a person.", self.server())
    }

    /// Where the keyboard goes: the field, and its line.
    fn first_problem(&self, all: &[FormTrouble]) -> (&'static str, String) {
        let id = |field: ContactField, line: usize| {
            let id = match field {
                ContactField::Emails => self.paper.typed.emails.get(line).map(|entry| entry.id),
                ContactField::Phones => self.paper.typed.phones.get(line).map(|entry| entry.id),
                ContactField::Pages => self.paper.typed.pages.get(line).map(|entry| entry.id),
                ContactField::Addresses => {
                    self.paper.typed.addresses.get(line).map(|entry| entry.id)
                }
                _ => None,
            };
            id.map(handle).unwrap_or_default()
        };
        for trouble in all {
            let (field, line) = match trouble {
                FormTrouble::Nobody => return ("name", String::new()),
                FormTrouble::NeedsYear => return ("birthday", String::new()),
                FormTrouble::NotAnAddress { line } => (ContactField::Emails, *line),
                FormTrouble::NoRoom { field, line, .. }
                | FormTrouble::NoSuchKind { field, line } => (*field, *line),
                FormTrouble::Locked(_) | FormTrouble::NoPlace => continue,
            };
            let name = match field {
                ContactField::Emails => "email",
                ContactField::Phones => "phone",
                ContactField::Pages => "website",
                ContactField::Addresses => "postal",
                _ => continue,
            };
            return (name, id(field, line));
        }
        if self.paper.has_bad_day {
            ("birthday", String::new())
        } else {
            ("", String::new())
        }
    }

    fn is_changed(&self) -> bool {
        let Some(form) = &self.paper.form else {
            return false;
        };
        let mut before: Vec<ContactGroupId> = form
            .groups
            .iter()
            .filter(|(_, on)| *on)
            .map(|(group, _)| group.id)
            .collect();
        let mut now = self.paper.groups.clone();
        before.sort_unstable();
        now.sort_unstable();
        said(&self.paper.typed) != said(&form.card) || before != now || self.paper.has_bad_day
    }

    // ----- What the user does -----

    pub(crate) fn set_place(&mut self, index: i32) {
        let places = self
            .paper
            .form
            .as_ref()
            .filter(|form| form.contact.is_none())
            .map(|form| &form.places);
        let place = usize::try_from(index)
            .ok()
            .and_then(|index| places?.get(index));
        if let Some(place) = place.map(|one| one.place.id) {
            self.paper.place = Some(place);
            self.troubles.clear();
            // Groups are of one account.
            let there: Vec<ContactGroupId> =
                self.choosable().iter().map(|group| group.id).collect();
            self.paper.groups.retain(|group| there.contains(group));
        }
    }

    pub(crate) fn set_text(&mut self, id: &str, text: &str, calendar: &Calendar) {
        let field = match id {
            "given" | "family" => ContactField::Name,
            "company" => ContactField::Company,
            "job" => ContactField::JobTitle,
            "nickname" => ContactField::Nickname,
            "notes" => ContactField::Notes,
            "birthday" => ContactField::Birthday,
            _ => return,
        };
        if self.is_locked(field) {
            return;
        }
        let text_of = match id {
            "given" => &mut self.paper.typed.name.given,
            "family" => &mut self.paper.typed.name.family,
            "company" => &mut self.paper.typed.company,
            "job" => &mut self.paper.typed.job_title,
            "nickname" => &mut self.paper.typed.nickname,
            "notes" => &mut self.paper.typed.notes,
            _ => {
                self.set_birthday(text, calendar);
                return;
            }
        };
        text.clone_into(text_of);
        self.troubles
            .retain(|trouble| *trouble != FormTrouble::Nobody);
    }

    fn set_birthday(&mut self, text: &str, calendar: &Calendar) {
        self.paper.birthday = Some(text.to_owned());
        self.troubles
            .retain(|trouble| *trouble != FormTrouble::NeedsYear);
        // Words that were there before stay what they are.
        let before = self.paper.form.as_ref().map(|form| &form.card.birthday);
        let own = before.filter(|before| words::birthday(before, calendar) == text.trim());
        self.paper.has_bad_day = false;
        if let Some(day) = own
            .cloned()
            .or_else(|| words::read_birthday(text, calendar))
        {
            self.paper.typed.birthday = day;
        }
    }

    pub(crate) fn set_entry(&mut self, list: &str, id: &str, text: &str) {
        let Ok(id) = id.parse::<u32>() else {
            return;
        };
        macro_rules! set {
            ($list:ident, $text:ident, $field:ident) => {
                if !self.is_locked(ContactField::$field)
                    && let Some(at) = self
                        .paper
                        .typed
                        .$list
                        .iter()
                        .position(|entry| entry.id == id)
                {
                    text.clone_into(&mut self.paper.typed.$list[at].value.$text);
                    self.typed_in(ContactField::$field, at);
                }
            };
        }
        match list {
            "email" => set!(emails, address, Emails),
            "phone" => set!(phones, number, Phones),
            "website" => set!(pages, address, Pages),
            _ => {}
        }
    }

    /// What was wrong with a line is looked at again when it is saved.
    fn typed_in(&mut self, of: ContactField, at: usize) {
        self.troubles.retain(|trouble| match trouble {
            FormTrouble::Nobody => false,
            FormTrouble::NotAnAddress { line } => of != ContactField::Emails || *line != at,
            FormTrouble::NoRoom { field, .. } | FormTrouble::NoSuchKind { field, .. } => {
                *field != of
            }
            _ => true,
        });
    }

    pub(crate) fn set_postal(&mut self, id: &str, which: &str, text: &str) {
        if self.is_locked(ContactField::Addresses) {
            return;
        }
        let id = id.parse::<u32>().ok();
        let entry = self
            .paper
            .typed
            .addresses
            .iter_mut()
            .find(|entry| Some(entry.id) == id);
        if let Some(part) = entry.and_then(|entry| part(&mut entry.value, which)) {
            text.clone_into(part);
        }
    }

    pub(crate) fn set_kind(&mut self, list: &str, id: &str, kind: &str) {
        fn set<T: Listed>(card: &mut FormCard, id: Option<u32>, kind: ContactLabel) {
            if let Some(entry) = T::list_mut(card)
                .iter_mut()
                .find(|entry| Some(entry.id) == id)
            {
                *entry.value.label() = kind;
            }
        }
        let Some(field) = list_field(list).filter(|field| !self.is_locked(*field)) else {
            return;
        };
        let kinds = self.kinds_of(field);
        let Some(kind) = kinds
            .into_iter()
            .find(|one| words::kind(one).to_lowercase() == kind)
        else {
            return;
        };
        let (card, id) = (&mut self.paper.typed, id.parse::<u32>().ok());
        match field {
            ContactField::Emails => set::<ContactEmail>(card, id, kind),
            ContactField::Phones => set::<ContactPhone>(card, id, kind),
            ContactField::Pages => set::<ContactPage>(card, id, kind),
            _ => set::<ContactPostal>(card, id, kind),
        }
        self.troubles.retain(|trouble| {
            !matches!(
                trouble,
                FormTrouble::NoRoom { .. } | FormTrouble::NoSuchKind { .. }
            )
        });
    }

    pub(crate) fn add_entry(&mut self, list: &str) {
        match list {
            "email" => self.add::<ContactEmail>(ContactField::Emails),
            "phone" => self.add::<ContactPhone>(ContactField::Phones),
            "website" => self.add::<ContactPage>(ContactField::Pages),
            "postal" => self.add::<ContactPostal>(ContactField::Addresses),
            _ => {}
        }
    }

    pub(crate) fn remove_entry(&mut self, list: &str, id: &str) {
        fn remove<T: Listed>(card: &mut FormCard, id: Option<u32>) {
            T::list_mut(card).retain(|entry| Some(entry.id) != id);
        }
        let Some(field) = list_field(list).filter(|field| !self.is_locked(*field)) else {
            return;
        };
        let (card, id) = (&mut self.paper.typed, id.parse::<u32>().ok());
        match field {
            ContactField::Emails => remove::<ContactEmail>(card, id),
            ContactField::Phones => remove::<ContactPhone>(card, id),
            ContactField::Pages => remove::<ContactPage>(card, id),
            _ => remove::<ContactPostal>(card, id),
        }
        // The lines after it stand somewhere else now.
        self.troubles
            .retain(|trouble| matches!(trouble, FormTrouble::Nobody | FormTrouble::NeedsYear));
    }

    pub(crate) fn add_field(&mut self, chip: &str) {
        match chip {
            "website" | "postal" => self.add_entry(chip),
            _ => {
                let field = ["birthday", "nickname", "notes", "group"]
                    .into_iter()
                    .find(|id| *id == chip);
                if let Some(id) = field.filter(|id| !self.paper.shown.contains(id)) {
                    self.paper.shown.push(id);
                }
            }
        }
    }

    pub(crate) fn set_group(&mut self, index: i32, on: bool) {
        let groups = self.choosable();
        let group = usize::try_from(index)
            .ok()
            .and_then(|index| groups.get(index))
            .map(|group| group.id);
        if let Some(group) = group {
            self.choose_group(group, on);
        }
    }

    fn choose_group(&mut self, group: ContactGroupId, on: bool) {
        self.paper.groups.retain(|one| *one != group);
        if on {
            self.paper.groups.push(group);
        }
    }

    pub(crate) fn save(&mut self, calendar: &Calendar) {
        let is_ready = self
            .paper
            .form
            .as_ref()
            .is_some_and(|form| form.state == FormState::Ready && !form.places.is_empty());
        let Some(form) = self
            .paper
            .form
            .as_ref()
            .filter(|_| is_ready && !self.is_saving)
        else {
            return;
        };
        let version = form.version;
        let is_day = self.paper.birthday.as_ref().is_none_or(|text| {
            words::read_birthday(text, calendar).is_some() || {
                // Words nobody touched.
                words::birthday(&form.card.birthday, calendar) == text.trim()
            }
        });
        self.paper.has_bad_day = !is_day;
        if self.paper.has_bad_day || !self.no_room().is_empty() {
            self.effects.push(Does::Raise);
            return;
        }
        self.is_saving = true;
        self.troubles.clear();
        self.ask(ContactsCommand::Save {
            form: self.number,
            version,
            place: self.paper.place,
            card: Box::new(for_core(&self.paper.typed)),
            groups: self.paper.groups.clone(),
        });
    }

    /// `Esc` and Cancel ask nothing: the toast has what was typed.
    pub(crate) fn close(&mut self) {
        if self.origin.is_none() || self.is_saving {
            return;
        }
        self.make_room();
        self.begin(None, Self::blank(""));
        self.ask(ContactsCommand::CloseForm);
    }

    pub(crate) fn notice_acted(&mut self, id: &str) {
        let Some(other) = self.paper.other.take() else {
            return;
        };
        let conflicts = std::mem::take(&mut self.paper.conflicts);
        if id == "take" {
            let before = self.paper.typed.clone();
            for field in conflicts {
                self.paper.typed.take(field, &other);
                if field == ContactField::Birthday {
                    self.paper.birthday = None;
                    self.paper.has_bad_day = false;
                }
            }
            self.number_as(&before);
            self.number_added();
            self.show_what_is_there();
        }
    }
}

fn list_field(list: &str) -> Option<ContactField> {
    Some(match list {
        "email" => ContactField::Emails,
        "phone" => ContactField::Phones,
        "website" => ContactField::Pages,
        "postal" => ContactField::Addresses,
        _ => return None,
    })
}

/// What is wrong with an address.
fn wrong_address(typed: &str) -> &'static str {
    match typed.split_once('@') {
        Some((name, end)) if !name.is_empty() && !end.contains('.') => {
            "The end is missing: it looks like name@example.com."
        }
        _ => "This is no email address: it looks like name@example.com.",
    }
}

#[cfg(test)]
#[path = "contact_form_tests.rs"]
mod tests;
