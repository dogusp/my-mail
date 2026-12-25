//! One event as it stands in a file (`VEVENT`): everything in it read, and changed without touching the rest.
//!
//! [`Event`] keeps the component it was read from. What it says is read when it is asked for; what is changed
//! replaces only the properties that say it. So an event that somebody else's program made is written back with
//! everything that program put there.
//!
//! **Texts are a stranger's** and are given as they were written: whoever shows them cleans them (bidirectional
//! marks, length, line breaks), as `mail-model` does for a subject, and HTML goes through `crates/sanitize`.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use jiff::{SignedDuration, Timestamp};

use crate::alarm::{self, Alarm, Trigger};
use crate::content::{Component, Property};
use crate::person::{Address, Answer, Attendee, Organizer};
use crate::recur::{Rule, RuleError};
use crate::text;
use crate::time::{CalendarTime, Length, PeriodEnd, parse_period};

/// The most dates of one event that are read, of each kind.
const MAX_DATES: usize = 20_000;
/// The most rules of one event that are counted. RFC 5545 wants no more than one.
const MAX_RULES: usize = 8;

/// Whether an event takes place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[allow(missing_docs, reason = "the names say it")]
pub enum Status {
    #[default]
    Confirmed,
    Tentative,
    Cancelled,
}

/// How an event shows the time to others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[allow(missing_docs, reason = "the names say it")]
pub enum ShowAs {
    #[default]
    Busy,
    Free,
    Tentative,
    /// Out of the office.
    Away,
    Elsewhere,
}

impl ShowAs {
    /// Microsoft's names; the standard knows only busy and free (`TRANSP`).
    const NAMES: [(Self, &str); 5] = [
        (Self::Busy, "BUSY"),
        (Self::Free, "FREE"),
        (Self::Tentative, "TENTATIVE"),
        (Self::Away, "OOF"),
        (Self::Elsewhere, "WORKINGELSEWHERE"),
    ];
}

/// Who may see what an event is (`CLASS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[allow(missing_docs, reason = "the names say it")]
pub enum Class {
    #[default]
    Public,
    Private,
    Confidential,
}

/// Which one of a series an event is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Occurrence {
    /// When that one was to begin before it was changed.
    pub original: CalendarTime,
    /// It is about all later ones too.
    pub and_later: bool,
}

/// A file or a link that belongs to an event (`ATTACH`).
#[derive(Clone, Copy)]
pub struct Attachment<'a>(&'a Property);

impl std::fmt::Debug for Attachment<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Attachment(is_link: {})", self.link().is_some())
    }
}

impl<'a> Attachment<'a> {
    /// What `ATTACH` says.
    pub(crate) const fn of(property: &'a Property) -> Self {
        Self(property)
    }

    /// Its name as the file says it. **Not safe as a file name** before `SafeFileName` has made one of it.
    #[must_use]
    pub fn name(&self) -> Option<String> {
        ["FILENAME", "X-FILENAME", "X-APPLE-FILENAME", "X-LABEL"]
            .iter()
            .find_map(|name| self.0.parameter(name))
            .filter(|name| !name.trim().is_empty())
    }

    /// Its type as the file says it (`FMTTYPE`).
    #[must_use]
    pub fn media_type(&self) -> Option<String> {
        self.0.parameter("FMTTYPE")
    }

    /// Where it is, when it is not in the event itself. It is never opened by itself: `cid:` is a part of the same
    /// message, `file:` a place on somebody else's computer.
    #[must_use]
    pub fn link(&self) -> Option<&'a str> {
        (!self.is_inside()).then(|| self.0.value().trim())
    }

    fn is_inside(self) -> bool {
        self.0.has("VALUE", "BINARY") || self.0.has("ENCODING", "BASE64")
    }

    /// Its bytes, when they are in the event.
    #[must_use]
    pub fn bytes(&self) -> Option<Vec<u8>> {
        self.is_inside()
            .then(|| decode_base64(self.0.value()))
            .flatten()
    }
}

