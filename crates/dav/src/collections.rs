//! The calendars and address books of an account: what they are called, what the user may do in them, and making,
//! renaming and deleting them.

use std::fmt::Write as _;

use my_mail_net::ServerText;

use crate::answer::{Multi, Reply, problem};
use crate::client::Dav;
use crate::error::{BadAnswer, DavError, Result};
use crate::homes::Homes;
use crate::href::Href;
use crate::http::Call;
use crate::service::Kind;
use crate::xml::{self, Element, Space, escape};

/// What the user may do in a calendar or an address book.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each right is one of its own"
)]
pub struct Rights {
    /// See what is in it. Without it only busy times are seen.
    pub read: bool,
    /// Add something.
    pub add: bool,
    /// Change what is in it.
    pub change: bool,
    /// Delete from it.
    pub delete: bool,
    /// Rename it or give it another colour.
    pub rename: bool,
}

impl Rights {
    const ALL: Self = Self {
        read: true,
        add: true,
        change: true,
        delete: true,
        rename: true,
    };

    /// A server that says nothing about rights has none to give: everything is tried, and it refuses what it does not
    /// allow.
    fn of(set: Option<&Element>) -> Self {
        let Some(set) = set else {
            return Self::ALL;
        };
        let has = |names: &[&str]| {
            set.all(Space::Dav, "privilege")
                .any(|privilege| names.iter().any(|name| privilege.has(Space::Dav, name)))
        };
        let all = has(&["all"]);
        Self {
            read: all || has(&["read"]),
            add: all || has(&["write", "bind"]),
            change: all || has(&["write", "write-content"]),
            delete: all || has(&["write", "unbind"]),
            rename: all || has(&["write", "write-properties"]),
        }
    }
}

/// Which forms of a contact an address book takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardVersions {
    /// vCard 3.0, which every program reads.
    pub v3: bool,
    /// vCard 4.0.
    pub v4: bool,
}

/// How changes in it are found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Following {
    /// The server says what changed (RFC 6578).
    Changes,
    /// The server says whether anything changed, and then the list is compared.
    Version,
    /// The list is compared each time.
    List,
}

/// A calendar or an address book. `Debug` shows no name.
#[derive(Clone, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "what a server says of a calendar, each by itself and in any combination"
)]
pub struct Collection {
    /// Where it is.
    pub href: Href,
    /// Which of the two.
    pub kind: Kind,
    /// Its name, cleaned for showing.
    pub name: String,
    /// `#rrggbb`, when it has one that can be read.
    pub colour: Option<String>,
    /// What somebody wrote about it, cleaned for showing.
    pub description: String,
    /// Its place among the others, where the server keeps one.
    pub order: Option<u32>,
    /// What the user may do.
    pub rights: Rights,
    /// Events can be in it. Some calendars are for tasks only.
    pub takes_events: bool,
    /// Whose it is, where the server says it ([`Homes::is_me`]).
    pub owner: Option<Href>,
    /// Somebody else shared it with the user, as servers with Apple's sharing say.
    pub is_shared: bool,
    /// It is a copy of a calendar elsewhere, made by the server; nothing can be written into it.
    pub is_subscribed: bool,
    /// What is in it makes the user busy.
    pub counts_as_busy: bool,
    /// The largest event or contact it takes, in bytes.
    pub max_size: Option<u64>,
    /// Which forms of a contact it takes.
    pub card_versions: CardVersions,
    pub(crate) version: Option<String>,
    pub(crate) token: Option<String>,
    pub(crate) can_sync: bool,
}

impl std::fmt::Debug for Collection {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Collection")
            .field("kind", &self.kind)
            .field("rights", &self.rights)
            .field("following", &self.following())
            .finish_non_exhaustive()
    }
}

impl Collection {
    /// How changes in it are found. It says how much a round costs, and nothing else.
    #[must_use]
    pub const fn following(&self) -> Following {
        if self.can_sync {
            Following::Changes
        } else if self.version.is_some() {
            Following::Version
        } else {
            Following::List
        }
    }

