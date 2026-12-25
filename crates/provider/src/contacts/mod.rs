//! The contacts of one account, whoever keeps them: Microsoft Graph, Google, or a `CardDAV` server.
//!
//! Above this nobody knows which it is. What is read comes as [`ContactNews`], what is written goes as a [`ContactCall`], and
//! both mean the same for all three:
//!
//! - **Nothing is written over.** A change names only the fields that are to be different and is made against what the user saw.
//!   When somebody else changed one of **the same** fields, nothing is written ([`ContactOutcome::ChangedElsewhere`]).
//! - **Nothing is made twice.** After an error whose kind is [`ErrorKind::OutcomeUnknown`](crate::ErrorKind::OutcomeUnknown),
//!   or after my-mail was closed in the middle, the same call is made again as [`Attempt::Again`] and finds out first.
//! - **Nothing is lost silently.** What a server cannot keep is refused with its field ([`ContactRefusal`]), and what my-mail
//!   does not show stays as it is.
//! - **The directory is searched and never copied**, and only when the user looks for somebody there.
//!
//! No picture is ever fetched by itself, and no address in a contact is looked at.

mod bringing;
mod dav;
mod error;
mod files;
mod google;
mod graph;
mod more;
mod saving;
mod words;

use my_mail_dav::Dav;
use my_mail_gmail::sign_in::scope::GrantedScopes;
use my_mail_google::ContactsClient;
use my_mail_graph::GraphClient;
use my_mail_model::{
    AccountKind, ContactAbilities, ContactCall, ContactCard, ContactEmail, ContactField,
    ContactLabel, ContactMore, ContactNews, ContactOutcome, ContactPlaceRecord, ContactSaved,
    ContactWish, ContactWork, DirectoryAnswer, DirectoryPerson, EmailAddress, GroupKey, Kept,
    RemoteId, Seen, Timestamp, stored,
};
use serde::{Serialize, de::DeserializeOwned};

pub use bringing::bring_contact;
pub use error::{ContactError, ContactRefusal};
pub use more::holds_more;
pub use saving::{ContactLoss, ContactReading, SavedContact, SavedContacts};

/// What contacts can do where they are, known without anybody to ask there.
pub mod abilities {
    use super::{AccountKind, ContactAbilities, GrantedScopes, dav, google, graph};

    /// At Microsoft, in an account of this kind.
    #[must_use]
    pub const fn at_microsoft(account: AccountKind) -> ContactAbilities {
        graph::abilities(account)
    }

    /// At Google, with what was granted; `None` when that has no contacts.
    #[must_use]
    pub fn at_google(granted: &GrantedScopes, in_organisation: bool) -> Option<ContactAbilities> {
        let can = my_mail_google::ContactAbilities::of(granted)?;
        Some(google::abilities(can, in_organisation))
    }

    /// At a `CardDAV` server.
    #[must_use]
    pub const fn at_server() -> ContactAbilities {
        dav::ABILITIES
    }
}

/// The contacts of one account. Cheap to clone. `M` gives Microsoft's tokens and `G` Google's.
#[derive(Debug)]
pub enum Contacts<M, G> {
    /// Microsoft 365 and Outlook.com.
    Microsoft(graph::Microsoft<M>),
    /// Google.
    Google(google::Google<G>),
    /// Any other server.
    Dav(dav::CardDav),
}

impl<M, G> Clone for Contacts<M, G> {
    fn clone(&self) -> Self {
        match self {
            Self::Microsoft(client) => Self::Microsoft(client.clone()),
            Self::Google(client) => Self::Google(client.clone()),
            Self::Dav(client) => Self::Dav(client.clone()),
        }
    }
}

/// Where a round ended: opaque text, stored with what the round brought. `Debug` does not show it.
#[derive(Clone, PartialEq, Eq)]
pub struct Cursor(String);

const CURSOR: &str = "contact cursor";
/// The form of cursors and of what a card is kept as.
const FORM: u32 = 1;

impl Cursor {
    /// One that was stored. A text that is none only means that the next round begins anew.
    #[must_use]
    pub const fn from_stored(text: String) -> Self {
        Self(text)
    }

    /// As it is stored.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn write<T: Serialize>(what: &T) -> Result<Self, ContactError> {
        let text = stored::write(CURSOR, FORM, what);
        text.map(Self)
            .map_err(|_| ContactRefusal::Invalid("a cursor that cannot be stored").into())
    }

    fn read<T: DeserializeOwned>(&self) -> Option<T> {
        stored::read(CURSOR, FORM, &self.0).ok()
    }
}

