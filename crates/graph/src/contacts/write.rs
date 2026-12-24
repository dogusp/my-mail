//! Creating, changing and deleting contacts, so that none is made twice and nobody's change is written over
//! unseen.
//!
//! <https://learn.microsoft.com/graph/api/user-post-contacts>, `contact-update`, `contact-delete`,
//! `singlevaluelegacyextendedproperty-get` (read 2026-12-23).
//!
//! - **Never twice.** A new contact carries the name the app chose ([`TransactionId`]) in a named property that
//!   Outlook does not show. When the answer is lost, it is looked for by that.
//! - **Only what the user changed is sent.** Fields they left alone, those my-mail does not know and the picture
//!   stay as they are at the server. So a change made elsewhere is in the way only when it is about the same
//!   field. Microsoft documents no `If-Match` for contacts; a contact is read right before it is written, and the
//!   change leaves within [`CHECK_HOLDS`](crate::CHECK_HOLDS) of that or not at all.
//! - **The name shown** is always sent along: "later updates to other properties may cause an automatically
//!   generated value to overwrite the displayName value you have specified. To preserve a pre-existing value,
//!   always include it."
//! - **Deleting** has no way back at Graph: "Undo" is waiting before it is asked for.

use serde_json::{Map, Value, json};

use super::card::{ContactCard, ContactField};
use super::folders::ContactPlace;
use super::record::{ContactId, ContactRecord, parse_contact, select};
use crate::calendars::TransactionId;
use crate::client::{Call, GraphClient, IMMUTABLE_IDS, Repeat, unexpected};
use crate::drafts::in_doubt;
use crate::error::GraphError;
use crate::text;
use crate::tokens::AccessTokens;

/// The named property a new contact's name is kept in: a string in my-mail's own property set.
const NAME_PROPERTY: &str =
    "String {eb844b37-5fbd-4be0-bef1-afb9789eebe5} Name my-mail-contact-key";
/// How often a contact is looked at again when a change could not leave in time.
const LOOKS: u32 = 3;

/// What became of a change to a contact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContactOutcome {
    /// Done; the contact as it is now.
    Changed(Box<ContactRecord>),
    /// Not done: these fields were changed elsewhere, to something else, since the contact was read.
    ChangedElsewhere {
        /// The contact as it is now. "Keep mine" is asking again with this one as the known contact.
        now: Box<ContactRecord>,
        /// The fields in question.
        fields: Vec<ContactField>,
    },
    /// Not done: the contact is not there any more.
    Gone,
}

impl<T: AccessTokens> GraphClient<T> {
    /// Creates a contact in a folder.
    ///
    /// `name` is stored before this is called, and stays that contact's until it is known to be there.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]: [`GraphError::InvalidInput`] for a contact without a name, a company and an address of
    /// any kind, or with more than Outlook keeps ([`ContactLimits`](super::ContactLimits)), and nothing was sent;
    /// [`GraphError::OutcomeUnknown`] when nobody knows whether it was created: ask
    /// [`GraphClient::settle_new_contact`], and create it again only when that finds nothing.
    pub async fn create_contact(
        &self,
        place: &ContactPlace,
        card: &ContactCard,
        name: &TransactionId,
    ) -> Result<ContactRecord, GraphError> {
        let empty = ContactCard::default();
        let said = card.differences(&empty);
        let names = [
            ContactField::DisplayName,
            ContactField::GivenName,
            ContactField::Surname,
            ContactField::NickName,
            ContactField::Company,
            ContactField::Emails,
            ContactField::BusinessPhones,
            ContactField::HomePhones,
            ContactField::MobilePhone,
        ];
        if !said.iter().any(|field| names.contains(field)) {
            return Err(GraphError::InvalidInput(
                "a contact needs a name or an address",
            ));
        }
        card.check(&said, &empty)?;
        let mut body = written(card, &said);
        body.insert(
            "singleValueExtendedProperties".to_owned(),
            json!([{ "id": NAME_PROPERTY, "value": name.as_str() }]),
        );
        let call = Call::post(self.contacts_url(place, &[]), Repeat::Never)
            .prefer(IMMUTABLE_IDS)
            .json(&Value::Object(body));
        self.answer(&call, parse_contact).await
    }

