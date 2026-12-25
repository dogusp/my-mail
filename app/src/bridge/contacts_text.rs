//! The words the contacts are spoken of in, on every screen of theirs (DESIGN §3.37, §3.38). Plain Rust, tested without Qt.

use my_mail_core::contacts::{
    Birthday, ContactCard, ContactDay, ContactField, ContactLabel, ContactPostal, Did, FoundEvent,
    NotDone, OccurrenceTime, Place, Stopped, Waits, Wanted, Why,
};
use my_mail_core::{AccountId, AccountKind, DateOrder, Timestamp};

use super::mail_data::MailData;
use super::when::Calendar;

/// An action, a tool or a button: `kind` is how it looks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Action {
    pub(crate) id: &'static str,
    pub(crate) text: String,
    pub(crate) icon: &'static str,
    pub(crate) kind: &'static str,
}

impl Action {
    pub(crate) fn new(
        id: &'static str,
        text: impl Into<String>,
        icon: &'static str,
        kind: &'static str,
    ) -> Self {
        let text = text.into();
        Self {
            id,
            text,
            icon,
            kind,
        }
    }
}

/// A bar over a page or a list. Empty for none.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Bar {
    pub(crate) id: String,
    pub(crate) icon: &'static str,
    pub(crate) title: &'static str,
    pub(crate) text: String,
    pub(crate) actions: Vec<Action>,
}

/// A line of a menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MenuLine {
    pub(crate) command: &'static str,
    pub(crate) text: String,
    pub(crate) keys: &'static str,
    pub(crate) group: &'static str,
    pub(crate) destructive: bool,
    /// It can be done; a line that can't says something.
    pub(crate) available: bool,
}

impl MenuLine {
    pub(crate) fn new(
        group: &'static str,
        command: &'static str,
        text: impl Into<String>,
        keys: &'static str,
    ) -> Self {
        Self {
            command,
            text: text.into(),
            keys,
            group,
            destructive: false,
            available: true,
        }
    }

    pub(crate) fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }

    /// A sentence.
    pub(crate) fn sentence(group: &'static str, command: &'static str, text: &str) -> Self {
        let mut line = Self::new(group, command, text, "");
        line.available = false;
        line
    }
}

/// "10,000".
pub(crate) fn number(number: u32) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// "1 person", "3 people".
pub(crate) fn people(count: u32) -> String {
    match count {
        1 => "1 person".to_owned(),
        count => format!("{} people", number(count)),
    }
}

/// "Platform lead · Example Ltd", or what there is of it.
pub(crate) fn job_line(job: &str, company: &str) -> String {
    let parts = [job.trim(), company.trim()];
    let parts: Vec<&str> = parts.into_iter().filter(|part| !part.is_empty()).collect();
    parts.join(" · ")
}

/// What stands under a name in a list: the job, or else the address.
pub(crate) fn second_line(job: &str, company: &str, address: &str) -> String {
    let line = job_line(job, company);
    if line.is_empty() {
        address.to_owned()
    } else {
        line
    }
}

/// "Lena Fischer, Platform lead, Example Ltd, favourite", without what is empty.
pub(crate) fn spoken(parts: &[&str]) -> String {
    let parts: Vec<&str> = parts
        .iter()
        .copied()
        .filter(|part| !part.is_empty())
        .collect();
    parts.join(", ")
}

/// The kind of an address or a number, as the form offers it.
pub(crate) fn kind(label: &ContactLabel) -> &str {
    match label {
        ContactLabel::Home => "Home",
        ContactLabel::Work => "Work",
        ContactLabel::Mobile => "Mobile",
        ContactLabel::Main => "Main",
        ContactLabel::HomeFax => "Home fax",
        ContactLabel::WorkFax => "Work fax",
        ContactLabel::OtherFax => "Fax",
        ContactLabel::Pager => "Pager",
        ContactLabel::Other => "Other",
        ContactLabel::Custom(words) => words,
    }
}

