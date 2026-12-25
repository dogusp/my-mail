//! What a form about somebody shows, and what is wished of whom when it is saved. Pure.
//!
//! **Somebody in two accounts is one form.** What both say stands in it once, and each line knows in which contacts it stands
//! ([`Base`]). When it is saved, a name or a company that was changed goes to all of them; a line is changed and removed where it stands;
//! a new one goes to every account that has room for it. What was not touched is not written.
//!
//! **What isn't shown is never written over.** Where two of them say different things in a field that stands in the form once (another note,
//! another company, another kind of the same number), it shows what the first one says, and only those change that say the same or nothing.
//! The others keep theirs.
//!
//! **A form is compared with what the user saw**, not with what is there by now. When somebody else changes the contact while the form is
//! open, it comes again with another version, and [`merged`] puts what was typed on top of it.

use std::collections::BTreeMap;

use my_mail_model::{
    ContactAbilities, ContactCard, ContactChat, ContactDay, ContactEmail, ContactField, ContactId,
    ContactLabel, ContactLimits, ContactPage, ContactPhone, ContactPostal, ContactWish,
    EmailAddress, PersonName, address_key,
};

/// A line of a list in a form.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Entry<T> {
    /// Its number in this form, in every version of it; 0 for one the user added.
    pub id: u32,
    /// What it says.
    pub value: T,
}

/// Where a line stands: in which of the contacts, and at which place of its list.
type Stand = (usize, usize);

/// What a form says. `Debug` shows nobody.
#[derive(Clone, PartialEq, Eq, Default)]
#[allow(missing_docs, reason = "the names are those of the card")]
pub struct FormCard {
    pub name: PersonName,
    pub nickname: String,
    pub company: String,
    pub department: String,
    pub job_title: String,
    pub emails: Vec<Entry<ContactEmail>>,
    pub phones: Vec<Entry<ContactPhone>>,
    pub addresses: Vec<Entry<ContactPostal>>,
    pub pages: Vec<Entry<ContactPage>>,
    pub chats: Vec<Entry<ContactChat>>,
    pub birthday: ContactDay,
    pub notes: String,
}

impl<T> std::fmt::Debug for Entry<T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Entry({})", self.id)
    }
}

impl std::fmt::Debug for FormCard {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("FormCard").finish_non_exhaustive()
    }
}

/// Why a form can't be saved as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    /// There is neither a name nor an address, or number, to show them by.
    Nobody,
    /// This line of the email addresses is none.
    NotAnAddress {
        /// Its place among them.
        line: usize,
    },
    /// This line has no room in any account the form writes to.
    NoRoom {
        /// The list.
        field: ContactField,
        /// Its place in it.
        line: usize,
        /// So many of its kind are kept.
        most: usize,
    },
    /// This line is of a kind the account doesn't know.
    NoSuchKind {
        /// The list.
        field: ContactField,
        /// Its place in it.
        line: usize,
    },
    /// The account keeps no birthday without its year.
    NeedsYear,
    /// Not all of this is here, so it can't be changed.
    Locked(ContactField),
    /// No account can keep them.
    NoPlace,
}

/// One of the contacts a form is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Own {
    /// `None` for one that is still to be made.
    pub(super) contact: Option<ContactId>,
    pub(super) can: ContactAbilities,
    pub(super) card: ContactCard,
    /// What can't be changed, as not all of it is here.
    pub(super) locked: Vec<ContactField>,
}

impl Own {
    /// Somebody new.
    pub(super) fn new(can: ContactAbilities) -> Self {
        Self {
            contact: None,
            can,
            card: ContactCard::default(),
            locked: Vec::new(),
        }
    }
}

/// What the form showed, and where each line of it stands.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct Base {
    pub(super) card: FormCard,
    pub(super) own: Vec<Own>,
    /// By the number of a line: the contact, as its place in [`Self::own`], and the place in its list.
    stands: BTreeMap<u32, Vec<Stand>>,
}

/// What is to be written.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct Plan {
    /// One for each of [`Base::own`], empty where nothing is different.
    pub(super) wishes: Vec<ContactWish>,
}