/// Reads base64, with or without what fills it up at the end.
pub(crate) fn decode_base64(value: &str) -> Option<Vec<u8>> {
    const TOLERANT: GeneralPurpose = GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        GeneralPurposeConfig::new()
            .with_decode_padding_mode(DecodePaddingMode::Indifferent)
            .with_decode_allow_trailing_bits(true),
    );
    let whole: Vec<u8> = value
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    TOLERANT.decode(whole).ok()
}

/// What an event repeats by.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Repeats {
    /// Its rules; one, normally.
    pub rules: Vec<Rule>,
    /// Times beside the rules, each with a length of its own or none.
    pub(crate) extra: Vec<(CalendarTime, Option<PeriodEnd>)>,
    /// Rules for what is left out (`EXRULE`, of the older standard).
    pub(crate) except_rules: Vec<Rule>,
    /// Times that are left out.
    pub except: Vec<CalendarTime>,
    /// Why a rule was not understood, when one was not.
    pub problem: Option<RuleError>,
}

impl Repeats {
    /// Whether there is more than one time.
    #[must_use]
    pub fn is_series(&self) -> bool {
        !self.rules.is_empty() || !self.extra.is_empty()
    }

    /// Whether there are times beside the rules, or rules for what is left out: no rule alone says when it is.
    #[must_use]
    pub fn has_more_than_rules(&self) -> bool {
        !self.extra.is_empty() || !self.except_rules.is_empty()
    }
}

/// An event, or what is different about one or more of a series.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub(crate) component: Component,
}

impl Event {
    /// An event from `start` to `end` that nobody has seen yet. `uid` has to be unlike any other in the world
    /// (RFC 7986 5.3 recommends a random UUID); `now` is when it is made.
    #[must_use]
    pub fn new(uid: &str, start: &CalendarTime, end: &CalendarTime, now: Timestamp) -> Self {
        let mut event = Self {
            component: Component::new("VEVENT"),
        };
        let now = CalendarTime::from_moment(now).value();
        event.component.push(Property::text("UID", uid));
        for name in ["DTSTAMP", "CREATED", "LAST-MODIFIED"] {
            event.component.push(Property::raw(name, &now));
        }
        event.component.push(Property::raw("SEQUENCE", "0"));
        event.set_time(start, end);
        event
    }

    pub(crate) const fn from_component(component: Component) -> Self {
        Self { component }
    }

    /// The component itself, with all that is not read here.
    #[must_use]
    pub const fn component(&self) -> &Component {
        &self.component
    }

    /// The name it has everywhere; empty when the file gives it none.
    #[must_use]
    pub fn uid(&self) -> String {
        self.component
            .text("UID")
            .unwrap_or_default()
            .trim()
            .to_owned()
    }

    /// Which version of the meeting it is (`SEQUENCE`): the organiser counts it up.
    #[must_use]
    pub fn sequence(&self) -> u32 {
        self.component
            .value("SEQUENCE")
            .and_then(|value| value.parse().ok())
            .unwrap_or(0)
    }

    /// When what it says was said (`DTSTAMP`).
    #[must_use]
    pub fn stamp(&self) -> Option<Timestamp> {
        self.component.property("DTSTAMP").and_then(alarm::moment)
    }

    /// When it was made.
    #[must_use]
    pub fn created(&self) -> Option<Timestamp> {
        self.component.property("CREATED").and_then(alarm::moment)
    }

    /// When it last changed.
    #[must_use]
    pub fn modified(&self) -> Option<Timestamp> {
        self.component
            .property("LAST-MODIFIED")
            .and_then(alarm::moment)
    }

    /// Which one of a series it is about; `None` for an event of its own and for the series itself.
    #[must_use]
    pub fn occurrence(&self) -> Option<Occurrence> {
        let property = self.component.property("RECURRENCE-ID")?;
        Some(Occurrence {
            original: CalendarTime::read(property)?,
            and_later: property.has("RANGE", "THISANDFUTURE"),
        })
    }

