//! From the address of a service to the places where an account's calendars or address books are (RFC 6764 6), and to
//! what the server does with invitations.

use my_mail_ical::Address;

use crate::answer::{Multi, Reply};
use crate::client::Dav;
use crate::error::{BadAnswer, DavError, Result};
use crate::href::Href;
use crate::http::Call;
use crate::service::Kind;
use crate::xml::{self, Space};

/// The most places of one account that are looked at, and the most addresses.
const MAX_PLACES: usize = 10;
const MAX_ADDRESSES: usize = 50;

/// Who tells the people of a meeting about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Invitations {
    /// The server, as soon as an event with people is saved, changed or deleted (RFC 6638).
    ByServer,
    /// Nobody but my-mail, by mail.
    ByMail,
    /// The server did not say it, or it sends and did not say which addresses are the user's. Whatever could invite
    /// somebody is refused ([`DavError::InvitationsUnknown`]) until [`Dav::homes`] was asked once more.
    Unknown,
    /// It was asked again and still doesn't say. The user decides
    /// ([`DavError::InvitationsUndecided`], [`Telling::Chosen`](crate::Telling::Chosen)).
    Undecided,
}

/// Where the calendars or address books of an account are. It is found anew at every start: servers move accounts.
#[derive(Clone)]
pub struct Homes {
    pub(crate) places: Vec<Href>,
    /// The user themself, where the server says it.
    pub(crate) principal: Option<Href>,
    /// The address given is one calendar or address book by itself, without a home.
    pub(crate) is_single: bool,
    pub(crate) invitations: Invitations,
    pub(crate) outbox: Option<Href>,
    pub(crate) inbox: Option<Href>,
    pub(crate) addresses: Vec<Address>,
    pub(crate) can_make_books: bool,
}

impl std::fmt::Debug for Homes {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Homes")
            .field("places", &self.places.len())
            .field("invitations", &self.invitations)
            .finish_non_exhaustive()
    }
}

/// What an account at this server can do. What it can't do isn't offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Abilities {
    /// Who sends invitations, changes, cancellations and answers.
    pub invitations: Invitations,
    /// Others can be asked when they are free ([`Dav::free_busy`]).
    pub free_busy: bool,
    /// Calendars or address books can be made. Whether the account may, the server says then.
    pub new_collections: bool,
}

impl Homes {
    /// What the account can do. What one calendar can do is said by itself.
    #[must_use]
    pub fn abilities(&self) -> Abilities {
        Abilities {
            invitations: self.invitations,
            free_busy: self.outbox.is_some() && !self.addresses.is_empty(),
            new_collections: !self.is_single && self.can_make_books,
        }
    }

    /// Whether the user is this one ([`Collection::owner`](crate::Collection::owner)); `None` where the server doesn't say who they are.
    #[must_use]
    pub fn is_me(&self, one: &Href) -> Option<bool> {
        self.principal.as_ref().map(|me| me == one)
    }

    /// The addresses the server knows the user by: only for these it sends.
    #[must_use]
    pub fn addresses(&self) -> &[Address] {
        &self.addresses
    }

    /// Whether this is one of the user's own [`addresses`](Homes::addresses).
    pub(crate) fn is_my_address(&self, address: &Address) -> bool {
        self.addresses.iter().any(|own| own.is_same(address))
    }
}

fn question(kind: Kind) -> String {
    let own = match kind {
        Kind::Calendars => {
            "<C:calendar-home-set/><C:schedule-outbox-URL/><C:schedule-inbox-URL/>\
             <C:calendar-user-address-set/>"
        }
        Kind::Contacts => "<A:addressbook-home-set/>",
    };
    xml::document(
        "D:propfind",
        &format!(
            "<D:prop><D:current-user-principal/><D:principal-URL/><D:resourcetype/>{own}</D:prop>"
        ),
    )
}

/// What is said about the user at one address.
#[derive(Default)]
struct Said {
    principal: Option<Href>,
    places: Vec<Href>,
    outbox: Option<Href>,
    inbox: Option<Href>,
    addresses: Vec<Address>,
    is_collection: bool,
}

impl Dav {
    /// The calendar the server puts invitations into (RFC 6638 9.2); `None` when it does not say, or does not do that.
    ///
    /// # Errors
    /// What can go wrong with any question.
    pub async fn invitations_calendar(&self, homes: &Homes) -> Result<Option<Href>> {
        let Some(inbox) = &homes.inbox else {
            return Ok(None);
        };
        let call = Call::new("PROPFIND", inbox.url())
            .depth("0")
            .xml(xml::document(
                "D:propfind",
                "<D:prop><C:schedule-default-calendar-URL/></D:prop>",
            ));
        let multi = self.listing(call).await?;
        let base = multi.base.as_ref().ok_or(BadAnswer::SomethingElse)?;
        let reply = multi
            .replies
            .iter()
            .find(|reply| reply.is_there())
            .ok_or(BadAnswer::Incomplete)?;
        reply
            .property(Space::CalDav, "schedule-default-calendar-URL")
            .and_then(|property| property.href())
            .map(|href| self.resolve(base, href))
            .transpose()
    }

    async fn who_am_i(&self, url: &url::Url) -> Result<(Said, Href)> {
        let call = Call::new("PROPFIND", url)
            .depth("0")
            .xml(question(self.kind()));
        let multi = self.listing(call).await?;
        let base = multi.base.clone().ok_or(BadAnswer::SomethingElse)?;
        let reply = multi
            .replies
            .iter()
            .find(|reply| reply.is_there())
            .ok_or(DavError::NotFound)?;
        self.said(&multi, reply).map(|said| (said, Href::new(base)))
    }