    #[allow(clippy::too_many_lines, reason = "one property after the other")]
    pub(crate) fn read(kind: Kind, href: Href, reply: &Reply) -> Option<Self> {
        let types = reply.property(Space::Dav, "resourcetype")?;
        let is_one = match kind {
            Kind::Calendars => types.has(Space::CalDav, "calendar"),
            Kind::Contacts => types.has(Space::CardDav, "addressbook"),
        };
        if !is_one {
            return None;
        }
        let shown = |space, name| {
            let text = reply.words(space, name).unwrap_or_default();
            ServerText::new(text.as_bytes()).for_user().to_owned()
        };
        let mut name = shown(Space::Dav, "displayname");
        if name.is_empty() {
            let last = percent_decoded(href.last());
            ServerText::new(&last).for_user().clone_into(&mut name);
        }
        let is_subscribed = types.has(Space::CalendarServer, "subscribed");
        let mut rights = Rights::of(reply.property(Space::Dav, "current-user-privilege-set"));
        if is_subscribed {
            rights = Rights {
                add: false,
                change: false,
                delete: false,
                ..rights
            };
        }
        let components = reply.property(Space::CalDav, "supported-calendar-component-set");
        let forms = reply.property(Space::CardDav, "supported-address-data");
        let has_form = |version: &str| {
            forms.is_some_and(|forms| {
                forms
                    .children
                    .iter()
                    .any(|form| form.attribute("version") == Some(version))
            })
        };
        let v4 = has_form("4.0");
        let (description, size) = match kind {
            Kind::Calendars => (
                shown(Space::CalDav, "calendar-description"),
                reply.words(Space::CalDav, "max-resource-size"),
            ),
            Kind::Contacts => (
                shown(Space::CardDav, "addressbook-description"),
                reply.words(Space::CardDav, "max-resource-size"),
            ),
        };
        let token = reply.words(Space::Dav, "sync-token").map(str::to_owned);
        let has_report = reply
            .property(Space::Dav, "supported-report-set")
            .is_none_or(|set| {
                set.all(Space::Dav, "supported-report").any(|supported| {
                    supported
                        .child(Space::Dav, "report")
                        .is_some_and(|report| report.has(Space::Dav, "sync-collection"))
                })
            });
        let owner = reply
            .property(Space::Dav, "owner")
            .and_then(Element::href)
            .and_then(|owner| href.url().join(owner).ok())
            .map(Href::new);
        Some(Self {
            kind,
            name,
            owner,
            colour: reply
                .words(Space::Apple, "calendar-color")
                .or_else(|| reply.words(Space::CardDav, "addressbook-color"))
                .and_then(colour),
            description,
            order: reply
                .words(Space::Apple, "calendar-order")
                .and_then(|order| order.parse().ok()),
            rights,
            takes_events: components.is_none_or(|set| {
                set.all(Space::CalDav, "comp").any(|component| {
                    component
                        .attribute("name")
                        .is_some_and(|name| name.eq_ignore_ascii_case("VEVENT"))
                })
            }),
            is_shared: types.has(Space::CalendarServer, "shared"),
            is_subscribed,
            counts_as_busy: !reply
                .property(Space::CalDav, "schedule-calendar-transp")
                .is_some_and(|how| how.has(Space::CalDav, "transparent")),
            max_size: size
                .and_then(|size| size.parse().ok())
                .filter(|size| *size > 0),
            card_versions: CardVersions {
                v3: !v4 || has_form("3.0"),
                v4,
            },
            version: reply
                .words(Space::CalendarServer, "getctag")
                .map(str::to_owned),
            can_sync: token.is_some() && has_report,
            token,
            href,
        })
    }
}

fn percent_decoded(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = text.as_bytes();
    while let [first, after @ ..] = rest {
        let pair = after
            .get(..2)
            .filter(|_| *first == b'%')
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        if let Some(byte) = pair {
            out.push(byte);
            rest = &after[2..];
        } else {
            out.push(*first);
            rest = after;
        }
    }
    out
}

/// `#rrggbb` of `#RRGGBB`, `#RRGGBBAA` (Apple) and `#RGB`.
fn colour(text: &str) -> Option<String> {
    let digits = text.trim().strip_prefix('#')?;
    if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let digits = match digits.len() {
        6 | 8 => digits[..6].to_owned(),
        3 => digits.chars().flat_map(|digit| [digit, digit]).collect(),
        _ => return None,
    };
    Some(format!("#{}", digits.to_ascii_lowercase()))
}