    /// The contact that was created under `name`, if there is one: after an answer that was lost.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`].
    pub async fn settle_new_contact(
        &self,
        place: &ContactPlace,
        name: &TransactionId,
    ) -> Result<Option<ContactRecord>, GraphError> {
        let mut url = self.contacts_url(place, &[]);
        let filter = format!(
            "singleValueExtendedProperties/Any(ep: ep/id eq '{NAME_PROPERTY}' and ep/value eq '{}')",
            name.as_str().replace('\'', "''")
        );
        url.query_pairs_mut()
            .append_pair("$select", &select())
            .append_pair("$filter", &filter);
        let ask = |url| Call::get(url).prefer(IMMUTABLE_IDS);
        let (contacts, _) = self.first_items(url, 1, ask).await?;
        contacts
            .first()
            .map(|contact| parse_contact(contact).map_err(|problem| unexpected(200, problem)))
            .transpose()
    }

    /// Changes a contact from what the user saw (`known`) to what they want (`wanted`).
    ///
    /// - Only fields that differ are sent.
    /// - The groups are joined and left one by one: a group somebody else put the contact in meanwhile stays.
    /// - When the parts of the name change and the name shown was made of them, it changes with them.
    ///
    /// Asked for again after an outcome that is not known, it does no harm: what is as wanted already is no
    /// conflict.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]: [`GraphError::InvalidInput`] for more than Outlook keeps, for a field that is not known
    /// whole ([`ContactRecord::in_part`]), or when nothing is left of the contact; [`GraphError::CheckAgain`] when the change could not
    /// leave in time after the look, several times; a throttled change
    /// ([`ErrorKind::Throttled`](crate::ErrorKind::Throttled)) was not made; [`GraphError::OutcomeUnknown`] when
    /// nobody knows whether it was done.
    pub async fn change_contact(
        &self,
        place: &ContactPlace,
        known: &ContactRecord,
        wanted: &ContactCard,
    ) -> Result<ContactOutcome, GraphError> {
        let wanted = with_its_name(&known.card, wanted);
        let fields = wanted.differences(&known.card);
        if fields.is_empty() {
            return Ok(ContactOutcome::Changed(Box::new(known.clone())));
        }
        wanted.check(&fields, &known.card)?;
        for look in 1.. {
            let Some(now) = self.contact(place, &known.id).await? else {
                return Ok(ContactOutcome::Gone);
            };
            // The name shown is always written along.
            let mut written_fields = fields.iter().chain([&ContactField::DisplayName]);
            if written_fields
                .any(|field| known.in_part.contains(field) || now.in_part.contains(field))
            {
                return Err(GraphError::InvalidInput(
                    "this field holds more than is known here",
                ));
            }
            let in_the_way = conflicts(&known.card, &now.card, &wanted, &fields);
            if !in_the_way.is_empty() {
                return Ok(ContactOutcome::ChangedElsewhere {
                    now: Box::new(now),
                    fields: in_the_way,
                });
            }
            let mut goal = wanted.clone();
            goal.groups = regrouped(&known.card.groups, &now.card.groups, &wanted.groups);
            let mut body = written(&goal, &fields);
            if let Some(groups) = body.get_mut(ContactField::Groups.graph_name()) {
                *groups = as_written(&goal.groups, &now.groups_as_written);
            }
            if !fields.contains(&ContactField::DisplayName) && !now.card.display_name.is_empty() {
                let shown = now.card.value(ContactField::DisplayName);
                body.insert(ContactField::DisplayName.graph_name().to_owned(), shown);
            }
            let call = Call::patch(
                self.contacts_url(place, &[known.id.as_str()]),
                Repeat::Checked,
            )
            .prefer(IMMUTABLE_IDS)
            .json(&Value::Object(body));
            match self.answer(&call, parse_contact).await {
                Ok(record) => return Ok(ContactOutcome::Changed(Box::new(record))),
                Err(GraphError::CheckAgain) if look < LOOKS => {}
                Err(error) if error.is_missing_item() => return Ok(ContactOutcome::Gone),
                Err(error) => return Err(in_doubt(error)),
            }
        }
        unreachable!("the last look ends it")
    }

    /// Deletes a contact, with its picture and everything else. One that is gone already is a success.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found".
    pub async fn delete_contact(
        &self,
        place: &ContactPlace,
        id: &ContactId,
    ) -> Result<(), GraphError> {
        let url = self.contacts_url(place, &[id.as_str()]);
        self.gone(&Call::delete(url).prefer(IMMUTABLE_IDS)).await
    }
}

/// The names of groups, those that were there as they were written.
fn as_written(groups: &[String], before: &[String]) -> Value {
    let name = |group: &String| {
        let mut before = before.iter();
        let written = before.find(|written| text::one_line(written, usize::MAX / 8) == *group);
        written.unwrap_or(group).clone()
    };
    groups.iter().map(name).collect()
}

/// These fields as Graph takes them.
fn written(card: &ContactCard, fields: &[ContactField]) -> Map<String, Value> {
    let fields = fields.iter();
    fields
        .map(|field| (field.graph_name().to_owned(), card.value(*field)))
        .collect()
}