    /// When it begins. Without it there is no event to show.
    #[must_use]
    pub fn start(&self) -> Option<CalendarTime> {
        self.component
            .property("DTSTART")
            .and_then(CalendarTime::read)
    }

    /// When it ends, as it is written; the day after the last for whole days. Worked out from its length where it
    /// has one, and from its start where it says nothing (RFC 5545 3.6.1). Never before the start as far as both are
    /// on one clock.
    #[must_use]
    pub fn end(&self) -> Option<CalendarTime> {
        let start = self.start()?;
        if let Some(end) = self
            .component
            .property("DTEND")
            .and_then(CalendarTime::read)
        {
            return Some(match &start {
                CalendarTime::Day(first) => {
                    // Some programs write the last day itself.
                    let next = first.tomorrow().ok()?;
                    CalendarTime::Day(end.date().max(next))
                }
                // A day for the end of a time says nothing that can be meant.
                _ if end.is_day() => start,
                _ if start.zone() == end.zone() && end.clock() < start.clock() => start,
                _ => end,
            });
        }
        let length = self.length();
        Some(match (&start, length) {
            (CalendarTime::Day(first), length) => {
                let days = length.map_or(1, |length| length.days.max(1));
                let span = jiff::Span::new().try_days(days).ok()?;
                CalendarTime::Day(first.checked_add(span).ok()?)
            }
            (_, Some(length)) if length.exact() > SignedDuration::ZERO => {
                start.at(length.after(start.clock())?)
            }
            _ => start,
        })
    }

    /// Its length, when it has one instead of an end.
    pub(crate) fn length(&self) -> Option<Length> {
        if self.component.property("DTEND").is_some() {
            return None;
        }
        Length::parse(self.component.value("DURATION")?)
    }

    /// What it is called.
    #[must_use]
    pub fn summary(&self) -> String {
        self.component.text("SUMMARY").unwrap_or_default()
    }

    /// What is written about it, as plain text.
    #[must_use]
    pub fn description(&self) -> String {
        self.component.text("DESCRIPTION").unwrap_or_default()
    }

    /// The same as HTML, where there is any (Outlook's `X-ALT-DESC`, RFC 9073's `STYLED-DESCRIPTION`). Not sanitised.
    #[must_use]
    pub fn html(&self) -> Option<String> {
        self.component
            .all("STYLED-DESCRIPTION")
            .chain(self.component.all("X-ALT-DESC"))
            .find(|property| property.has("FMTTYPE", "text/html"))
            .map(Property::as_text)
            .filter(|html| !html.trim().is_empty())
    }

    /// Where it is.
    #[must_use]
    pub fn location(&self) -> String {
        self.component.text("LOCATION").unwrap_or_default()
    }

    /// Its own page (`URL`).
    #[must_use]
    pub fn url(&self) -> Option<&str> {
        self.component.value("URL")
    }

    /// Whether it takes place.
    #[must_use]
    pub fn status(&self) -> Status {
        match self.component.value("STATUS") {
            Some(value) if value.eq_ignore_ascii_case("CANCELLED") => Status::Cancelled,
            Some(value) if value.eq_ignore_ascii_case("TENTATIVE") => Status::Tentative,
            _ => Status::Confirmed,
        }
    }

    /// How it shows the time. Microsoft's own words count where they are there, as they say more.
    #[must_use]
    pub fn show_as(&self) -> ShowAs {
        let free = self
            .component
            .value("TRANSP")
            .is_some_and(|value| value.eq_ignore_ascii_case("TRANSPARENT"));
        let microsoft = self
            .component
            .value("X-MICROSOFT-CDO-BUSYSTATUS")
            .and_then(|value| {
                ShowAs::NAMES
                    .iter()
                    .find_map(|(known, name)| name.eq_ignore_ascii_case(value).then_some(*known))
            });
        match microsoft {
            // Somebody else's program changed only the word of the standard.
            Some(said)
                if self.component.value("TRANSP").is_some() && (said == ShowAs::Free) != free =>
            {
                if free {
                    ShowAs::Free
                } else {
                    ShowAs::Busy
                }
            }
            Some(said) => said,
            None if free => ShowAs::Free,
            None => ShowAs::Busy,
        }
    }