/// The calendars or address books that are there.
#[derive(Debug, Clone, Default)]
pub struct Collections {
    /// Those that could be read, in the order of the server.
    pub list: Vec<Collection>,
    /// Those of the known ones that are surely gone.
    pub gone: Vec<Href>,
    /// How many the server would say nothing about. What is known of them stays.
    pub doubtful: usize,
}

/// What a new or changed calendar or address book is to be like.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Look {
    /// Its name. `None` leaves it as it is.
    pub name: Option<String>,
    /// `#rrggbb`. `None` leaves it as it is; address books have none.
    pub colour: Option<String>,
}

impl std::fmt::Debug for Look {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Look([hidden])")
    }
}

impl Look {
    fn properties(&self, kind: Kind) -> String {
        let mut out = String::new();
        if let Some(name) = &self.name {
            let _ = write!(out, "<D:displayname>{}</D:displayname>", escape(name));
        }
        if let (Some(colour), Kind::Calendars) = (&self.colour, kind) {
            let _ = write!(
                out,
                "<I:calendar-color>{}</I:calendar-color>",
                escape(colour)
            );
        }
        out
    }
}

fn question(kind: Kind) -> String {
    let own = match kind {
        Kind::Calendars => {
            "<I:calendar-color/><I:calendar-order/><C:calendar-description/><C:max-resource-size/>\
             <C:supported-calendar-component-set/><C:schedule-calendar-transp/>"
        }
        Kind::Contacts => {
            "<A:addressbook-description/><A:max-resource-size/><A:supported-address-data/>"
        }
    };
    xml::document(
        "D:propfind",
        &format!(
            "<D:prop><D:resourcetype/><D:displayname/><D:owner/><D:current-user-privilege-set/><D:sync-token/>\
             <D:supported-report-set/><S:getctag/>{own}</D:prop>"
        ),
    )
}

impl Dav {
    /// What the server says about one of them now; `None` when it says that it is something else.
    ///
    /// # Errors
    /// [`DavError::NotFound`] only when the server says of this very address that nothing is there.
    pub(crate) async fn look_at(&self, at: &Href) -> Result<Option<Collection>> {
        let call = Call::new("PROPFIND", at.url())
            .depth("0")
            .xml(question(self.kind()));
        let multi = self.listing(call).await?;
        let base = multi.base.as_ref().ok_or(BadAnswer::SomethingElse)?;
        let is_it = |reply: &&Reply| {
            self.resolve(base, &reply.href)
                .is_ok_and(|href| href == *at)
        };
        let itself = multi.replies.iter().find(is_it);
        // Some servers write their own address another way than they were asked with. A word about something else can't
        // say that this is gone.
        let reply = itself
            .or(multi.replies.first())
            .ok_or(BadAnswer::Incomplete)?;
        match reply.status {
            Some(404 | 410) if itself.is_some() => Err(DavError::NotFound),
            Some(status @ 500..=599) => Err(DavError::Server(status)),
            Some(401 | 403) => Err(DavError::Forbidden(ServerText::default())),
            _ if !reply.is_there() || !reply.has_type() => Err(BadAnswer::Incomplete.into()),
            _ => match Collection::read(self.kind(), at.clone(), reply) {
                None if itself.is_none() => Err(BadAnswer::Incomplete.into()),
                // Under another address it can be another one, and where that one stands says nothing about this.
                Some(one) if itself.is_none() => Ok(Some(Collection {
                    version: None,
                    token: None,
                    ..one
                })),
                found => Ok(found),
            },
        }
    }

    /// Lists the calendars or address books. `known` are those that were there before: one that is missing now is gone
    /// only when the server says so about it, by itself.
    ///
    /// # Errors
    /// What can go wrong with any question. An answer that leaves out the place that was asked about and lists nothing is
    /// [`BadAnswer::Incomplete`], not an account without calendars.
    pub async fn collections(&self, homes: &Homes, known: &[Href]) -> Result<Collections> {
        let mut found = Collections::default();
        // The list left it out, and its own address says as well that no calendar is there any more.
        let mut is_elsewhere = Vec::new();
        for place in &homes.places {
            if homes.is_single {
                found.list.extend(self.look_at(place).await?);
                continue;
            }
            let call = Call::new("PROPFIND", place.url())
                .depth("1")
                .xml(question(self.kind()));
            let multi = self.listing(call).await?;
            self.add(&multi, place, &mut found)?;
        }
        for href in known {
            if found.list.iter().any(|one| one.href == *href) {
                continue;
            }
            match self.look_at(href).await {
                Ok(Some(one)) => found.list.push(one),
                Ok(None) => is_elsewhere.push(href.clone()),
                Err(DavError::NotFound) => found.gone.push(href.clone()),
                Err(
                    error
                    @ (DavError::Offline(_) | DavError::Busy { .. } | DavError::SignInRefused),
                ) => return Err(error),
                Err(_) => found.doubtful += 1,
            }
        }
        if found.doubtful == 0 {
            found.gone.append(&mut is_elsewhere);
        }
        found.doubtful += is_elsewhere.len();
        Ok(found)
    }

