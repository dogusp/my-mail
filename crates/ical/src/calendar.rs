//! A calendar file or resource (`VCALENDAR`): its events by the names they have, its time zones, and everything else
//! in it kept as it is.

use std::collections::HashMap;
use std::sync::Arc;

use jiff::civil::Date;
use jiff::tz::TimeZone;

use crate::content::{Component, Document, Property, Writer};
use crate::error::ReadError;
use crate::event::Event;
use crate::series::{Budget, Expansion, Series, Window};
use crate::time::CalendarTime;
use crate::zone::Zones;

/// How my-mail calls itself in what it writes (RFC 5545 3.7.3).
pub(crate) const PRODUCT: &str = "-//my-mail//my-mail//EN";

/// What is around the events of a file.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Shell {
    properties: Vec<Property>,
    pub(crate) zones: Zones,
}

impl Shell {
    /// The same calendar with the zones of `came` too. With it: which of those have another name in it now, because this
    /// calendar has another zone of that name.
    pub(crate) fn with_zones_of(&self, came: &Self) -> (Self, HashMap<String, String>) {
        let (zones, renamed) = self.zones.with(&came.zones);
        let shell = Self {
            properties: self.properties.clone(),
            zones,
        };
        (shell, renamed)
    }

    /// The end of a rule as RFC 5545 wants it: in UTC for a series with a zone. Where nobody knows the zone it is the user's
    /// own, which can be another one tomorrow: then it stays on that clock.
    pub(crate) fn end_of_rule(&self, until: &CalendarTime, own: &TimeZone) -> CalendarTime {
        match until {
            CalendarTime::Zoned(at, name)
                if self.zones.find(name, own).1 == crate::ZoneSource::Unknown =>
            {
                CalendarTime::Floating(*at)
            }
            CalendarTime::Zoned(..) => self
                .zones
                .moment(until, own)
                .map_or_else(|| until.clone(), CalendarTime::from_moment),
            other => other.clone(),
        }
    }
}

/// What a calendar file says.
#[derive(Debug, Clone, PartialEq)]
pub struct Calendar {
    shell: Arc<Shell>,
    /// Its events, in the order of the file.
    pub series: Vec<Series>,
    /// Tasks, journals, free times and whatever else is in it.
    pub others: Vec<Component>,
    /// Lines that are no property and were left out.
    left_out: usize,
    /// The file ends in the middle.
    is_cut: bool,
}

impl Default for Calendar {
    fn default() -> Self {
        Self::new()
    }
}

impl Calendar {
    /// An empty one.
    #[must_use]
    pub fn new() -> Self {
        Self {
            shell: Arc::new(Shell {
                properties: vec![
                    Property::raw("VERSION", "2.0"),
                    Property::raw("PRODID", PRODUCT),
                ],
                zones: Zones::default(),
            }),
            series: Vec::new(),
            others: Vec::new(),
            left_out: 0,
            is_cut: false,
        }
    }

    pub(crate) fn of(series: Series) -> Self {
        let mut calendar = Self::new();
        calendar.shell = if series.shell.properties.is_empty() {
            Arc::new(Shell {
                properties: calendar.shell.properties.clone(),
                zones: series.shell.zones.clone(),
            })
        } else {
            Arc::clone(&series.shell)
        };
        calendar.series.push(series);
        calendar
    }

    /// Reads a file. One with several calendars in it, as some programs export, is read as one.
    ///
    /// # Errors
    /// When it is too large, or no calendar at all.
    pub fn read(bytes: &[u8]) -> Result<Self, ReadError> {
        let document = Document::read(bytes)?;
        let mut around: Option<Component> = None;
        for component in document.components {
            if !component.is("VCALENDAR") {
                continue;
            }
            match &mut around {
                None => around = Some(component),
                Some(around) => {
                    let mut component = component;
                    around.components_mut().append(component.components_mut());
                }
            }
        }
        let mut around = around.ok_or(ReadError::NoCalendar)?;
        let mut components = std::mem::take(around.components_mut());
        let shell = Arc::new(Shell {
            zones: Zones::take_from(&mut components),
            properties: std::mem::take(around.properties_mut()),
        });
        let (events, others): (Vec<_>, Vec<_>) = components
            .into_iter()
            .partition(|component| component.is("VEVENT"));
        Ok(Self {
            series: group(events, &shell),
            shell,
            others,
            left_out: document.left_out,
            is_cut: document.is_cut,
        })
    }

    /// How many lines could not be read and are not in what is written again.
    #[must_use]
    pub const fn left_out(&self) -> usize {
        self.left_out
    }

    /// Whether the file ends in the middle of something: it was not received whole.
    #[must_use]
    pub const fn is_cut(&self) -> bool {
        self.is_cut
    }

    /// The properties of the calendar itself.
    #[must_use]
    pub fn properties(&self) -> &[Property] {
        &self.shell.properties
    }

    fn property(&self, name: &str) -> Option<&Property> {
        self.properties().iter().find(|property| property.is(name))
    }

    /// Its name, where the file has one (`NAME`, `X-WR-CALNAME`).
    #[must_use]
    pub fn name(&self) -> Option<String> {
        self.property("NAME")
            .or_else(|| self.property("X-WR-CALNAME"))
            .map(Property::as_text)
            .filter(|name| !name.trim().is_empty())
    }

    /// Its colour as it is written (`COLOR`, `X-APPLE-CALENDAR-COLOR`).
    #[must_use]
    pub fn colour(&self) -> Option<&str> {
        self.property("COLOR")
            .or_else(|| self.property("X-APPLE-CALENDAR-COLOR"))
            .map(Property::value)
    }