/// The same behind an address or a number: nothing when nobody said it.
pub(crate) fn kind_behind(label: &ContactLabel) -> &str {
    match label {
        ContactLabel::Other => "",
        label => kind(label),
    }
}

/// What a row says of a change. One that is held back for Undo, or on its way, is nothing to know of while the servers answer.
pub(crate) const fn worth_a_sign(waits: Waits, is_stuck: bool) -> Waits {
    match waits {
        Waits::ToBeSaved if !is_stuck => Waits::Nothing,
        waits => waits,
    }
}

/// The sign of what waits or stopped.
pub(crate) const fn sign(waits: Waits) -> &'static str {
    match waits {
        Waits::Nothing => "",
        Waits::ToBeSaved => "offline",
        Waits::Question => "question",
        Waits::Failed => "error",
    }
}

/// What a sign says to somebody who does not see it.
pub(crate) const fn spoken_sign(waits: Waits) -> &'static str {
    match waits {
        Waits::Nothing => "",
        Waits::ToBeSaved => "waiting to be saved",
        Waits::Question => "asks something",
        Waits::Failed => "not saved",
    }
}

/// Whose server an account is at, at the start of a sentence.
pub(crate) fn server(data: &MailData, account: AccountId) -> &'static str {
    match data.account(account).map(|account| account.kind) {
        Some(AccountKind::Personal | AccountKind::WorkOrSchool) => "Microsoft",
        Some(AccountKind::Gmail | AccountKind::GoogleWorkspace) => "Google",
        _ => "The server",
    }
}

pub(crate) fn is_microsoft(data: &MailData, account: AccountId) -> bool {
    server(data, account) == "Microsoft"
}

/// "Work · Contacts".
pub(crate) fn place(data: &MailData, place: &Place) -> String {
    let name = if place.is_main || place.name.is_empty() {
        "Contacts"
    } else {
        &place.name
    };
    format!("{} · {name}", data.name(place.account))
}