/// What can stand in a list of a form.
trait Line: Clone + PartialEq {
    const FIELD: ContactField;
    fn of(card: &ContactCard) -> &Vec<Self>;
    fn in_form(card: &FormCard) -> &Vec<Entry<Self>>;
    fn in_form_mut(card: &mut FormCard) -> &mut Vec<Entry<Self>>;
    fn wish(wish: &mut ContactWish) -> &mut Option<Vec<Self>>;
    /// What makes two of them the same thing. Empty when it says nothing.
    fn key(&self) -> String;
    /// As an account can keep it; `None` when it has no place for one of this kind.
    fn fitted(self, can: &ContactAbilities) -> Option<Self>;
    /// This one as it is after somebody who saw `shown` made `typed` of it: what it says differently from what was shown stays.
    fn after(&self, shown: &Self, typed: &Self) -> Self;
    fn label_mut(&mut self) -> &mut ContactLabel;
    /// Which of the places a server has it takes, and how many of them there are.
    fn slot(&self, limits: &ContactLimits) -> (ContactLabel, usize);
}

fn plain(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Whether a contact says something in a field that nobody saw, as the form shows what another one says.
fn is_unseen(own: &str, shown: &str) -> bool {
    !own.trim().is_empty() && own.trim() != shown.trim()
}

/// A text of a line, the same way. One that differs only in case or spaces was seen: it becomes what the user sees.
fn text_after(own: &str, shown: &str, typed: &str) -> String {
    let is_seen = plain(own) == plain(shown);
    let is_kept = !is_seen && (typed == shown || is_unseen(own, shown));
    if is_kept { own } else { typed }.to_owned()
}

fn label_after(own: &ContactLabel, shown: &ContactLabel, typed: &ContactLabel) -> ContactLabel {
    let is_unseen = *own != ContactLabel::Other && own != shown;
    if typed == shown || is_unseen {
        own
    } else {
        typed
    }
    .clone()
}

macro_rules! lists {
    ($type:ty, $field:ident, $list:ident; $what:ident $(, $part:ident)* $(; $flag:ident)?) => {
        const FIELD: ContactField = ContactField::$field;
        fn of(card: &ContactCard) -> &Vec<Self> { &card.$list }
        fn in_form(card: &FormCard) -> &Vec<Entry<Self>> { &card.$list }
        fn in_form_mut(card: &mut FormCard) -> &mut Vec<Entry<Self>> { &mut card.$list }
        fn wish(wish: &mut ContactWish) -> &mut Option<Vec<Self>> { &mut wish.$list }
        fn label_mut(&mut self) -> &mut ContactLabel { &mut self.label }
        fn after(&self, shown: &Self, typed: &Self) -> Self {
            Self {
                // The line is this address or this number: whoever says it has it, however it is written.
                $what: if typed.$what == shown.$what { self.$what.clone() } else { typed.$what.clone() },
                $($part: text_after(&self.$part, &shown.$part, &typed.$part),)*
                label: label_after(&self.label, &shown.label, &typed.label),
                $($flag: if typed.$flag == shown.$flag { self.$flag } else { typed.$flag },)?
            }
        }
    };
}

impl Line for ContactEmail {
    lists! { ContactEmail, Emails, emails; address; is_preferred }

    fn key(&self) -> String {
        address_key(self.address.trim())
    }

    fn fitted(mut self, can: &ContactAbilities) -> Option<Self> {
        if !can.kinds_of_email {
            self.label = ContactLabel::Other;
        }
        Some(self)
    }

    fn slot(&self, limits: &ContactLimits) -> (ContactLabel, usize) {
        (ContactLabel::Other, limits.emails)
    }
}

impl Line for ContactPhone {
    lists! { ContactPhone, Phones, phones; number; is_preferred }

    fn key(&self) -> String {
        let digits: String = self.number.chars().filter(char::is_ascii_digit).collect();
        if digits.is_empty() {
            plain(&self.number)
        } else {
            digits
        }
    }

    fn fitted(self, can: &ContactAbilities) -> Option<Self> {
        let is_known = matches!(
            self.label,
            ContactLabel::Work | ContactLabel::Home | ContactLabel::Mobile
        );
        (can.limits.is_none() || is_known).then_some(self)
    }

    fn slot(&self, limits: &ContactLimits) -> (ContactLabel, usize) {
        let most = match self.label {
            ContactLabel::Work => limits.work_phones,
            ContactLabel::Home => limits.home_phones,
            _ => limits.mobile_phones,
        };
        (self.label.clone(), most)
    }
}

impl Line for ContactPostal {
    lists! { ContactPostal, Addresses, addresses; street, po_box, extended, city, region, code, country }

    fn key(&self) -> String {
        let parts = [
            &self.po_box,
            &self.extended,
            &self.street,
            &self.code,
            &self.city,
            &self.region,
            &self.country,
        ];
        let parts = parts.map(|part| plain(part));
        if parts.iter().all(String::is_empty) {
            String::new()
        } else {
            parts.join("\n")
        }
    }

    fn fitted(self, can: &ContactAbilities) -> Option<Self> {
        let is_known = matches!(
            self.label,
            ContactLabel::Work | ContactLabel::Home | ContactLabel::Other
        );
        (can.limits.is_none() || is_known).then_some(self)
    }

    fn slot(&self, limits: &ContactLimits) -> (ContactLabel, usize) {
        (self.label.clone(), limits.addresses)
    }
}

impl Line for ContactPage {
    lists! { ContactPage, Pages, pages; address }

    fn key(&self) -> String {
        self.address.trim().to_owned()
    }

    fn fitted(mut self, can: &ContactAbilities) -> Option<Self> {
        if can.limits.is_some() {
            // The one page there is room for is that of the company.
            self.label = ContactLabel::Work;
        }
        Some(self)
    }

    fn slot(&self, limits: &ContactLimits) -> (ContactLabel, usize) {
        (ContactLabel::Work, limits.pages)
    }
}

impl Line for ContactChat {
    lists! { ContactChat, Chats, chats; address, service }

    fn key(&self) -> String {
        let address = plain(&self.address);
        if address.is_empty() {
            return address;
        }
        format!("{}\n{address}", plain(&self.service))
    }

    fn fitted(mut self, can: &ContactAbilities) -> Option<Self> {
        if can.limits.is_some() {
            if !self.service.trim().is_empty() {
                return None;
            }
            self.label = ContactLabel::Other;
        }
        Some(self)
    }

    fn slot(&self, limits: &ContactLimits) -> (ContactLabel, usize) {
        (ContactLabel::Other, limits.chats)
    }
}

/// Does the same for every field that is one text, and for every list.
macro_rules! every_text {
    ($do:ident) => {
        $do!(nickname, Nickname);
        $do!(company, Company);
        $do!(department, Department);
        $do!(job_title, JobTitle);
        $do!(notes, Notes);
    };
}
macro_rules! every_list {
    ($do:ident) => {
        $do!(ContactEmail);
        $do!(ContactPhone);
        $do!(ContactPostal);
        $do!(ContactPage);
        $do!(ContactChat);
    };
}

/// The kinds a line can have in an account; none when it keeps none.
#[must_use]
pub fn kinds(can: &ContactAbilities, field: ContactField) -> &'static [ContactLabel] {
    use ContactLabel as Kind;
    match field {
        ContactField::Emails if can.kinds_of_email => &[Kind::Work, Kind::Home, Kind::Other],
        ContactField::Phones if can.limits.is_some() => &[Kind::Mobile, Kind::Work, Kind::Home],
        ContactField::Phones => &[
            Kind::Mobile,
            Kind::Work,
            Kind::Home,
            Kind::Main,
            Kind::WorkFax,
            Kind::HomeFax,
            Kind::OtherFax,
            Kind::Pager,
            Kind::Other,
        ],
        ContactField::Addresses => &[Kind::Work, Kind::Home, Kind::Other],
        ContactField::Pages if can.limits.is_none() => &[Kind::Work, Kind::Home, Kind::Other],
        _ => &[],
    }
}