    /// Who may see what it is. A word nobody here knows is private (RFC 5545 3.8.1.3).
    #[must_use]
    pub fn class(&self) -> Class {
        match self.component.value("CLASS") {
            None => Class::Public,
            Some(value) if value.eq_ignore_ascii_case("PUBLIC") => Class::Public,
            Some(value) if value.eq_ignore_ascii_case("CONFIDENTIAL") => Class::Confidential,
            Some(_) => Class::Private,
        }
    }

    /// The names of its categories.
    #[must_use]
    pub fn categories(&self) -> Vec<String> {
        categories(&self.component)
    }

    /// 1 for the most important to 9; `None` when it does not say.
    #[must_use]
    pub fn priority(&self) -> Option<u8> {
        self.component
            .value("PRIORITY")
            .and_then(|value| value.parse().ok())
            .filter(|priority| (1..=9).contains(priority))
    }

    /// The name of a colour (CSS), where one was chosen for this event (RFC 7986).
    #[must_use]
    pub fn colour(&self) -> Option<&str> {
        self.component.value("COLOR")
    }

    /// Who holds it; `None` for an event without people.
    #[must_use]
    pub fn organizer(&self) -> Option<Organizer> {
        self.component
            .property("ORGANIZER")
            .filter(|property| !property.value().trim().is_empty())
            .map(Organizer::read)
    }

    /// Everybody invited, rooms included. The organiser may be among them.
    #[must_use]
    pub fn attendees(&self) -> Vec<Attendee> {
        self.component.all("ATTENDEE").map(Attendee::read).collect()
    }

    /// Whether anybody is invited.
    #[must_use]
    pub fn has_people(&self) -> bool {
        self.component.property("ATTENDEE").is_some()
    }

