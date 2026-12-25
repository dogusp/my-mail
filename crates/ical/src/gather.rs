//! Many events of many texts as one calendar file.
//!
//! A server gives each event as a file of its own, with the time zones it names. In one file every zone is described once, and
//! **a name means the same everywhere in it**: where two events mean different zones by one name, or one of them doesn't describe its own,
//! the second gets another name. By a name that IANA or Windows has, all mean the same.

use std::collections::{HashMap, HashSet};

use jiff::civil::Date;

use crate::calendar::{Calendar, PRODUCT, collect_zones};
use crate::content::{Component, Property, Writer};
use crate::zone::{Zones, by_database};

/// What is around the events of a file that is being written. The events themselves are not kept, so there can be any number of them.
///
/// [`Gathering::add`] gives the text of each event; the file is [`Gathering::head`], which is known only after the last of them, then those
/// texts, then [`Gathering::END`].
#[derive(Debug)]
pub struct Gathering {
    name: String,
    zones: Zones,
    /// The zones that are named, each with the first day that is given in it.
    since: HashMap<String, Date>,
    /// What a zone is called in the file, by its name and its description where it was.
    names: HashMap<(String, Option<String>), String>,
    taken: HashSet<String>,
    /// The number the next one gets that has a name which is taken.
    numbers: HashMap<String, u32>,
}

impl Gathering {
    /// What stands after the last event.
    pub const END: &'static str = "END:VCALENDAR\r\n";

    /// A calendar that is called `name`; one with an empty name has none.
    #[must_use]
    pub fn new(name: &str) -> Self {
        Self {
            name: name.trim().to_owned(),
            zones: Zones::default(),
            since: HashMap::new(),
            names: HashMap::new(),
            taken: HashSet::new(),
            numbers: HashMap::new(),
        }
    }

    /// The events of `calendar`, and whatever else is in it, as they stand in the file; and how many events those are.
    pub fn add(&mut self, calendar: &Calendar) -> (String, usize) {
        let mut out = Writer::default();
        let mut count = 0;
        for series in &calendar.series {
            let zones = series.zones();
            for event in series.events() {
                self.component(&event.component, zones, &mut out);
                count += 1;
            }
        }
        for other in &calendar.others {
            self.component(other, calendar.zones(), &mut out);
        }
        (out.into_text(), count)
    }

    fn component(&mut self, component: &Component, zones: &Zones, out: &mut Writer) {
        let mut named = HashMap::new();
        collect_zones(component, zones, &mut named);
        let mut renamed = HashMap::new();
        for (name, (day, _)) in named {
            let new = self.zone(&name, zones);
            self.since
                .entry(new.clone())
                .and_modify(|since| *since = day.min(*since))
                .or_insert(day);
            if new != name {
                renamed.insert(name, new);
            }
        }
        if renamed.is_empty() {
            component.write(out);
        } else {
            let mut component = component.clone();
            rename(&mut component, zones, &renamed);
            component.write(out);
        }
    }

    /// What the zone is called here that `zones` means by `name`.
    fn zone(&mut self, name: &str, zones: &Zones) -> String {
        let described = zones.description(name);
        if by_database(name).is_some() {
            if let Some(described) = described {
                self.zones.describe(name, described);
            }
            self.taken.insert(name.to_owned());
            return name.to_owned();
        }
        let key = (name.to_owned(), described.map(Component::to_text));
        if let Some(known) = self.names.get(&key) {
            return known.clone();
        }
        let mut new = name.to_owned();
        while self.taken.contains(&new) {
            let number = self.numbers.entry(name.to_owned()).or_insert(1);
            *number += 1;
            new = format!("{name} ({number})");
        }
        self.taken.insert(new.clone());
        if let Some(described) = described {
            self.zones.describe(&new, described);
        }
        self.names.insert(key, new.clone());
        new
    }

    /// What stands before the first event: what the calendar is called, and its zones.
    #[must_use]
    pub fn head(&self) -> String {
        let mut out = Writer::default();
        out.begin("VCALENDAR");
        out.property(&Property::raw("VERSION", "2.0"));
        out.property(&Property::raw("PRODID", PRODUCT));
        out.property(&Property::raw("CALSCALE", "GREGORIAN"));
        if !self.name.is_empty() {
            // The first is the standard's (RFC 7986), the second what most programs read.
            for property in ["NAME", "X-WR-CALNAME"] {
                out.property(&Property::text(property, &self.name));
            }
        }
        let mut sorted: Vec<_> = self.since.iter().collect();
        sorted.sort_unstable();
        for (name, since) in sorted {
            if let Some(zone) = self.zones.definition(name, *since) {
                zone.write(&mut out);
            }
        }
        out.into_text()
    }
}

/// Gives the zones their new names, wherever a time is in one of them.
fn rename(component: &mut Component, zones: &Zones, renamed: &HashMap<String, String>) {
    for property in component.properties_mut() {
        let new = property
            .parameter("TZID")
            .and_then(|name| renamed.get(zones.name_of(&name)));
        if let Some(new) = new {
            property.set_parameter("TZID", Some(new));
        }
    }
    for inside in component.components_mut() {
        rename(inside, zones, renamed);
    }
}