/// What is in the way of keeping somebody new who says this in an account: for each line while the form is open, and when another
/// "Keep in" is chosen.
#[must_use]
pub fn troubles(can: &ContactAbilities, card: &FormCard) -> Vec<Trouble> {
    let base = Base::new(vec![Own::new(*can)], None);
    base.plan(card).err().unwrap_or_default()
}

/// Whether another line of this kind has room in one of these accounts, beside those of the form.
#[must_use]
pub fn has_room(
    places: &[ContactAbilities],
    card: &FormCard,
    field: ContactField,
    kind: &ContactLabel,
) -> bool {
    fn fits<T: Line>(places: &[ContactAbilities], card: &FormCard, one: &T) -> bool {
        places.iter().any(|can| {
            let Some(limits) = &can.limits else {
                return true;
            };
            let Some(one) = one.clone().fitted(can) else {
                return false;
            };
            let (slot, most) = one.slot(limits);
            let there = T::in_form(card).iter();
            let there = there.filter_map(|entry| entry.value.clone().fitted(can));
            there.filter(|entry| entry.slot(limits).0 == slot).count() < most
        })
    }
    let label = kind.clone();
    let text = String::new;
    match field {
        ContactField::Emails => {
            let one = ContactEmail {
                address: text(),
                label,
                is_preferred: false,
            };
            fits(places, card, &one)
        }
        ContactField::Phones => {
            let one = ContactPhone {
                number: text(),
                label,
                is_preferred: false,
            };
            fits(places, card, &one)
        }
        ContactField::Addresses => fits(places, card, &no_address(label)),
        ContactField::Pages => {
            let one = ContactPage {
                address: text(),
                label,
            };
            fits(places, card, &one)
        }
        ContactField::Chats => {
            let one = ContactChat {
                address: text(),
                service: text(),
                label,
            };
            fits(places, card, &one)
        }
        // Everything else is there once.
        _ => true,
    }
}