    fn add(&self, multi: &Multi, place: &Href, found: &mut Collections) -> Result<()> {
        let base = multi.base.as_ref().ok_or(BadAnswer::SomethingElse)?;
        found.doubtful += multi.unreadable;
        let mut has_itself = false;
        for reply in &multi.replies {
            let Ok(href) = self.resolve(base, &reply.href) else {
                found.doubtful += 1;
                continue;
            };
            has_itself |= href == *place;
            if !reply.is_there() || !reply.has_type() {
                found.doubtful += 1;
                continue;
            }
            // One could be in two places, and a place could be one itself.
            if let Some(one) = Collection::read(self.kind(), href, reply)
                && !found.list.iter().any(|known| known.href == one.href)
            {
                found.list.push(one);
            }
        }
        if has_itself || !found.list.is_empty() {
            Ok(())
        } else {
            Err(BadAnswer::Incomplete.into())
        }
    }

    /// Makes a calendar or an address book. `name` is the last part of its address, unlike any other (a random UUID), and
    /// is stored before: after [`DavError::OutcomeUnknown`] the same call finds what the first one made.
    ///
    /// # Errors
    /// [`DavError::Unsupported`] or [`DavError::Forbidden`] where none can be made.
    pub async fn create_collection(
        &self,
        homes: &Homes,
        name: &str,
        look: &Look,
    ) -> Result<Collection> {
        let place = homes.places.first().ok_or(DavError::NoHome)?;
        if homes.is_single {
            return Err(DavError::Unsupported);
        }
        let mut href = place.inside(name);
        if let Ok(url) = url::Url::parse(&format!("{}/", href.as_str())) {
            href = Href::new(url);
        }
        let properties = look.properties(self.kind());
        let call = match self.kind() {
            Kind::Calendars => Call::new("MKCALENDAR", href.url()).xml(xml::document(
                "C:mkcalendar",
                &format!(
                    "<D:set><D:prop>{properties}<C:supported-calendar-component-set><C:comp name=\"VEVENT\"/>\
                     </C:supported-calendar-component-set></D:prop></D:set>"
                ),
            )),
            Kind::Contacts => Call::new("MKCOL", href.url()).xml(xml::document(
                "D:mkcol",
                &format!(
                    "<D:set><D:prop>{properties}<D:resourcetype><D:collection/><A:addressbook/></D:resourcetype>\
                     </D:prop></D:set>"
                ),
            )),
        };
        let refusal = match self.once(call).await {
            Ok(answer) if answer.is_success() => None,
            Ok(answer) => Some((problem(&answer), answer.status >= 500)),
            Err(failure) => Some((failure.error, failure.was_sent)),
        };
        // What was made, also by an earlier call; and it says what the server made of the wishes.
        match (self.look_at(&href).await, refusal) {
            (Ok(Some(one)), _) => Ok(one),
            (_, Some((error, false)))
            | (Err(DavError::NotFound) | Ok(None), Some((error, true))) => Err(error),
            _ => Err(DavError::OutcomeUnknown),
        }
    }

    /// Gives it another name or colour. Doing it twice is doing it once.
    ///
    /// # Errors
    /// [`DavError::Forbidden`] when the server refuses one of them; then none was changed.
    pub async fn change_collection(&self, at: &Collection, look: &Look) -> Result<Collection> {
        let properties = look.properties(self.kind());
        if !properties.is_empty() {
            let call = Call::new("PROPPATCH", at.href.url()).xml(xml::document(
                "D:propertyupdate",
                &format!("<D:set><D:prop>{properties}</D:prop></D:set>"),
            ));
            let multi = self.listing(call).await?;
            let is_done = |space, name| {
                multi
                    .replies
                    .iter()
                    .any(|reply| reply.is_there() && reply.property(space, name).is_some())
            };
            let is_named = look.name.is_none() || is_done(Space::Dav, "displayname");
            let is_coloured = look.colour.is_none()
                || self.kind() == Kind::Contacts
                || is_done(Space::Apple, "calendar-color");
            if !is_named || !is_coloured {
                return Err(DavError::Forbidden(ServerText::default()));
            }
        }
        self.look_at(&at.href).await?.ok_or(DavError::NotFound)
    }