impl std::fmt::Debug for Cursor {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Cursor({} bytes)", self.0.len())
    }
}

/// What a round of changes brought.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactRound {
    /// What is new, in the order it is stored.
    pub news: Vec<ContactNews>,
    /// Where the next one begins. It is stored together with the news, never before them.
    pub cursor: Cursor,
    /// This is a reading from the start, or a part of one: once it is through (no [`Self::has_more`]), every contact and every
    /// group that is stored and was named in none of its rounds is gone, **unless** any of them had something
    /// [`Self::unnamed`]. An [`ContactNews::Unreadable`] names what it is about.
    pub is_full: bool,
    /// Such a reading begins with this round: what an earlier one named that was never through counts for nothing.
    pub begins: bool,
    /// So many entries did not say whom they are about.
    pub unnamed: usize,
    /// There is more now: ask again at once, with the cursor.
    pub has_more: bool,
    /// These did not come for so long that the user should hear of it: what is stored of them is old, or nothing is.
    pub stuck: Vec<RemoteId>,
}

/// The address books of an account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaceList {
    /// Those there are.
    pub places: Vec<ContactPlaceRecord>,
    /// So many more are there and could not be read. Unless this is zero, one that is missing is not known to be gone.
    pub unreadable: usize,
}

/// Whether a call was made before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Attempt {
    /// It never was.
    First,
    /// It was, and may have arrived: it ended in an error, or my-mail did not live to see its end.
    Again {
        /// When it was made last. Google shows a new contact only after some minutes, so that until then nobody can say that it
        /// was not made.
        last: Timestamp,
    },
}

impl<M, G> Contacts<M, G> {
    /// Those of a Microsoft account of this kind.
    #[must_use]
    pub const fn microsoft(client: GraphClient<M>, account: AccountKind) -> Self {
        Self::Microsoft(graph::Microsoft::new(client, account))
    }

    /// Those of a Google account that granted this; `None` when contacts are not among it. `in_organisation`: it belongs to one,
    /// which has a directory.
    #[must_use]
    pub fn google(
        client: ContactsClient<G>,
        granted: &GrantedScopes,
        in_organisation: bool,
    ) -> Option<Self> {
        let can = my_mail_google::ContactAbilities::of(granted)?;
        Some(Self::Google(google::Google::new(
            client,
            can,
            in_organisation,
        )))
    }

    /// Those at a server.
    #[must_use]
    pub fn dav(client: Dav) -> Self {
        Self::Dav(dav::CardDav::new(client))
    }

    /// What can be done with them.
    #[must_use]
    pub const fn abilities(&self) -> ContactAbilities {
        match self {
            Self::Microsoft(client) => client.abilities(),
            Self::Google(client) => client.abilities(),
            Self::Dav(_) => dav::ABILITIES,
        }
    }
}