const fn no_address(label: ContactLabel) -> ContactPostal {
    ContactPostal {
        po_box: String::new(),
        extended: String::new(),
        street: String::new(),
        city: String::new(),
        region: String::new(),
        code: String::new(),
        country: String::new(),
        label,
    }
}

impl From<&ContactCard> for FormCard {
    /// Everything in it is new.
    fn from(card: &ContactCard) -> Self {
        fn new<T: Clone>(list: &[T]) -> Vec<Entry<T>> {
            let entry = |value: &T| Entry {
                id: 0,
                value: value.clone(),
            };
            list.iter().map(entry).collect()
        }
        Self {
            name: card.name.clone(),
            nickname: card.nickname.clone(),
            company: card.company.clone(),
            department: card.department.clone(),
            job_title: card.job_title.clone(),
            emails: new(&card.emails),
            phones: new(&card.phones),
            addresses: new(&card.addresses),
            pages: new(&card.pages),
            chats: new(&card.chats),
            birthday: card.birthday.clone(),
            notes: card.notes.clone(),
        }
    }
}

impl From<&FormCard> for ContactCard {
    fn from(card: &FormCard) -> Self {
        fn values<T: Clone>(list: &[Entry<T>]) -> Vec<T> {
            list.iter().map(|entry| entry.value.clone()).collect()
        }
        Self {
            name: card.name.clone(),
            nickname: card.nickname.clone(),
            company: card.company.clone(),
            department: card.department.clone(),
            job_title: card.job_title.clone(),
            emails: values(&card.emails),
            phones: values(&card.phones),
            addresses: values(&card.addresses),
            pages: values(&card.pages),
            chats: values(&card.chats),
            birthday: card.birthday.clone(),
            notes: card.notes.clone(),
        }
    }
}

impl Base {
    /// The form of these contacts together. Lines that are in `before` too, or changed there, keep their numbers.
    pub(super) fn new(own: Vec<Own>, before: Option<&Self>) -> Self {
        let mut base = Self {
            own,
            ..Self::default()
        };
        let first = |of: &dyn Fn(&ContactCard) -> String| {
            let all = base.own.iter().map(|own| of(&own.card));
            all.into_iter()
                .find(|text| !text.trim().is_empty())
                .unwrap_or_default()
        };
        let mut card = FormCard::default();
        macro_rules! text {
            ($text:ident, $_field:ident) => {
                card.$text = first(&|card| card.$text.clone());
            };
        }
        every_text!(text);
        let mut names = base.own.iter().map(|own| &own.card.name);
        let name = names.find(|name| **name != PersonName::default());
        card.name = name.cloned().unwrap_or_default();
        let mut days = base.own.iter().map(|own| &own.card.birthday);
        let day = days.find(|day| **day != ContactDay::Unsaid);
        card.birthday = day.cloned().unwrap_or_default();
        base.card = card;
        let mut next = 1 + before
            .and_then(|before| before.stands.keys().last().copied())
            .unwrap_or(0);
        macro_rules! list {
            ($type:ty) => {
                base.put::<$type>(before, &mut next);
            };
        }
        every_list!(list);
        base
    }

    fn put<T: Line>(&mut self, before: Option<&Self>, next: &mut u32) {
        // The same thing in several contacts is one line.
        let mut lines: Vec<(String, T, Vec<Stand>)> = Vec::new();
        for (part, own) in self.own.iter().enumerate() {
            for (place, value) in T::of(&own.card).iter().enumerate() {
                let key = value.key();
                let there = lines.iter_mut().find(|(known, _, stands)| {
                    // Said twice in one contact it is two lines: each can be taken out.
                    *known == key && stands.iter().all(|(other, _)| *other != part)
                });
                match there {
                    Some((_, shown, stands)) => {
                        // Where kinds are kept it says more.
                        let mut said = value.clone();
                        if *shown.label_mut() == ContactLabel::Other {
                            *shown.label_mut() = said.label_mut().clone();
                        }
                        stands.push((part, place));
                    }
                    None => lines.push((key, value.clone(), vec![(part, place)])),
                }
            }
        }
        let mut taken: Vec<u32> = Vec::new();
        let mut ids: Vec<u32> = vec![0; lines.len()];
        if let Some(before) = before {
            // Who says the same, and then who stands where another stood.
            for (id, (key, _, _)) in ids.iter_mut().zip(&lines) {
                let same = T::in_form(&before.card)
                    .iter()
                    .find(|entry| entry.value.key() == *key && !taken.contains(&entry.id));
                if let Some(same) = same {
                    *id = same.id;
                    taken.push(same.id);
                }
            }
            for (id, (_, _, stands)) in ids.iter_mut().zip(&lines).filter(|(id, _)| **id == 0) {
                let places: Vec<_> = stands
                    .iter()
                    .map(|(part, place)| (self.own[*part].contact, *place))
                    .collect();
                let same = T::in_form(&before.card).iter().find(|entry| {
                    let stood = before.stands.get(&entry.id).into_iter().flatten();
                    !taken.contains(&entry.id)
                        && stood
                            .map(|(part, place)| (before.own[*part].contact, *place))
                            .any(|stood| places.contains(&stood))
                });
                if let Some(same) = same {
                    *id = same.id;
                    taken.push(same.id);
                }
            }
        }
        let mut entries = Vec::with_capacity(lines.len());
        for (mut id, (_, value, stands)) in ids.into_iter().zip(lines) {
            if id == 0 {
                id = *next;
                *next += 1;
            }
            self.stands.insert(id, stands);
            entries.push(Entry { id, value });
        }
        *T::in_form_mut(&mut self.card) = entries;
    }