/// "a", "a and b", "a, b and c".
pub(crate) fn listed(words: &[String]) -> String {
    match words {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// "2 February", "2 February 1990", or the words somebody said.
pub(crate) fn birthday(day: &ContactDay, calendar: &Calendar) -> String {
    match day {
        ContactDay::Unsaid => String::new(),
        ContactDay::Words(words) => words.clone(),
        ContactDay::Day(day) => {
            let text = calendar.day_of_the_year(day.month(), day.day());
            match day.year() {
                None => text,
                Some(year) if calendar.date_order() == DateOrder::MonthFirst => {
                    format!("{text}, {year}")
                }
                Some(year) => format!("{text} {year}"),
            }
        }
    }
}

/// The day that was typed: "2 February 1990", "Feb 2nd", "1990-02-02", "2/2" in the user's order. `None` when it is no day.
pub(crate) fn read_birthday(text: &str, calendar: &Calendar) -> Option<ContactDay> {
    let is_month_first = calendar.date_order() == DateOrder::MonthFirst;
    let words: Vec<&str> = text
        .split(|sign: char| !sign.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    if words.is_empty() {
        return text.trim().is_empty().then_some(ContactDay::Unsaid);
    }
    let mut month = None;
    let mut numbers = Vec::new();
    for word in words {
        let digits = word.trim_end_matches(char::is_alphabetic);
        if digits.is_empty() {
            if month.replace(month_named(word)?).is_some() {
                return None;
            }
            continue;
        }
        // "2nd" is a day, "2x" is none.
        let ending = word[digits.len()..].to_lowercase();
        if !matches!(&*ending, "" | "st" | "nd" | "rd" | "th") {
            return None;
        }
        numbers.push((digits.parse::<u16>().ok()?, digits.len() == 4));
    }
    let (year, month, day) = match (month, numbers.as_slice()) {
        (Some(month), [(day, false)]) => (None, month, *day),
        (Some(month), [(day, false), (year, true)] | [(year, true), (day, false)]) => {
            (Some(*year), month, *day)
        }
        (None, [(year, true), (month, false), (day, false)]) => (Some(*year), *month, *day),
        (None, [(one, false), (other, false), rest @ ..]) => {
            let (month, day) = if is_month_first {
                (one, other)
            } else {
                (other, one)
            };
            match rest {
                [] => (None, *month, *day),
                [(year, true)] => (Some(*year), *month, *day),
                _ => return None,
            }
        }
        _ => return None,
    };
    let day = Birthday::new(year, u8::try_from(month).ok()?, u8::try_from(day).ok()?)?;
    Some(ContactDay::Day(day))
}

/// The month a word names, from three letters on.
fn month_named(word: &str) -> Option<u16> {
    let word = word.to_lowercase();
    let is_it =
        |month: &u8| word.len() >= 3 && Calendar::month(*month).to_lowercase().starts_with(&word);
    (1..=12).find(is_it).map(u16::from)
}

/// The parts of a postal address in one line.
pub(crate) fn postal(address: &ContactPostal) -> String {
    let city = format!("{} {}", address.code, address.city);
    let parts = [
        &address.po_box,
        &address.extended,
        &address.street,
        &city,
        &address.region,
        &address.country,
    ];
    let parts = parts.map(|part| part.split_whitespace().collect::<Vec<_>>().join(" "));
    let parts: Vec<String> = parts.into_iter().filter(|part| !part.is_empty()).collect();
    parts.join(", ")
}

/// What a field is called in a sentence.
pub(crate) const fn field(field: ContactField) -> &'static str {
    match field {
        ContactField::Name => "name",
        ContactField::Nickname => "nickname",
        ContactField::Company => "company",
        ContactField::Department => "department",
        ContactField::JobTitle => "job title",
        ContactField::Emails => "email address",
        ContactField::Phones => "number",
        ContactField::Addresses => "address",
        ContactField::Pages => "website",
        ContactField::Chats => "chat address",
        ContactField::Birthday => "birthday",
        ContactField::Notes => "note",
    }
}

/// "the mobile number is now +49 30 5550 0177": what a field says now, and of a list the lines that are not in `wanted`.
fn is_now(
    which: ContactField,
    wanted: Option<&ContactCard>,
    now: &ContactCard,
    calendar: &Calendar,
) -> Vec<String> {
    let name = field(which);
    macro_rules! lines {
        ($list:ident, $text:expr) => {{
            let is_new = |one: &&_| wanted.is_none_or(|wanted| !wanted.$list.contains(one));
            let lines = now.$list.iter().filter(is_new);
            let lines: Vec<String> = lines
                .map(|one| match kind_behind(&one.label) {
                    "" => format!("the {name} is now {}", $text(one)),
                    kind => format!("the {} {name} is now {}", kind.to_lowercase(), $text(one)),
                })
                .collect();
            if lines.is_empty() {
                vec![format!("one {name} is gone")]
            } else {
                lines
            }
        }};
    }
    let text = match which {
        ContactField::Name => now.name.full(),
        ContactField::Nickname => now.nickname.clone(),
        ContactField::Company => now.company.clone(),
        ContactField::Department => now.department.clone(),
        ContactField::JobTitle => now.job_title.clone(),
        ContactField::Birthday => birthday(&now.birthday, calendar),
        ContactField::Emails => {
            return lines!(emails, |one: &my_mail_core::contacts::ContactEmail| one
                .address
                .clone());
        }
        ContactField::Phones => {
            return lines!(phones, |one: &my_mail_core::contacts::ContactPhone| one
                .number
                .clone());
        }
        ContactField::Addresses => return lines!(addresses, postal),
        ContactField::Pages => {
            return lines!(pages, |one: &my_mail_core::contacts::ContactPage| one
                .address
                .clone());
        }
        // Too long for a sentence, or shown nowhere else.
        ContactField::Notes | ContactField::Chats => {
            return vec![format!("the {name} is another one")];
        }
    };
    vec![if text.trim().is_empty() {
        format!("the {name} is gone")
    } else {
        format!("the {name} is now {text}")
    }]
}

/// "Changed somewhere else meanwhile: the mobile number is now +49 30 5550 0177."
pub(crate) fn changed_elsewhere(
    fields: &[ContactField],
    wanted: Option<&ContactCard>,
    now: Option<&ContactCard>,
    calendar: &Calendar,
) -> String {
    let words: Vec<String> = match now {
        Some(now) => fields
            .iter()
            .flat_map(|field| is_now(*field, wanted, now, calendar))
            .collect(),
        None => Vec::new(),
    };
    if words.is_empty() {
        return "Changed somewhere else meanwhile.".to_owned();
    }
    format!("Changed somewhere else meanwhile: {}.", listed(&words))
}

/// What a change that stopped was to do: "save Mateo Ortiz", "rename the group Board".
fn to_do(stopped: &Stopped) -> String {
    let name = &stopped.name;
    match stopped.what {
        Wanted::Add => format!("add {name}"),
        Wanted::Save | Wanted::Star => format!("save {name}"),
        Wanted::Delete => format!("delete {name}"),
        Wanted::AddGroup => format!("make the group {name}"),
        Wanted::RenameGroup => format!("rename the group {name}"),
        Wanted::DeleteGroup => format!("delete the group {name}"),
        Wanted::Members => format!("change the group {name}"),
    }
}

/// A change that stopped, in a sentence.
pub(crate) fn stopped(stopped: &Stopped, data: &MailData, calendar: &Calendar) -> String {
    let server = server(data, stopped.account);
    let to_do = to_do(stopped);
    match &stopped.why {
        Why::ChangedElsewhere {
            fields,
            now,
            wanted,
        } => changed_elsewhere(fields, wanted.as_deref(), now.as_deref(), calendar),
        Why::MayBeDone => {
            format!("Couldn't find out if this was done: {to_do}. {server} didn't answer.")
        }
        Why::NoRoom => format!(
            "Couldn't {to_do}: {} allows no more contacts.",
            data.name(stopped.account)
        ),
        Why::PlaceGone => format!("Couldn't {to_do}. The address book is not there any more."),
        Why::Failed { .. } => format!("Couldn't {to_do}. {server} didn't answer."),
    }
}

/// What is told after something was done; `None` when the screen shows it by itself.
pub(crate) fn did(what: &Did, data: &MailData) -> Option<String> {
    let who = |name: &String, count: u32| {
        if count == 1 {
            name.clone()
        } else {
            people(count)
        }
    };
    Some(match what {
        Did::Deleted { name, people, .. } => format!("Deleted {}", who(name, *people)),
        Did::Starred {
            name,
            people,
            on,
            is_here,
        } => {
            let are = if *people == 1 { "is" } else { "are" };
            let name = who(name, *people);
            match (on, is_here) {
                (true, true) => format!("{name} {are} in Favourites, on this computer"),
                (true, false) => format!("{name} {are} in Favourites"),
                (false, _) => format!("{name} {are} no longer in Favourites"),
            }
        }
        Did::Members {
            name,
            joined,
            left: 0,
            ..
        } => format!("Added {} to {name}", people(*joined)),
        Did::Members {
            name,
            joined: 0,
            left,
            ..
        } => format!("Took {} out of {name}", people(*left)),
        Did::Members { name, .. } => format!("Changed who is in {name}"),
        Did::MadeGroup { name, .. } => format!("Made the group {name}"),
        Did::RenamedGroup { name } => format!("The group is called {name} now"),
        Did::DeletedGroup { name } => format!("Deleted the group {name}"),
        Did::Separated { name, people } => {
            format!("{name} is shown as {} again", in_words(*people))
        }
        Did::KeptApart => return None,
        Did::Joined { name } => format!("{name} is one contact now"),
        Did::Added { name, account, .. } => format!("Added {name} to {}", data.name(*account)),
        Did::Copied { place, .. } => format!("Copied to {}", self::place(data, place)),
    })
}

fn in_words(count: u32) -> String {
    match count {
        2 => "two".to_owned(),
        3 => "three".to_owned(),
        count => number(count),
    }
}

/// Why something was not done; `None` when nothing would have been different.
pub(crate) const fn not_done(why: NotDone) -> Option<&'static str> {
    Some(match why {
        NotDone::Nothing => return None,
        NotDone::Gone => "That contact is not there any more.",
        NotDone::NotAllowed => "This address book can only be read.",
        NotDone::NoGroups => "This account has no groups.",
        NotDone::NameTaken => "There is already a group with this name.",
        NotDone::NoName => "Give the group a name.",
        NotDone::NoAddress => "That is no email address.",
        NotDone::NoRoom => "The account can't keep this.",
        NotDone::Disk => "my-mail couldn't write this on your computer.",
    })
}

/// "Oskar Falk is already deleted at Google." `None` for what can be done the other way round at any time.
pub(crate) fn too_late(what: &Did, data: &MailData) -> Option<String> {
    let Did::Deleted {
        account,
        name,
        people,
    } = what
    else {
        return None;
    };
    let at = match server(data, *account) {
        "The server" => "the server",
        name => name,
    };
    Some(if *people == 1 {
        format!("{name} is already deleted at {at}.")
    } else {
        format!("They are already deleted at {at}.")
    })
}

/// When a meeting is, shortly: "14:00" today, "Thu 14:00", "17 Dec 14:00".
pub(crate) fn meeting_time(event: &FoundEvent, now: Timestamp, calendar: &Calendar) -> String {
    let in_six_days = Timestamp::from_unix_millis(now.unix_millis() + 6 * 24 * 3_600_000);
    match event.time {
        // A weekday says enough for the next six days.
        OccurrenceTime::Timed(start, _) if start < in_six_days => calendar.ahead_short(start),
        OccurrenceTime::Timed(start, _) => {
            let day = calendar.day_of(start).map(|day| calendar.brief(day));
            format!(
                "{} {}",
                day.unwrap_or_default(),
                calendar.time_of_day(start)
            )
        }
        OccurrenceTime::AllDay(first, _) => calendar.brief(first),
    }
}

/// Where a text has what was typed, as the lists mark it ("0+3").
pub(crate) fn marks(text: &str, typed: &str) -> String {
    let ranges = my_mail_core::contacts::marks(text, typed).into_iter();
    let ranges: Vec<std::ops::Range<usize>> = ranges.map(|(from, to)| from..to).collect();
    my_mail_core::utf16_marks(text, &ranges)
}

#[cfg(test)]
mod tests {
    use super::super::contact_details_view::tests::{card, phone};
    use super::super::when::tests::{NOW, american, calendar};
    use super::*;

    fn day(year: Option<u16>, month: u8, day: u8) -> Option<ContactDay> {
        Birthday::new(year, month, day).map(ContactDay::Day)
    }

    #[test]
    fn a_birthday_is_understood_as_people_write_it() {
        let (here, us) = (calendar(NOW), american(NOW));
        for text in [
            "2 February 1990",
            "2. Feb 1990",
            "Feb 2nd, 1990",
            "1990 Feb 2",
            "1990-02-02",
            "02.02.1990",
        ] {
            assert_eq!(read_birthday(text, &here), day(Some(1990), 2, 2), "{text}");
        }
        assert_eq!(read_birthday("3/4", &here), day(None, 4, 3));
        assert_eq!(read_birthday("3/4", &us), day(None, 3, 4));
        assert_eq!(read_birthday("3/4/1990", &us), day(Some(1990), 3, 4));
        assert_eq!(read_birthday("29 February", &here), day(None, 2, 29));
        assert_eq!(read_birthday("  ", &here), Some(ContactDay::Unsaid));
        for text in [
            "soon",
            "February",
            "2",
            "2 Fe",
            "2 Feb 90",
            "30 February",
            "2 13",
            "2x Feb",
            "Feb Mar 2",
            "1 2 3 4",
            "2 2 90",
            "99999 Feb",
            "-",
        ] {
            assert_eq!(read_birthday(text, &here), None, "{text}");
        }
    }

    #[test]
    fn a_birthday_is_read_back_as_it_is_shown() {
        for calendar in [calendar(NOW), american(NOW)] {
            for shown in [
                day(None, 12, 31),
                day(Some(1984), 2, 29),
                day(Some(2001), 5, 9),
            ] {
                let shown = shown.expect("a day");
                assert_eq!(
                    read_birthday(&birthday(&shown, &calendar), &calendar),
                    Some(shown)
                );
            }
        }
        let words = ContactDay::Words("around Easter".to_owned());
        assert_eq!(birthday(&words, &calendar(NOW)), "around Easter");
    }

    #[test]
    fn numbers_and_lists_are_easy_to_read() {
        let numbers = [0, 999, 1_000, 1_234_567].map(number);
        assert_eq!(numbers, ["0", "999", "1,000", "1,234,567"]);
        assert_eq!([people(1), people(1_200)], ["1 person", "1,200 people"]);
        let words = ["a", "b", "c"].map(str::to_owned);
        assert_eq!(
            [
                listed(&[]),
                listed(&words[..1]),
                listed(&words[..2]),
                listed(&words)
            ],
            ["", "a", "a and b", "a, b and c"]
        );
        assert_eq!(
            second_line(" ", "Example Ltd", "x@example.com"),
            "Example Ltd"
        );
        assert_eq!(second_line("", "", "x@example.com"), "x@example.com");
    }

    #[test]
    fn what_changed_elsewhere_is_said_field_by_field() {
        let here = calendar(NOW);
        let mut wanted = card("Mateo", "Ortiz", &["mateo@example.net"]);
        wanted.phones = vec![
            phone("1", ContactLabel::Mobile),
            phone("2", ContactLabel::Other),
        ];
        let mut now = card("Mateo", "Vega", &[]);
        now.phones = vec![
            phone("1", ContactLabel::Mobile),
            phone("3", ContactLabel::Other),
        ];
        now.birthday = day(None, 2, 2).expect("a day");
        let said = |field| changed_elsewhere(&[field], Some(&wanted), Some(&now), &here);
        for (field, text) in [
            (ContactField::Name, "the name is now Mateo Vega"),
            (ContactField::Phones, "the number is now 3"),
            (ContactField::Emails, "one email address is gone"),
            (ContactField::Birthday, "the birthday is now 2 February"),
            (ContactField::Company, "the company is gone"),
            (ContactField::Notes, "the note is another one"),
        ] {
            assert_eq!(
                said(field),
                format!("Changed somewhere else meanwhile: {text}.")
            );
        }
        let fields = [ContactField::Name, ContactField::Birthday];
        let text = "Changed somewhere else meanwhile: the name is now Mateo Vega and the birthday is now 2 February.";
        assert_eq!(
            changed_elsewhere(&fields, Some(&wanted), Some(&now), &here),
            text
        );
        assert_eq!(
            changed_elsewhere(&fields, None, None, &here),
            "Changed somewhere else meanwhile."
        );
    }

    #[test]
    fn a_postal_address_stands_in_one_line() {
        let address = ContactPostal {
            po_box: String::new(),
            extended: " ".to_owned(),
            street: "Main Street 1\nBack yard".to_owned(),
            city: "Springfield".to_owned(),
            region: String::new(),
            code: "12345".to_owned(),
            country: "Nowhere".to_owned(),
            label: ContactLabel::Home,
        };
        assert_eq!(
            postal(&address),
            "Main Street 1 Back yard, 12345 Springfield, Nowhere"
        );
    }
}