    /// Its files and links.
    pub fn attachments(&self) -> impl Iterator<Item = Attachment<'_>> {
        self.component.all("ATTACH").map(Attachment)
    }

    /// Its reminders, in the order of the file.
    #[must_use]
    pub fn alarms(&self) -> Vec<Alarm> {
        self.component
            .components()
            .iter()
            .filter(|component| component.is("VALARM"))
            .filter_map(Alarm::read)
            .collect()
    }

    /// What was written with an answer or a proposal.
    #[must_use]
    pub fn comment(&self) -> String {
        self.component.text("COMMENT").unwrap_or_default()
    }

    /// How it repeats.
    #[must_use]
    pub fn repeats(&self) -> Repeats {
        let mut repeats = Repeats::default();
        let start = self.start();
        for (name, is_except) in [("RRULE", false), ("EXRULE", true)] {
            for property in self.component.all(name).take(MAX_RULES) {
                let list = if is_except {
                    &mut repeats.except_rules
                } else {
                    &mut repeats.rules
                };
                match Rule::parse(property.value()) {
                    // A whole day has no hours to repeat by.
                    Ok(rule)
                        if rule.frequency < crate::recur::Frequency::Daily
                            && start.as_ref().is_some_and(CalendarTime::is_day) =>
                    {
                        repeats.problem = Some(RuleError::Invalid);
                    }
                    Ok(rule) => list.push(rule),
                    Err(problem) => repeats.problem = Some(problem),
                }
            }
        }
        repeats.except = self
            .component
            .all("EXDATE")
            .flat_map(CalendarTime::read_all)
            .take(MAX_DATES)
            .collect();
        for property in self.component.all("RDATE") {
            let room = MAX_DATES - repeats.extra.len();
            if property.has("VALUE", "PERIOD") {
                let zone = property.parameter("TZID");
                let periods = property
                    .value()
                    .split(',')
                    .filter_map(|value| parse_period(value, zone.as_deref()))
                    .map(|(start, end)| (start, Some(end)));
                repeats.extra.extend(periods.take(room));
            } else {
                let times = CalendarTime::read_all(property).map(|time| (time, None));
                repeats.extra.extend(times.take(room));
            }
        }
        repeats
    }

    /// Names it.
    pub fn set_summary(&mut self, text: &str) {
        self.set_text("SUMMARY", text);
    }

    /// Writes about it. Its text as HTML goes: it would say something else.
    pub fn set_description(&mut self, text: &str) {
        self.set_text("DESCRIPTION", text);
        self.component.remove("X-ALT-DESC");
        self.component.remove("STYLED-DESCRIPTION");
    }

    /// Says as HTML what [`Event::set_description`] said as text, for the programs that read it (Outlook's `X-ALT-DESC`).
    pub fn set_html(&mut self, html: &str) {
        self.component.remove("X-ALT-DESC");
        self.component.remove("STYLED-DESCRIPTION");
        if !html.trim().is_empty() {
            let property = Property::text("X-ALT-DESC", html).with("FMTTYPE", "text/html");
            self.component.push(property);
        }
    }

    /// Says where it is. What a map knew of the old place goes.
    pub fn set_location(&mut self, text: &str) {
        self.set_text("LOCATION", text);
        self.component.remove("GEO");
        self.component.remove("X-APPLE-STRUCTURED-LOCATION");
        self.component.remove("X-APPLE-MAPKIT-HANDLE");
    }

    fn set_text(&mut self, name: &str, text: &str) {
        if text.is_empty() {
            self.component.remove(name);
        } else if self.component.text(name).as_deref() != Some(text) {
            self.component.set(Property::text(name, text));
        }
    }

    /// Says when it is. `end` is the day after the last for whole days. The one time of a series keeps its rule,
    /// which then counts from here: see [`Series::move_to`](crate::Series::move_to) for the whole of it.
    pub fn set_time(&mut self, start: &CalendarTime, end: &CalendarTime) {
        self.component.set(start.to_property("DTSTART"));
        self.component.remove("DURATION");
        self.component.set(end.to_property("DTEND"));
        // Outlook believes its own words before those of the standard.
        self.set_if_there(
            "X-MICROSOFT-CDO-ALLDAYEVENT",
            if start.is_day() { "TRUE" } else { "FALSE" },
        );
        for name in [
            "X-MICROSOFT-CDO-APPT-SEQUENCE",
            "X-MS-OLK-ORIGINALSTART",
            "X-MS-OLK-ORIGINALEND",
        ] {
            self.component.remove(name);
        }
    }

    /// Says how long it is, instead of when it ends.
    pub(crate) fn set_length(&mut self, length: Length) {
        self.component.remove("DTEND");
        self.component
            .set(Property::raw("DURATION", length.to_string()));
    }

    fn set_if_there(&mut self, name: &str, value: &str) {
        if self.component.property(name).is_some() {
            self.component.set(Property::raw(name, value));
        }
    }

    /// Says how it repeats; `None` for once. Dates beside the rule stay as they are.
    pub fn set_rule(&mut self, rule: Option<&Rule>) {
        self.component.remove("EXRULE");
        match rule {
            Some(rule) => self.component.set(Property::raw("RRULE", rule.to_string())),
            None => self.component.remove("RRULE"),
        }
    }

    /// Says whether it takes place.
    pub fn set_status(&mut self, status: Status) {
        self.component.set(Property::raw(
            "STATUS",
            match status {
                Status::Confirmed => "CONFIRMED",
                Status::Tentative => "TENTATIVE",
                Status::Cancelled => "CANCELLED",
            },
        ));
    }

    /// Says how it shows the time.
    pub fn set_show_as(&mut self, show_as: ShowAs) {
        let word = if show_as == ShowAs::Free {
            "TRANSPARENT"
        } else {
            "OPAQUE"
        };
        self.component.set(Property::raw("TRANSP", word));
        let name = "X-MICROSOFT-CDO-BUSYSTATUS";
        // Only where there is more to say than the standard can, or it was said before.
        if !matches!(show_as, ShowAs::Busy | ShowAs::Free)
            || self.component.property(name).is_some()
        {
            let word = ShowAs::NAMES
                .iter()
                .find_map(|(known, name)| (*known == show_as).then_some(*name));
            self.component
                .set(Property::raw(name, word.unwrap_or_default()));
        }
    }

    /// Says who may see what it is.
    pub fn set_class(&mut self, class: Class) {
        self.component.set(Property::raw(
            "CLASS",
            match class {
                Class::Public => "PUBLIC",
                Class::Private => "PRIVATE",
                Class::Confidential => "CONFIDENTIAL",
            },
        ));
    }

    /// Gives it these categories.
    pub fn set_categories(&mut self, names: &[&str]) {
        set_categories(&mut self.component, names);
    }

    /// Says how important it is, 1 to 9.
    pub fn set_priority(&mut self, priority: Option<u8>) {
        match priority {
            Some(priority) => {
                let priority = priority.clamp(1, 9).to_string();
                self.component.set(Property::raw("PRIORITY", priority));
            }
            None => self.component.remove("PRIORITY"),
        }
    }

    /// Says who holds it; `None` when nobody is invited any more.
    pub fn set_organizer(&mut self, organizer: Option<&Organizer>) {
        match organizer {
            Some(organizer) if self.organizer().as_ref() == Some(organizer) => {}
            Some(organizer) => self.component.set(organizer.to_property()),
            None => self.component.remove("ORGANIZER"),
        }
    }

    /// Says who is invited. Who was there before keeps everything that is said of them and is not in
    /// [`Attendee`].
    pub fn set_attendees(&mut self, people: &[Attendee]) {
        let mut before = std::collections::HashMap::new();
        for property in self.component.all("ATTENDEE") {
            let key = Attendee::read(property).address.key();
            before.entry(key).or_insert_with(|| property.clone());
        }
        let properties = people
            .iter()
            .map(|person| person.to_property(before.get(&person.address.key())))
            .collect();
        self.component.replace_all("ATTENDEE", properties);
    }

    /// Writes down what `who` answered. `false` when they are not invited.
    pub fn set_answer(&mut self, who: &Address, answer: Answer) -> bool {
        let mut is_found = false;
        for property in self.component.properties_mut() {
            if property.is("ATTENDEE") {
                let mut person = Attendee::read(property);
                if person.address.is_same(who) {
                    person.answer = answer;
                    person.asks &= answer == Answer::NeedsAction;
                    *property = person.to_property(Some(property));
                    is_found = true;
                }
            }
        }
        is_found
    }

    /// Asks everybody again, the organiser aside: the time is another one, and what they answered was about the old one
    /// (RFC 5546 3.2.2.1). What they wrote with it goes too. To be saved as well as sent, as both have to say the same.
    pub fn ask_again(&mut self) {
        let organizer = self.organizer();
        let mut people = self.attendees();
        for person in &mut people {
            let holds = organizer.as_ref();
            if !holds.is_some_and(|holds| holds.address.is_same(&person.address)) {
                person.answer = Answer::NeedsAction;
                person.asks = true;
                person.comment.clear();
            }
        }
        self.set_attendees(&people);
    }

    /// Whether its organiser takes another time that somebody proposes. Exchange says when not
    /// (`X-MICROSOFT-DISALLOW-COUNTER`); nobody else says anything.
    #[must_use]
    pub fn takes_proposals(&self) -> bool {
        let says_no = |property: &Property| property.value().trim().eq_ignore_ascii_case("TRUE");
        !self
            .component
            .all("X-MICROSOFT-DISALLOW-COUNTER")
            .any(says_no)
    }

    /// Adds a link to a file.
    pub fn attach_link(&mut self, link: &url::Url, name: &str) {
        let property = Property::raw("ATTACH", link.as_str()).with("FILENAME", name);
        self.component.push(property);
    }

    /// Puts a file into the event. Many servers take only small ones; most want a link.
    pub fn attach_file(&mut self, bytes: &[u8], name: &str, media_type: &str) {
        let property = Property::raw("ATTACH", STANDARD.encode(bytes))
            .with("FMTTYPE", media_type)
            .with("ENCODING", "BASE64")
            .with("VALUE", "BINARY")
            .with("FILENAME", name);
        self.component.push(property);
    }

    /// Takes out the attachments for which `is_kept` says no.
    pub fn retain_attachments(&mut self, mut is_kept: impl FnMut(Attachment<'_>) -> bool) {
        self.component
            .properties_mut()
            .retain(|property| !property.is("ATTACH") || is_kept(Attachment(property)));
    }

    /// Reminds at these times by showing its name, and no more in any other way that is shown. A reminder that is
    /// there already stays as it is, with its sound and with what other programs keep in it; so do mails the
    /// server sends.
    pub fn set_reminders(&mut self, triggers: &[Trigger]) {
        let mut wanted = triggers.to_vec();
        self.component.components_mut().retain(|component| {
            if !component.is("VALARM") {
                return true;
            }
            let Some(alarm) = Alarm::read(component) else {
                return true;
            };
            if alarm.action == alarm::AlarmAction::Mail {
                return true;
            }
            match wanted.iter().position(|trigger| *trigger == alarm.trigger) {
                Some(at) if alarm.is_shown() => {
                    wanted.remove(at);
                    true
                }
                _ => false,
            }
        });
        let name = self.summary();
        self.component.components_mut().extend(
            wanted
                .into_iter()
                .map(|trigger| alarm::component(trigger, &name)),
        );
        // Apple's word for "the calendar's usual reminder is not wanted here", or is.
        self.component.remove("X-APPLE-DEFAULT-ALARM");
    }

    /// Closes the reminders that were to come up to `at`, so that no other device shows them again.
    pub fn acknowledge(&mut self, at: Timestamp) {
        let at = CalendarTime::from_moment(at).value();
        for component in self.component.components_mut() {
            if component.is("VALARM") {
                component.remove("X-MOZ-LASTACK");
                component.set(Property::raw("ACKNOWLEDGED", &at));
            }
        }
    }

    /// Writes down when it was changed on this computer. For somebody else's meeting, of which only what is one's own
    /// was changed: `DTSTAMP` has to stay the organiser's, or their next message would look older than it.
    pub fn set_modified(&mut self, now: Timestamp) {
        let now = CalendarTime::from_moment(now).value();
        self.component.set(Property::raw("LAST-MODIFIED", now));
    }

    /// Writes down that one's own event was changed. `is_news` when others have to hear of it: another time, another place
    /// (RFC 5546 2.1.4).
    pub fn touch(&mut self, now: Timestamp, is_news: bool) {
        let now = CalendarTime::from_moment(now).value();
        for name in ["DTSTAMP", "LAST-MODIFIED"] {
            self.component.set(Property::raw(name, &now));
        }
        if is_news {
            let next = self.sequence().saturating_add(1);
            self.set_sequence(next);
        }
    }

    pub(crate) fn set_sequence(&mut self, sequence: u32) {
        self.component
            .set(Property::raw("SEQUENCE", sequence.to_string()));
    }
}

/// The names in every `CATEGORIES`, each once.
pub(crate) fn categories(component: &Component) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    component
        .all("CATEGORIES")
        .flat_map(|property| text::list(property.value()))
        .filter(|name| seen.insert(name.clone()))
        .collect()
}

pub(crate) fn set_categories(component: &mut Component, names: &[&str]) {
    if categories(component) == names {
        return;
    }
    let list: Vec<String> = names.iter().map(|name| text::escape(name)).collect();
    if list.is_empty() {
        component.remove("CATEGORIES");
    } else {
        component.set(Property::raw("CATEGORIES", list.join(",")));
    }
}