    /// What is to be written so that all of them say what was typed.
    pub(super) fn plan(&self, typed: &FormCard) -> Result<Plan, Vec<Trouble>> {
        let mut troubles = Vec::new();
        if self.own.is_empty() {
            return Err(vec![Trouble::NoPlace]);
        }
        let mut wishes = vec![ContactWish::default(); self.own.len()];
        if typed.name != self.card.name {
            let is_locked = self.say(&mut wishes, ContactField::Name, |own, wish| {
                let name = renamed(&own.card.name, &self.card.name, &typed.name);
                wish.name = (name != own.card.name).then_some(name);
            });
            troubles.extend(is_locked);
        }
        macro_rules! text {
            ($text:ident, $field:ident) => {
                if typed.$text.trim() != self.card.$text.trim() {
                    let is_locked = self.say(&mut wishes, ContactField::$field, |own, wish| {
                        let text = typed.$text.trim();
                        let is_other =
                            text != own.card.$text && !is_unseen(&own.card.$text, &self.card.$text);
                        wish.$text = is_other.then(|| text.to_owned());
                    });
                    troubles.extend(is_locked);
                }
            };
        }
        every_text!(text);
        macro_rules! list {
            ($type:ty) => {
                troubles.extend(self.lines::<$type>(typed, &mut wishes));
            };
        }
        every_list!(list);
        troubles.extend(self.birthday(typed, &mut wishes));
        let is_nobody = |(own, wish): (&Own, &ContactWish)| {
            // One that was nobody before is none of the user's doing.
            (own.contact.is_none() || !wish.is_empty()) && own.card.with(wish).is_nobody()
        };
        if self.own.iter().zip(&wishes).any(is_nobody) {
            troubles.push(Trouble::Nobody);
        }
        if troubles.is_empty() {
            Ok(Plan { wishes })
        } else {
            Err(troubles)
        }
    }

    /// Writes one field of every contact. What is in the way when one of them can't be changed.
    fn say(
        &self,
        wishes: &mut [ContactWish],
        field: ContactField,
        write: impl Fn(&Own, &mut ContactWish),
    ) -> Option<Trouble> {
        for (own, wish) in self.own.iter().zip(&mut *wishes) {
            write(own, wish);
            if own.locked.contains(&field) && wish.fields().contains(&field) {
                return Some(Trouble::Locked(field));
            }
        }
        None
    }

    fn birthday(&self, typed: &FormCard, wishes: &mut [ContactWish]) -> Option<Trouble> {
        if typed.birthday == self.card.birthday {
            return None;
        }
        let is_seen = |own: &Own| {
            own.card.birthday == ContactDay::Unsaid || own.card.birthday == self.card.birthday
        };
        let is_kept = |own: &Own| match &typed.birthday {
            ContactDay::Unsaid => true,
            ContactDay::Day(day) => own.can.birthday_without_year || day.year().is_some(),
            ContactDay::Words(_) => own.can.birthday_without_year,
        };
        if !self.own.iter().any(|own| is_seen(own) && is_kept(own)) {
            return Some(Trouble::NeedsYear);
        }
        self.say(wishes, ContactField::Birthday, |own, wish| {
            let is_other = typed.birthday != own.card.birthday;
            wish.birthday =
                (is_other && is_seen(own) && is_kept(own)).then(|| typed.birthday.clone());
        })
    }