    /// Deletes it with everything in it. One that is gone already is deleted.
    ///
    /// # Errors
    /// [`DavError::OutcomeUnknown`]: the same call finds out.
    pub async fn delete_collection(&self, at: &Collection) -> Result<()> {
        let refusal = match self.once(Call::new("DELETE", at.href.url())).await {
            Ok(answer) if answer.status == 204 => return Ok(()),
            // Some of it could not be deleted.
            Ok(answer) if answer.status == 207 => DavError::Forbidden(ServerText::default()),
            Ok(answer) => match problem(&answer) {
                DavError::NotFound => return self.is_away(&at.href).await,
                error => error,
            },
            Err(failure) if failure.was_sent => match self.look_at(&at.href).await {
                Err(DavError::NotFound) => return self.is_away(&at.href).await,
                Ok(_) => failure.error,
                Err(_) => DavError::OutcomeUnknown,
            },
            Err(failure) => failure.error,
        };
        Err(refusal)
    }

    async fn is_away(&self, at: &Href) -> Result<()> {
        if self.is_absent(at).await? {
            Ok(())
        } else {
            Err(DavError::OutcomeUnknown)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(properties: &str) -> Reply {
        let body = format!(
            "<D:multistatus {}><D:response><D:href>/c/</D:href><D:propstat><D:prop>{properties}</D:prop>\
             </D:propstat></D:response></D:multistatus>",
            xml::PREFIXES
        );
        Multi::parse(body.as_bytes()).unwrap().replies.remove(0)
    }

    fn collection(kind: Kind, properties: &str) -> Option<Collection> {
        let href = "https://a.org/ann/Caf%C3%A9%20x/".parse().unwrap();
        Collection::read(kind, href, &reply(properties))
    }

    const CALENDAR: &str = "<D:resourcetype><D:collection/><C:calendar/></D:resourcetype>";

    #[test]
    fn everything_about_a_calendar() {
        let one = collection(
            Kind::Calendars,
            &format!(
                "{CALENDAR}<D:displayname> Work\u{202e}\n </D:displayname><I:calendar-color>#FF2968FF</I:calendar-color>\
                 <I:calendar-order>3</I:calendar-order><C:calendar-description>Ours</C:calendar-description>\
                 <C:max-resource-size>1000</C:max-resource-size><S:getctag>7</S:getctag><D:sync-token>t</D:sync-token>\
                 <C:supported-calendar-component-set><C:comp name='VTODO'/></C:supported-calendar-component-set>\
                 <C:schedule-calendar-transp><C:transparent/></C:schedule-calendar-transp>\
                 <D:current-user-privilege-set><D:privilege><D:read/></D:privilege></D:current-user-privilege-set>"
            ),
        )
        .unwrap();
        assert_eq!(one.name, "Work");
        assert_eq!(one.colour.as_deref(), Some("#ff2968"));
        assert_eq!((one.order, one.max_size), (Some(3), Some(1000)));
        assert_eq!(one.description, "Ours");
        assert!(!one.takes_events && !one.counts_as_busy);
        assert!(one.rights.read && !one.rights.add && !one.rights.change && !one.rights.rename);
        assert_eq!(one.following(), Following::Changes);
        assert!(!format!("{one:?}").contains("Work"));
    }

    #[test]
    fn a_calendar_that_says_nothing_more() {
        let one = collection(Kind::Calendars, CALENDAR).unwrap();
        assert_eq!(one.name, "Café x");
        assert_eq!(one.rights, Rights::ALL);
        assert!(one.takes_events && one.counts_as_busy && one.colour.is_none());
        assert_eq!(one.following(), Following::List);
        assert!(collection(Kind::Contacts, CALENDAR).is_none());
        assert!(collection(Kind::Calendars, "<D:displayname>x</D:displayname>").is_none());
    }

    #[test]
    fn how_changes_are_found() {
        let following = |more: &str| {
            collection(Kind::Calendars, &format!("{CALENDAR}{more}"))
                .unwrap()
                .following()
        };
        let reports = |name: &str| {
            format!(
                "<D:supported-report-set><D:supported-report><D:report><{name}/></D:report></D:supported-report>\
                 </D:supported-report-set>"
            )
        };
        let token = "<D:sync-token>1</D:sync-token>";
        assert_eq!(
            following(&format!("{token}{}", reports("D:sync-collection"))),
            Following::Changes
        );
        assert_eq!(
            following(&format!(
                "{token}<S:getctag>1</S:getctag>{}",
                reports("C:calendar-query")
            )),
            Following::Version
        );
    }

    #[test]
    fn rights() {
        let rights = |names: &str| {
            let mut set = String::new();
            for name in names.split(' ') {
                let _ = write!(set, "<D:privilege><{name}/></D:privilege>");
            }
            let set = format!("<D:current-user-privilege-set>{set}</D:current-user-privilege-set>");
            collection(Kind::Calendars, &format!("{CALENDAR}{set}"))
                .unwrap()
                .rights
        };
        assert_eq!(rights("D:all"), Rights::ALL);
        assert_eq!(rights("D:read D:write"), Rights::ALL);
        let some = rights("D:read D:bind D:write-content");
        assert!(some.add && some.change && !some.delete && !some.rename);
        assert!(!rights("C:read-free-busy").read);
        // A subscription can't be written, whatever it says.
        let subscribed = collection(
            Kind::Calendars,
            "<D:resourcetype><D:collection/><C:calendar/><S:subscribed/></D:resourcetype>",
        )
        .unwrap();
        assert!(subscribed.is_subscribed && !subscribed.rights.add && subscribed.rights.read);
    }

    #[test]
    fn whose_it_is() {
        let owner = |said: &str| {
            let said = format!("{CALENDAR}<D:owner>{said}</D:owner>");
            collection(Kind::Calendars, &said).unwrap().owner
        };
        let ben: Href = "https://a.org/principals/ben@a.org/".parse().unwrap();
        for said in [
            "<D:href>/principals/ben%40a.org/</D:href>",
            "<D:href>https://a.org/principals/ben@a.org</D:href>",
        ] {
            assert_eq!(owner(said), Some(ben.clone()));
        }
        // "Nobody", and a word that is no address.
        for said in [
            "",
            "<D:href/>",
            "<D:unauthenticated/>",
            "<D:href>http://[</D:href>",
        ] {
            assert_eq!(owner(said), None);
        }
        let plain = collection(Kind::Calendars, CALENDAR).unwrap();
        assert!(plain.owner.is_none() && !plain.is_shared);
        // One the user shares with others is still theirs.
        for (word, is_shared) in [("shared", true), ("shared-owner", false)] {
            let types = format!("<D:resourcetype><C:calendar/><S:{word}/></D:resourcetype>");
            let one = collection(Kind::Calendars, &types).unwrap();
            assert_eq!(one.is_shared, is_shared);
        }
    }

    #[test]
    fn forms_of_contacts() {
        let versions = |forms: &str| {
            collection(
                Kind::Contacts,
                &format!("<D:resourcetype><A:addressbook/></D:resourcetype>{forms}"),
            )
            .unwrap()
            .card_versions
        };
        assert_eq!(
            versions(""),
            CardVersions {
                v3: true,
                v4: false
            }
        );
        let form = |version: &str| {
            format!("<A:address-data-type content-type='text/vcard' version='{version}'/>")
        };
        let set = |inside: String| {
            format!("<A:supported-address-data>{inside}</A:supported-address-data>")
        };
        assert_eq!(
            versions(&set(form("3.0") + &form("4.0"))),
            CardVersions { v3: true, v4: true }
        );
        assert_eq!(
            versions(&set(form("4.0"))),
            CardVersions {
                v3: false,
                v4: true
            }
        );
    }

    #[test]
    fn colours() {
        assert_eq!(colour("#0082C9").as_deref(), Some("#0082c9"));
        assert_eq!(colour(" #abc ").as_deref(), Some("#aabbcc"));
        for text in ["", "red", "#12", "#12345g", "0082c9", "#éé"] {
            assert_eq!(colour(text), None, "{text}");
        }
    }
}