    fn said(&self, multi: &Multi, reply: &Reply) -> Result<Said> {
        let base = multi.base.as_ref().ok_or(BadAnswer::SomethingElse)?;
        let one = |space, name| {
            reply
                .property(space, name)
                .and_then(|property| property.href())
                .map(|href| self.resolve(base, href))
                .transpose()
        };
        let (space, name, own_type) = match self.kind() {
            Kind::Calendars => (Space::CalDav, "calendar-home-set", "calendar"),
            Kind::Contacts => (Space::CardDav, "addressbook-home-set", "addressbook"),
        };
        let mut places = Vec::new();
        if let Some(set) = reply.property(space, name) {
            for href in set.all(Space::Dav, "href").take(MAX_PLACES) {
                if !href.words().is_empty() {
                    let place = self.resolve(base, href.words())?;
                    if !places.contains(&place) {
                        places.push(place);
                    }
                }
            }
        }
        let addresses = reply
            .property(Space::CalDav, "calendar-user-address-set")
            .map(|set| {
                set.all(Space::Dav, "href")
                    .take(MAX_ADDRESSES)
                    .filter_map(|href| Address::parse(href.words()))
                    .collect()
            })
            .unwrap_or_default();
        Ok(Said {
            principal: match one(Space::Dav, "current-user-principal")? {
                Some(principal) => Some(principal),
                None => one(Space::Dav, "principal-URL")?,
            },
            places,
            // Without it nothing is lost but the question when others are free.
            outbox: one(Space::CalDav, "schedule-outbox-URL").unwrap_or_default(),
            inbox: one(Space::CalDav, "schedule-inbox-URL").unwrap_or_default(),
            addresses,
            is_collection: reply
                .property(Space::Dav, "resourcetype")
                .is_some_and(|kind| kind.has(space, own_type)),
        })
    }

    /// Signs in and finds where the calendars or address books are. The first call of every session.
    ///
    /// # Errors
    /// [`DavError::NoHome`] when the server names none; [`DavError::OtherHost`] when they are at a server nobody
    /// confirmed; and what can go wrong with any question.
    pub async fn homes(&self) -> Result<Homes> {
        let base = self.service().base_url();
        let (mut said, at) = match self.who_am_i(base).await {
            Ok(found) => found,
            // Not every server answers where its name leads.
            Err(
                DavError::NotFound
                | DavError::Forbidden(_)
                | DavError::Refused { .. }
                | DavError::Unsupported
                | DavError::BadAnswer(_),
            ) if base.path() != self.kind().well_known() => {
                let mut url = base.clone();
                url.set_query(None);
                url.set_path(self.kind().well_known());
                self.who_am_i(&url).await.map_err(|error| match error {
                    DavError::NotFound
                    | DavError::Refused { .. }
                    | DavError::Unsupported
                    | DavError::BadAnswer(BadAnswer::SomethingElse | BadAnswer::Malformed) => {
                        DavError::NoHome
                    }
                    other => other,
                })?
            }
            Err(error) => return Err(error),
        };
        let principal = said.principal.clone();
        if said.places.is_empty()
            && let Some(principal) = said.principal.clone()
        {
            let is_collection = said.is_collection;
            said = self.who_am_i(principal.url()).await?.0;
            said.is_collection = is_collection;
        } else if let Some(principal) = said.principal.clone()
            && self.kind() == Kind::Calendars
            && said.addresses.is_empty()
        {
            // The home was named elsewhere; who the user is stands at the principal.
            match self.who_am_i(principal.url()).await {
                Ok((more, _)) => {
                    said.addresses = more.addresses;
                    said.outbox = said.outbox.or(more.outbox);
                    said.inbox = said.inbox.or(more.inbox);
                }
                Err(
                    error
                    @ (DavError::Offline(_) | DavError::Busy { .. } | DavError::SignInRefused),
                ) => return Err(error),
                Err(_) => {}
            }
        }
        let is_single = said.places.is_empty();
        if is_single {
            if !said.is_collection {
                return Err(DavError::NoHome);
            }
            said.places.push(at);
        }
        let Some(place) = said.places.first() else {
            return Err(DavError::NoHome);
        };
        // A server that doesn't say what it can do could send invitations all the same.
        let abilities = match self.abilities(place).await {
            Ok(abilities) => Some(abilities),
            Err(
                error @ (DavError::Offline(_) | DavError::Busy { .. } | DavError::SignInRefused),
            ) => return Err(error),
            Err(_) => None,
        };
        let can = |word: &str| abilities.iter().flatten().any(|known| known == word);
        let mut own = said.places.clone();
        own.extend(said.principal.clone());
        own.push(Href::new(base.clone()));
        self.set_own_places(own);
        let invitations = match self.kind() {
            Kind::Contacts => Invitations::ByMail,
            Kind::Calendars if abilities.is_none() => Invitations::Unknown,
            Kind::Calendars if !can("calendar-auto-schedule") => Invitations::ByMail,
            Kind::Calendars if said.addresses.is_empty() => Invitations::Unknown,
            Kind::Calendars => Invitations::ByServer,
        };
        Ok(Homes {
            is_single,
            invitations: self.settled(invitations),
            can_make_books: match self.kind() {
                // Making one is part of the standard; `OPTIONS` need not say it.
                Kind::Calendars => true,
                Kind::Contacts => can("extended-mkcol") || can("addressbook"),
            },
            places: said.places,
            principal: said.principal.or(principal),
            outbox: said.outbox,
            inbox: said.inbox,
            addresses: said.addresses,
        })
    }
}