    /// Writes a list of every contact.
    fn lines<T: Line>(&self, typed: &FormCard, wishes: &mut [ContactWish]) -> Vec<Trouble> {
        let field = T::FIELD;
        let mut troubles = Vec::new();
        // What each of them says in the end; `None` where a line was taken out.
        let mut lists: Vec<Vec<Option<T>>> = self
            .own
            .iter()
            .map(|own| T::of(&own.card).iter().cloned().map(Some).collect())
            .collect();
        let typed = T::in_form(typed);
        let is_there = |id: u32| {
            typed
                .iter()
                .any(|entry| entry.id == id && !entry.value.key().is_empty())
        };
        for shown in T::in_form(&self.card) {
            if !is_there(shown.id) {
                for (part, place) in self.stands.get(&shown.id).into_iter().flatten() {
                    lists[*part][*place] = None;
                }
            }
        }
        for (line, entry) in typed.iter().enumerate() {
            let shown = T::in_form(&self.card).iter();
            let shown = shown
                .clone()
                .find(|shown| shown.id == entry.id && entry.id != 0);
            if entry.value.key().is_empty() || shown.is_some_and(|shown| shown.value == entry.value)
            {
                continue;
            }
            if field == ContactField::Emails && !is_address(&entry.value.key()) {
                troubles.push(Trouble::NotAnAddress { line });
                continue;
            }
            if let Some(shown) = shown {
                for (part, place) in self.stands.get(&shown.id).into_iter().flatten() {
                    let own = &self.own[*part];
                    let value = T::of(&own.card)[*place].after(&shown.value, &entry.value);
                    let Some(value) = value.fitted(&own.can) else {
                        troubles.push(Trouble::NoSuchKind { field, line });
                        break;
                    };
                    lists[*part][*place] = Some(value);
                }
                continue;
            }
            let mut in_the_way = None;
            let mut has_room = false;
            for (own, list) in self.own.iter().zip(&mut lists) {
                match added(own, list, &entry.value) {
                    Ok(()) => has_room = true,
                    Err(most) => in_the_way = in_the_way.or(Some(most)),
                }
            }
            if !has_room {
                troubles.push(match in_the_way.flatten() {
                    Some(most) => Trouble::NoRoom { field, line, most },
                    None if self.own.iter().all(|own| own.locked.contains(&field)) => {
                        Trouble::Locked(field)
                    }
                    None => Trouble::NoSuchKind { field, line },
                });
            }
        }
        for ((own, wish), list) in self.own.iter().zip(wishes).zip(lists) {
            let list: Vec<T> = list.into_iter().flatten().collect();
            if list == *T::of(&own.card) {
                continue;
            }
            if own.locked.contains(&field) {
                troubles.push(Trouble::Locked(field));
            }
            if let Some(most) = is_too_long(own, &list) {
                // A line that was there became another kind, of which there are enough.
                let line = typed.iter().position(|entry| {
                    let before = T::in_form(&self.card).iter();
                    let mut before = before.filter(|shown| shown.id == entry.id);
                    before.any(|shown| shown.value != entry.value)
                });
                let line = line.unwrap_or_default();
                troubles.push(Trouble::NoRoom { field, line, most });
            }
            *T::wish(wish) = Some(list);
        }
        troubles.dedup();
        troubles
    }
}

/// Adds a line to what a contact says. Otherwise how many of its kind there can be, or `None` when it can be none there.
fn added<T: Line>(own: &Own, list: &mut Vec<Option<T>>, value: &T) -> Result<(), Option<usize>> {
    let key = value.key();
    let said = |list: &Vec<Option<T>>| list.iter().flatten().any(|one| one.key() == key);
    if said(list) {
        return Ok(());
    }
    if own.locked.contains(&T::FIELD) {
        return Err(None);
    }
    let value = value.clone().fitted(&own.can).ok_or(None)?;
    if let Some(limits) = &own.can.limits {
        let (slot, most) = value.slot(limits);
        let there = list.iter().flatten();
        if there.filter(|one| one.slot(limits).0 == slot).count() >= most {
            return Err(Some(most));
        }
    }
    list.push(Some(value));
    Ok(())
}

/// Whether a contact would say more of a kind than it can and than it did before; how many it can.
fn is_too_long<T: Line>(own: &Own, list: &[T]) -> Option<usize> {
    let limits = own.can.limits.as_ref()?;
    let count = |list: &[T], slot: &ContactLabel| {
        let same = list.iter().filter(|one| one.slot(limits).0 == *slot);
        same.count()
    };
    list.iter().find_map(|one| {
        let (slot, most) = one.slot(limits);
        (count(list, &slot) > most.max(count(T::of(&own.card), &slot))).then_some(most)
    })
}