impl<M, G> Contacts<M, G>
where
    M: my_mail_graph::AccessTokens,
    G: my_mail_gmail::AccessTokens,
{
    /// Every address book. `known` are those stored: a server that leaves one out of its list is asked for it by name.
    ///
    /// # Errors
    ///
    /// Any [`ContactError`].
    pub async fn places(&self, known: &[RemoteId]) -> Result<PlaceList, ContactError> {
        match self {
            Self::Microsoft(client) => client.places().await,
            Self::Google(_) => Ok(google::places()),
            Self::Dav(client) => client.places(known).await,
        }
    }

    /// What changed in an address book since `cursor`; everything when there is none, when it is another provider's, and when
    /// the server knows it no more.
    ///
    /// # Errors
    ///
    /// Any [`ContactError`]; the cursor stays good. [`ErrorKind::NotFound`](crate::ErrorKind::NotFound): the address book is
    /// gone, which [`Self::places`] confirms.
    pub async fn round(
        &self,
        place: &RemoteId,
        cursor: Option<&Cursor>,
    ) -> Result<ContactRound, ContactError> {
        match self {
            Self::Microsoft(client) => client.round(place, cursor).await,
            Self::Google(client) => client.round(cursor).await,
            Self::Dav(client) => client.round(place, cursor).await,
        }
    }

    /// One contact, or one group of those that are cards, read by itself: whole, where a list gives long ones in part
    /// ([`ContactRecord::in_part`](my_mail_model::ContactRecord::in_part)). [`ContactNews::Removed`] when it is not there.
    ///
    /// # Errors
    ///
    /// Any [`ContactError`].
    pub async fn contact(
        &self,
        place: &RemoteId,
        id: &RemoteId,
    ) -> Result<ContactNews, ContactError> {
        match self {
            Self::Microsoft(client) => client.contact(place, id).await,
            Self::Google(client) => client.contact(id).await,
            Self::Dav(client) => client.contact(place, id).await,
        }
    }

    /// Makes a call. `from` is what was kept of the contact as the user saw it, for the works that
    /// [name one](ContactWork::seen), or a [`Seen`] when changes of their own were done since; there is none for the others.
    ///
    /// # Errors
    ///
    /// Any [`ContactError`]. After every one that is no [`ContactRefusal`] the same call may be made again, as
    /// [`Attempt::Again`]: a work with several people may be done for some of them, and goes on.
    pub async fn write(
        &self,
        call: &ContactCall,
        from: Option<&Kept>,
        attempt: Attempt,
    ) -> Result<ContactOutcome, ContactError> {
        check(&call.work)?;
        if call.work.seen().is_some() != from.is_some() {
            return Err(ContactRefusal::Kept.into());
        }
        let seen: Option<Seen<ContactField>> = from
            .map(Seen::read)
            .transpose()
            .map_err(|_| ContactRefusal::Kept)?;
        let seen = seen.as_ref();
        if let Some(seen) = seen
            && let Some(outcome) = self.ask_about_unseen(call, &seen.unseen).await?
        {
            return Ok(outcome);
        }
        match self {
            Self::Microsoft(client) => client.write(call, seen, attempt).await,
            Self::Google(client) => client.write(call, seen, attempt).await,
            Self::Dav(client) => client.write(call, seen).await,
        }
    }

    /// Whether the call would write over, or delete, something the user never saw: then they are asked, and nothing is written.
    async fn ask_about_unseen(
        &self,
        call: &ContactCall,
        unseen: &[ContactField],
    ) -> Result<Option<ContactOutcome>, ContactError> {
        let (id, wish) = match &call.work {
            ContactWork::Change { id, wish } => (id, Some(wish)),
            ContactWork::Delete { id } => (id, None),
            _ => return Ok(None),
        };
        let touches = |field: &ContactField| {
            unseen.contains(field) && wish.is_none_or(|wish| wish.fields().contains(field))
        };
        if !ContactField::ALL.iter().any(touches) {
            return Ok(None);
        }
        let ContactNews::Contact(now) = self.contact(&call.place, id).await? else {
            // It is gone, and the call says so itself.
            return Ok(None);
        };
        let left = wish.map(|wish| wish.beyond(&now.contact.card).fields());
        let fields = ContactField::ALL.into_iter().filter(touches);
        let fields: Vec<_> = fields
            .filter(|field| left.as_ref().is_none_or(|left| left.contains(field)))
            .collect();
        if fields.is_empty() {
            return Ok(None);
        }
        Ok(Some(ContactOutcome::ChangedElsewhere {
            news: vec![ContactNews::Contact(now)],
            fields,
        }))
    }

    /// Looks for people of the organisation whose name or address begins with `words`. It is called when the user looks for
    /// somebody there, never by itself.
    ///
    /// # Errors
    ///
    /// Any [`ContactError`]; [`ErrorKind::PermissionMissing`](crate::ErrorKind::PermissionMissing) when the user has to be asked
    /// for the directory's permission first.
    pub async fn search_directory(&self, words: &str) -> Result<DirectoryAnswer, ContactError> {
        if !self.abilities().directory {
            return Err(ContactRefusal::NoSuchThing("directory").into());
        }
        let words = words.trim();
        if words.is_empty() {
            return Err(ContactRefusal::Invalid("a search for nothing").into());
        }
        match self {
            Self::Microsoft(client) => client.search_directory(words).await,
            Self::Google(client) => client.search_directory(words).await,
            Self::Dav(_) => Err(ContactRefusal::NoSuchThing("directory").into()),
        }
    }
}

/// What makes no sense anywhere.
fn check(work: &ContactWork) -> Result<(), ContactRefusal> {
    let is_named = |name: &str| !words::line(name).is_empty();
    let is_group = |group: &GroupKey| match group {
        GroupKey::Item(_) => true,
        GroupKey::Name(name) => is_named(name),
    };
    let is_sound = match work {
        ContactWork::Create { card, .. } if card.is_nobody() => return Err(ContactRefusal::Nobody),
        ContactWork::Create { groups, .. } => groups.iter().all(is_group),
        ContactWork::Change { wish, .. } if wish.is_empty() => {
            return Err(ContactRefusal::Invalid("a change that changes nothing"));
        }
        ContactWork::CreateGroup { name, .. } => is_named(name),
        ContactWork::RenameGroup { group, to, .. } => is_group(group) && is_named(to),
        ContactWork::DeleteGroup { group, .. } | ContactWork::ChangeMembers { group, .. } => {
            is_group(group)
        }
        ContactWork::Change { .. } | ContactWork::Delete { .. } | ContactWork::Favourite { .. } => {
            true
        }
    };
    if is_sound {
        Ok(())
    } else {
        Err(ContactRefusal::Invalid("a group without a name"))
    }
}

