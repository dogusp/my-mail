//! "Find duplicates…" (DESIGN §3.38): two contacts of one account side by side, and whether they are the same person. Plain Rust, tested
//! without Qt.

use my_mail_core::contacts::{
    ContactCard, ContactDay, ContactsCommand, ContactsEvent, Deed, SameBy, Twin,
};
use my_mail_core::initials;

use super::contacts_doing::Does;
use super::contacts_text::{self as words, job_line, listed, number};
use super::mail_data::MailData;
use super::when::Calendar;

/// One of the two.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Side {
    pub(crate) initials: String,
    pub(crate) name: String,
    pub(crate) place: String,
    pub(crate) lines: Vec<String>,
}

/// What the dialog shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) title: &'static str,
    pub(crate) count_text: String,
    pub(crate) left: Side,
    pub(crate) right: Side,
    pub(crate) together_text: String,
    pub(crate) loss_text: String,
}

/// The dialog.
#[derive(Debug, Default)]
pub(crate) struct TwinsView {
    data: MailData,
    is_asked: bool,
    /// Those not decided yet; the first one shows.
    pairs: Vec<Twin>,
    decided: usize,
    effects: Vec<Does>,
}

impl TwinsView {
    pub(crate) fn take_effects(&mut self) -> Vec<Does> {
        std::mem::take(&mut self.effects)
    }

    pub(crate) fn set_data(&mut self, data: &MailData) {
        self.data.clone_from(data);
    }

    pub(crate) fn open(&mut self) {
        self.is_asked = true;
        self.pairs.clear();
        self.decided = 0;
        self.effects.push(Does::Send(ContactsCommand::Twins));
    }

    pub(crate) fn apply(&mut self, event: &ContactsEvent) {
        let ContactsEvent::Twins(pairs) = event else {
            return;
        };
        if !std::mem::take(&mut self.is_asked) {
            return;
        }
        self.pairs.clone_from(pairs);
        // The dialog opens when there is something to decide.
        self.effects.push(if pairs.is_empty() {
            Does::NoTwins
        } else {
            Does::ShowTwins
        });
    }

    pub(crate) fn face(&self, calendar: &Calendar) -> Face {
        let title = "Are these the same person?";
        let Some(pair) = self.pairs.first() else {
            return Face {
                title,
                ..Face::default()
            };
        };
        let all = u32::try_from(self.decided + self.pairs.len()).unwrap_or(u32::MAX);
        let at = u32::try_from(self.decided + 1).unwrap_or(u32::MAX);
        let same = match pair.same {
            SameBy::Address => "the same address",
            SameBy::Number => "the same number",
        };
        let place = format!("{} · Contacts", self.data.name(pair.account));
        let is_all_kept = pair.lost.is_empty() && pair.holds_more == Some(false);
        let mut losses = Vec::new();
        if !pair.lost.is_empty() {
            let fields: Vec<String> = pair
                .lost
                .iter()
                .map(|field| format!("the {}", words::field(*field)))
                .collect();
            losses.push(format!(
                "There is no room for everything. The card that goes takes with it: {}.",
                listed(&fields)
            ));
        }
        if pair.holds_more != Some(false) {
            losses.push("Some details that my-mail can't show are only on the card that goes. They are deleted with it.".to_owned());
        }
        Face {
            title,
            count_text: format!(
                "{} of {} · {same}, and names that match",
                number(at),
                number(all)
            ),
            left: side(&pair.one.1, &place, calendar),
            right: side(&pair.other.1, &place, calendar),
            together_text: format!(
                "Together: {}.{}",
                together(&pair.together),
                if is_all_kept {
                    " Nothing is dropped."
                } else {
                    ""
                }
            ),
            loss_text: losses.join(" "),
        }
    }

    // ----- What the user does -----

    fn next(&mut self) {
        self.decided += 1;
        if self.pairs.is_empty() {
            self.effects.push(Does::Finished);
        }
    }

    pub(crate) fn join(&mut self) {
        if self.pairs.is_empty() {
            return;
        }
        let pair = self.pairs.remove(0);
        let (one, other) = (pair.one.0, pair.other.0);
        self.effects
            .push(Does::Send(ContactsCommand::Do(Deed::Join { one, other })));
        // Neither is what the other pairs show of them any more.
        self.pairs.retain(|pair| {
            ![pair.one.0, pair.other.0]
                .iter()
                .any(|contact| [one, other].contains(contact))
        });
        self.next();
    }

    pub(crate) fn keep_apart(&mut self) {
        if self.pairs.is_empty() {
            return;
        }
        let pair = self.pairs.remove(0);
        self.effects
            .push(Does::Send(ContactsCommand::Do(Deed::KeepApart(
                pair.one.0,
                pair.other.0,
            ))));
        self.next();
    }

    /// Not now: they are offered again the next time.
    pub(crate) fn later(&mut self) {
        self.pairs.clear();
        self.effects.push(Does::Finished);
    }
}

fn side(card: &ContactCard, place: &str, calendar: &Calendar) -> Side {
    let mut lines: Vec<String> = Vec::new();
    lines.push(job_line(&card.job_title, &card.company));
    lines.extend(card.emails.iter().map(|one| one.address.clone()));
    lines.extend(card.phones.iter().map(|one| one.number.clone()));
    lines.extend(card.addresses.iter().map(words::postal));
    if card.birthday != ContactDay::Unsaid {
        lines.push(format!(
            "Birthday {}",
            words::birthday(&card.birthday, calendar)
        ));
    }
    lines.retain(|line| !line.is_empty());
    let address = card.emails.first().map_or("", |one| &one.address);
    let name = card.name.full();
    Side {
        initials: initials(&name, address),
        name: if name.is_empty() {
            address.to_owned()
        } else {
            name
        },
        place: place.to_owned(),
        lines,
    }
}

/// "Sam Lee, one address, two numbers, the birthday".
fn together(card: &ContactCard) -> String {
    let some = |count: usize, one: &str, more: &str| match count {
        0 => None,
        1 => Some(format!("one {one}")),
        2 => Some(format!("two {more}")),
        3 => Some(format!("three {more}")),
        count => Some(format!("{count} {more}")),
    };
    let name = card.name.full();
    let the = |is: bool, what: &str| is.then(|| format!("the {what}"));
    let parts = [
        (!name.is_empty()).then_some(name),
        some(card.emails.len(), "address", "addresses"),
        some(card.phones.len(), "number", "numbers"),
        some(card.addresses.len(), "postal address", "postal addresses"),
        the(card.birthday != ContactDay::Unsaid, "birthday"),
        the(!card.notes.is_empty(), "note"),
    ];
    parts.into_iter().flatten().collect::<Vec<_>>().join(", ")
}