    /// What is to be done with it when it came by mail (`METHOD`).
    #[must_use]
    pub fn method(&self) -> Option<&str> {
        self.property("METHOD")
            .map(|property| property.value().trim())
            .filter(|method| !method.is_empty())
    }

    /// The occurrences of all its events in `window`. However many there are and whatever their rules are, it takes no longer
    /// than one [`Budget`] allows.
    pub fn expand<'a>(
        &'a self,
        window: &'a Window,
    ) -> impl Iterator<Item = (&'a Series, Expansion)> + 'a {
        let mut budget = Budget::new();
        self.series
            .iter()
            .map(move |series| (series, series.expand_within(window, &mut budget)))
    }

    /// Its time zones.
    #[must_use]
    pub fn zones(&self) -> &Zones {
        &self.shell.zones
    }

    /// The same as it is kept on a server: without what it was sent for (RFC 4791 4.1 allows no `METHOD`).
    #[must_use]
    pub fn without_method(mut self) -> Self {
        self.set_method(None);
        self
    }

    /// Leaves out what a calendar says of itself, as its name: it is not for those a message goes to. Its zones become what
    /// `clean` leaves of them.
    pub(crate) fn keep_only_zones(&mut self, clean: impl Fn(&mut Component)) {
        let mut shell = Shell::clone(&self.shell);
        shell.properties.clone_from(&Self::new().shell.properties);
        shell.zones.clean(clean);
        self.replace_shell(shell);
    }

    fn replace_shell(&mut self, shell: Shell) {
        self.shell = Arc::new(shell);
        for series in &mut self.series {
            series.shell = Arc::clone(&self.shell);
        }
    }

    pub(crate) fn set_method(&mut self, method: Option<&str>) {
        let mut shell = Shell::clone(&self.shell);
        shell.properties.retain(|property| !property.is("METHOD"));
        shell
            .properties
            .extend(method.map(|method| Property::raw("METHOD", method)));
        self.replace_shell(shell);
    }

    /// Writes it as a file, with the description of every time zone it names (RFC 5545 3.6.5).
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut out = Writer::default();
        out.begin("VCALENDAR");
        // Both have to be there, and the version comes first for programs that look at the first lines only.
        for (name, value) in [("VERSION", "2.0"), ("PRODID", PRODUCT)] {
            match self.property(name) {
                Some(property) => out.property(property),
                None => out.property(&Property::raw(name, value)),
            }
        }
        for property in self.properties() {
            if !property.is("VERSION") && !property.is("PRODID") {
                out.property(property);
            }
        }
        for zone in self.needed_zones() {
            zone.write(&mut out);
        }
        for event in self.series.iter().flat_map(Series::events) {
            event.component.write(&mut out);
        }
        for component in &self.others {
            component.write(&mut out);
        }
        out.end("VCALENDAR");
        out.into_text()
    }

    /// The zones that are named, each with the year of the first time in it. The ones of the file itself stay even
    /// when nothing names them, but not those of a file only a part of which is written.
    fn needed_zones(&self) -> Vec<Component> {
        let mut named: HashMap<String, (Date, &Zones)> = HashMap::new();
        for series in &self.series {
            for event in series.events() {
                collect_zones(&event.component, &series.shell.zones, &mut named);
            }
        }
        for component in &self.others {
            collect_zones(component, &self.shell.zones, &mut named);
        }
        let mut sorted: Vec<_> = named.into_iter().collect();
        sorted.sort_unstable_by(|(name, _), (other, _)| name.cmp(other));
        sorted
            .into_iter()
            .filter_map(|(name, (since, zones))| zones.definition(&name, since))
            .collect()
    }
}

/// Finds every zone a component names.
pub(crate) fn collect_zones<'a>(
    component: &Component,
    zones: &'a Zones,
    named: &mut HashMap<String, (Date, &'a Zones)>,
) {
    for property in component.properties() {
        let Some(zone) = property.parameter("TZID") else {
            continue;
        };
        let Some(time) = CalendarTime::parse(
            property
                .value()
                .split([',', '/'])
                .next()
                .unwrap_or_default(),
            Some(&zone),
        ) else {
            continue;
        };
        let day = time.date();
        named
            .entry(zones.name_of(&zone).to_owned())
            .and_modify(|(since, _)| *since = day.min(*since))
            .or_insert((day, zones));
    }
    for inside in component.components() {
        collect_zones(inside, zones, named);
    }
}

/// Puts the events of one name together.
fn group(events: Vec<Component>, shell: &Arc<Shell>) -> Vec<Series> {
    let mut all: Vec<Series> = Vec::new();
    let mut by_uid: HashMap<String, usize> = HashMap::new();
    for component in events {
        let event = Event::from_component(component);
        let uid = event.uid();
        let is_change = event.occurrence().is_some();
        // Events without a name have nothing to do with one another, but a changed one belongs to the one before it:
        // nothing else can be meant.
        let known = by_uid
            .get(&uid)
            .copied()
            .filter(|_| is_change || !uid.is_empty());
        let at = known.unwrap_or_else(|| {
            all.push(Series {
                shell: Arc::clone(shell),
                master: None,
                changed: Vec::new(),
            });
            by_uid.insert(uid, all.len() - 1);
            all.len() - 1
        });
        let series = &mut all[at];
        if is_change {
            series.changed.push(event);
            continue;
        }
        let version = |event: &Event| (event.sequence(), event.stamp());
        // The same event twice: the newer one counts. Exports of several calendars have that.
        match &series.master {
            Some(there) if version(there) >= version(&event) => {}
            _ => series.master = Some(event),
        }
    }
    all
}