fn is_address(text: &str) -> bool {
    text.parse::<EmailAddress>().is_ok()
}

/// A name with the parts of it that were typed: the others stay as they are in this contact, and so does what it calls them otherwise.
fn renamed(own: &PersonName, shown: &PersonName, typed: &PersonName) -> PersonName {
    let parts = |name: &PersonName| {
        [
            &name.given,
            &name.middle,
            &name.family,
            &name.prefix,
            &name.suffix,
        ]
        .map(Clone::clone)
    };
    // A last name has no place beside another first name than the one that was shown.
    let is_another = parts(own)
        .iter()
        .zip(&parts(shown))
        .any(|(own, shown)| is_unseen(own, shown));
    let part = |own: &str, shown: &str, typed: &str| {
        let typed = typed.trim();
        let is_kept = is_unseen(own, shown) || (is_another && own.trim().is_empty());
        if typed == shown.trim() || is_kept {
            own.to_owned()
        } else {
            typed.to_owned()
        }
    };
    PersonName {
        given: part(&own.given, &shown.given, &typed.given),
        middle: part(&own.middle, &shown.middle, &typed.middle),
        family: part(&own.family, &shown.family, &typed.family),
        prefix: part(&own.prefix, &shown.prefix, &typed.prefix),
        suffix: part(&own.suffix, &shown.suffix, &typed.suffix),
    }
}

/// What was typed, on top of what is there by now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merged {
    /// What the form says then. Where both changed the same, what was typed.
    pub card: FormCard,
    /// Where they did: the user takes the other over ([`FormCard::take`]), or keeps their own.
    pub conflicts: Vec<ContactField>,
}

/// Puts what the user typed on top of another version of the form: `seen` is the version they typed it in, `now` the one that came. What they
/// didn't touch is as it is now.
#[must_use]
pub fn merged(seen: &FormCard, typed: &FormCard, now: &FormCard) -> Merged {
    let mut card = now.clone();
    let mut conflicts = Vec::new();
    macro_rules! one {
        ($text:ident, $field:ident) => {
            if typed.$text != seen.$text {
                if now.$text != seen.$text && now.$text != typed.$text {
                    conflicts.push(ContactField::$field);
                }
                card.$text = typed.$text.clone();
            }
        };
    }
    one!(name, Name);
    every_text!(one);
    macro_rules! list {
        ($type:ty) => {
            if merge::<$type>(seen, typed, now, &mut card) {
                conflicts.push(<$type>::FIELD);
            }
        };
    }
    every_list!(list);
    one!(birthday, Birthday);
    conflicts.sort_unstable();
    Merged { card, conflicts }
}

/// The same for a form that was closed and is opened again: `now` counts its lines anew, so those of `seen` and `typed` are found again by
/// what they say. One that says something else by now is there twice, as it is and as it was typed.
#[must_use]
pub fn merged_again(seen: &FormCard, typed: &FormCard, now: &FormCard) -> Merged {
    let (mut seen, mut typed) = (seen.clone(), typed.clone());
    // Every kind of line is counted on from the one before: no number is used twice in a card.
    let mut next = 1;
    macro_rules! list {
        ($type:ty) => {
            for entry in <$type>::in_form(now) {
                next = next.max(entry.id.saturating_add(1));
            }
        };
    }
    every_list!(list);
    macro_rules! list {
        ($type:ty) => {
            recount::<$type>(&mut seen, &mut typed, now, &mut next);
        };
    }
    every_list!(list);
    merged(&seen, &typed, now)
}

fn recount<T: Line>(seen: &mut FormCard, typed: &mut FormCard, now: &FormCard, next: &mut u32) {
    let mut left: Vec<&Entry<T>> = T::in_form(now).iter().collect();
    let mut numbers = Vec::new();
    for entry in T::in_form_mut(seen) {
        let key = entry.value.key();
        let id = if let Some(at) = left.iter().position(|one| one.value.key() == key) {
            left.remove(at).id
        } else {
            *next += 1;
            *next - 1
        };
        numbers.push((entry.id, id));
        entry.id = id;
    }
    for entry in T::in_form_mut(typed) {
        let known = numbers.iter().find(|(before, _)| *before == entry.id);
        entry.id = known.map_or(0, |(_, id)| *id);
    }
}