/// How often a change begins again because somebody changed something else meanwhile.
const LOOKS: usize = 3;

/// What a change comes to that is made from `seen`, of which `in_part` was not read whole.
fn check_change(
    seen: &ContactCard,
    in_part: &[ContactField],
    wish: &ContactWish,
) -> Result<(), ContactRefusal> {
    let fields = wish.fields();
    if let Some(field) = fields.iter().find(|field| in_part.contains(field)) {
        return Err(ContactRefusal::NotReadWhole(*field));
    }
    let after = seen.with(wish);
    if after.is_nobody() && !seen.is_nobody() {
        return Err(ContactRefusal::Nobody);
    }
    Ok(())
}

/// What is in the way of a change: nothing when only other fields are different, and the change can go on from `now`.
fn in_the_way(
    wish: &ContactWish,
    seen: &ContactCard,
    now: &ContactCard,
    in_part: &[ContactField],
) -> Vec<ContactField> {
    let mut fields = wish.in_the_way(seen, now);
    // What is not read whole now was written over by somebody.
    fields.extend(
        wish.fields()
            .into_iter()
            .filter(|field| in_part.contains(field)),
    );
    fields.sort_unstable();
    fields.dedup();
    fields
}

/// Which of the fields the user wrote can be taken from the contact as it was `now` after it. `one` are fields the server keeps as one
/// entry: when another of them is different there too, somebody else wrote in it.
fn told_apart<'a>(
    own: &'a [ContactField],
    one: &'a [ContactField],
    before: &ContactCard,
    now: &ContactCard,
) -> impl Iterator<Item = ContactField> + 'a {
    let different = before.differences(now);
    let is_mixed = one
        .iter()
        .any(|field| different.contains(field) && !own.contains(field));
    let own = own.iter().copied();
    own.filter(move |field| !(is_mixed && one.contains(field)))
}

/// Whether these fields say what they were to say.
fn is_as_wished(now: &ContactCard, goal: &ContactCard, wish: &ContactWish) -> bool {
    let fields = wish.fields();
    let different = now.differences(goal);
    !different.iter().any(|field| fields.contains(field)) && !is_still_said(now, wish)
}

/// Whether something that was cleared says something all the same: another one that was behind it.
fn is_still_said(now: &ContactCard, wish: &ContactWish) -> bool {
    let nothing = ContactCard::default();
    let cleared = nothing.with(wish);
    let empty = ContactWish::all_of(&cleared).fields();
    let said = now.differences(&nothing);
    let mut fields = wish.fields().into_iter();
    fields.any(|field| !empty.contains(&field) && said.contains(&field))
}

/// Something said a second time, unless it says nothing.
fn more(field: ContactField, text: &str) -> Option<ContactMore> {
    let text = words::clean(text);
    (!text.is_empty()).then_some(ContactMore { field, text })
}

/// Whether a group is called `name`. How many spaces are between the words is not seen by anybody.
fn is_called(group: &str, name: &str) -> bool {
    words::line(group) == words::line(name)
}

const fn done(news: Vec<ContactNews>, is_as_wished: bool) -> ContactOutcome {
    ContactOutcome::Done(ContactSaved {
        news,
        is_as_wished,
        missing: Vec::new(),
    })
}

/// Reads what a round brought, thousands of contacts at times, where nobody waits for the thread.
async fn aside<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, ContactError> {
    let done = tokio::task::spawn_blocking(work).await;
    // Only when the program ends meanwhile.
    done.map_err(|_| ContactRefusal::Invalid("a reading that was given up").into())
}

/// Addresses in the directory as a contact has them.
fn directory_emails(addresses: &[EmailAddress], label: &ContactLabel) -> Vec<ContactEmail> {
    let emails = addresses.iter().map(|address| ContactEmail {
        address: address.as_str().to_owned(),
        label: label.clone(),
        is_preferred: false,
    });
    emails.collect()
}

/// Somebody in the directory.
fn found(name: String, card: ContactCard) -> DirectoryPerson {
    let name = if name.is_empty() {
        card.shown_name()
    } else {
        name
    };
    DirectoryPerson { name, card }
}

fn remote_id(id: &str) -> Option<RemoteId> {
    id.parse().ok()
}