/// `wanted`, with the name shown following its parts where it did before.
fn with_its_name(known: &ContactCard, wanted: &ContactCard) -> ContactCard {
    let mut wanted = wanted.clone();
    let follows = known.display_name == known.name_of_parts()
        && wanted.display_name == known.display_name
        && !wanted.name_of_parts().is_empty();
    if follows {
        wanted.display_name = wanted.name_of_parts();
    }
    wanted
}

/// The fields somebody else changed to something that is not wanted.
fn conflicts(
    known: &ContactCard,
    now: &ContactCard,
    wanted: &ContactCard,
    fields: &[ContactField],
) -> Vec<ContactField> {
    let fields = fields.iter().copied();
    fields
        .filter(|field| *field != ContactField::Groups)
        .filter(|field| {
            let is = now.value(*field);
            is != known.value(*field) && is != wanted.value(*field)
        })
        .collect()
}

/// The groups of now with those joined that the user joined, and without those they left. Outlook does not tell
/// "Board" from "board".
fn regrouped(known: &[String], now: &[String], wanted: &[String]) -> Vec<String> {
    let has = |groups: &[String], group: &str| {
        let group = group.to_lowercase();
        groups.iter().any(|other| other.to_lowercase() == group)
    };
    let mut groups: Vec<String> = now
        .iter()
        .filter(|group| !has(known, group) || has(wanted, group))
        .cloned()
        .collect();
    // Written in another way, "Board" for "board", by the user: they are to see what they wrote.
    for group in &mut groups {
        let is_same = |other: &&String| other.to_lowercase() == group.to_lowercase();
        if let Some(wanted) = wanted.iter().find(is_same)
            && known.contains(group)
            && !known.contains(wanted)
        {
            group.clone_from(wanted);
        }
    }
    for group in wanted {
        if !has(known, group) && !has(&groups, group) {
            groups.push(group.clone());
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    fn groups(names: &str) -> Vec<String> {
        names.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn groups_are_joined_and_left_whatever_happened_meanwhile() {
        for (known, now, wanted, after) in [
            ("a b", "a b", "a c", "a c"),
            ("a b", "a b d", "a", "a d"),
            ("a", "", "a c", "c"),
            ("a", "A x", "", "x"),
            ("", "C", "c", "C"),
            ("a", "a", "a", "a"),
            // The user wrote it anew; somebody else did.
            ("a b", "a b", "A b", "A b"),
            ("a", "A", "a c", "A c"),
        ] {
            let result = regrouped(&groups(known), &groups(now), &groups(wanted));
            assert_eq!(result, groups(after), "{known} | {now} | {wanted}");
        }
    }

    #[test]
    fn a_group_that_stays_is_written_as_it_was() {
        let before = ["Board  A".to_owned(), "x\ty".to_owned()];
        let names = ["Board A", "x y", "New"].map(str::to_owned);
        assert_eq!(
            as_written(&names, &before),
            json!(["Board  A", "x\ty", "New"])
        );
        assert_eq!(as_written(&[], &before), json!([]));
    }

    #[test]
    fn the_name_shown_follows_its_parts_only_where_it_did() {
        let card = |shown: &str, given: &str| ContactCard {
            display_name: shown.to_owned(),
            given_name: given.to_owned(),
            surname: "Fischer".to_owned(),
            ..ContactCard::default()
        };
        let shown = |known, wanted| with_its_name(&known, &wanted).display_name;
        assert_eq!(
            shown(card("Lena Fischer", "Lena"), card("Lena Fischer", "Leni")),
            "Leni Fischer"
        );
        assert_eq!(shown(card("Boss", "Lena"), card("Boss", "Leni")), "Boss");
        assert_eq!(
            shown(card("Lena Fischer", "Lena"), card("Boss", "Leni")),
            "Boss"
        );
        let mut nameless = card("Lena Fischer", "");
        nameless.surname = String::new();
        assert_eq!(
            shown(card("Lena Fischer", "Lena"), nameless),
            "Lena Fischer"
        );
    }

    #[test]
    fn the_same_change_made_elsewhere_is_no_conflict() {
        let card = |phone: &str, job: &str| ContactCard {
            mobile_phone: phone.to_owned(),
            job_title: job.to_owned(),
            ..ContactCard::default()
        };
        let fields = [ContactField::MobilePhone];
        let of = |now: ContactCard| conflicts(&card("1", "a"), &now, &card("2", "a"), &fields);
        assert_eq!(of(card("1", "b")), []);
        assert_eq!(of(card("2", "b")), []);
        assert_eq!(of(card("3", "a")), fields);
    }
}