/// Whether both changed the same line.
fn merge<T: Line>(seen: &FormCard, typed: &FormCard, now: &FormCard, card: &mut FormCard) -> bool {
    let of = |card: &FormCard, id: u32| {
        let mut all = T::in_form(card).iter();
        all.find(|entry| entry.id == id)
            .map(|entry| entry.value.clone())
    };
    let mut is_conflict = false;
    let mut list: Vec<Entry<T>> = Vec::new();
    for entry in T::in_form(now) {
        let Some(before) = of(seen, entry.id) else {
            // Somebody else added it.
            list.push(entry.clone());
            continue;
        };
        let own = of(typed, entry.id);
        if own.as_ref() == Some(&before) {
            list.push(entry.clone());
            continue;
        }
        is_conflict |= entry.value != before && own.as_ref() != Some(&entry.value);
        if let Some(value) = own {
            list.push(Entry {
                id: entry.id,
                value,
            });
        }
    }
    for entry in T::in_form(typed) {
        let is_known = entry.id != 0;
        if is_known && T::in_form(now).iter().any(|there| there.id == entry.id) {
            continue;
        }
        if is_known && of(seen, entry.id).as_ref() == Some(&entry.value) {
            // Somebody else took it out, and the user had left it alone.
            continue;
        }
        is_conflict |= is_known;
        if !list
            .iter()
            .any(|there| there.value.key() == entry.value.key())
            || entry.value.key().is_empty()
        {
            list.push(Entry {
                id: 0,
                value: entry.value.clone(),
            });
        }
    }
    *T::in_form_mut(card) = list;
    is_conflict
}

impl FormCard {
    /// Takes over what another version says in a field ("Take that over").
    pub fn take(&mut self, field: ContactField, from: &Self) {
        macro_rules! one {
            ($text:ident, $field:ident) => {
                if field == ContactField::$field {
                    self.$text.clone_from(&from.$text);
                }
            };
        }
        every_text!(one);
        one!(name, Name);
        one!(birthday, Birthday);
        one!(emails, Emails);
        one!(phones, Phones);
        one!(addresses, Addresses);
        one!(pages, Pages);
        one!(chats, Chats);
    }
}

/// What one contact says when another one of the same person becomes a part of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Union {
    /// What is written to the one that stays.
    pub(super) wish: ContactWish,
    /// What it says then.
    pub(super) card: ContactCard,
    /// Where the one that goes says something the other can't take.
    pub(super) lost: Vec<ContactField>,
}

/// Puts what `other` says beside what `one` does.
pub(super) fn united(one: &Own, other: &ContactCard) -> Union {
    let mut wish = ContactWish::default();
    let mut lost = Vec::new();
    let is_open = |field| !one.locked.contains(&field);
    macro_rules! text {
        ($text:ident, $field:ident) => {
            let (here, there) = (plain(&one.card.$text), plain(&other.$text));
            if !there.is_empty() && here != there {
                if here.is_empty() && is_open(ContactField::$field) {
                    wish.$text = Some(other.$text.clone());
                } else {
                    lost.push(ContactField::$field);
                }
            }
        };
    }
    every_text!(text);
    let words = |name: &PersonName| -> Vec<String> {
        let all = [
            &name.prefix,
            &name.given,
            &name.middle,
            &name.family,
            &name.suffix,
        ];
        let all = all.map(|part| plain(part)).join(" ");
        all.split(' ')
            .filter(|word| !word.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let (here, there) = (words(&one.card.name), words(&other.name));
    if !there.iter().all(|word| here.contains(word)) {
        if here.iter().all(|word| there.contains(word)) && is_open(ContactField::Name) {
            wish.name = Some(other.name.clone());
        } else {
            lost.push(ContactField::Name);
        }
    }
    if other.birthday != ContactDay::Unsaid && other.birthday != one.card.birthday {
        let is_kept = one.can.birthday_without_year
            || matches!(&other.birthday, ContactDay::Day(day) if day.year().is_some());
        if one.card.birthday == ContactDay::Unsaid && is_kept && is_open(ContactField::Birthday) {
            wish.birthday = Some(other.birthday.clone());
        } else {
            lost.push(ContactField::Birthday);
        }
    }
    macro_rules! list {
        ($type:ty) => {
            let mut list: Vec<Option<$type>> =
                <$type>::of(&one.card).iter().cloned().map(Some).collect();
            let before = list.len();
            for value in <$type>::of(other) {
                if !value.key().is_empty() && added(one, &mut list, value).is_err() {
                    lost.push(<$type>::FIELD);
                }
            }
            if list.len() > before {
                *<$type>::wish(&mut wish) = Some(list.into_iter().flatten().collect());
            }
        };
    }
    every_list!(list);
    lost.sort_unstable();
    lost.dedup();
    Union {
        card: one.card.with(&wish),
        wish,
        lost,
    }
}

#[cfg(test)]
#[path = "tests/form.rs"]
mod tests;
