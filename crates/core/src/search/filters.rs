//! The filters over the results. There is one truth, the text of the search: a filter that is typed
//! sets the pill, and a pill that is clicked changes the text.

use jiff::ToSpan as _;
use jiff::civil::Date;
use my_mail_model::Day;
use my_mail_search::{
    Calendar, DateOrder, Filter, Item, LocalQuery, Places, Query, State, Term, Text, Unit, Weekday,
    When,
};

/// A filter over the results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SearchFilter {
    /// "From".
    From,
    /// "Date".
    Date,
    /// "Folder".
    Folder,
    /// "Unread".
    Unread,
    /// "Flagged".
    Flagged,
    /// "Has files".
    Files,
}

impl SearchFilter {
    /// All of them, in the order they stand in.
    pub const ALL: [Self; 6] = [
        Self::From,
        Self::Date,
        Self::Folder,
        Self::Unread,
        Self::Flagged,
        Self::Files,
    ];

    /// The filter an item sets. One that is excluded ("-is:read") sets none but its opposite.
    fn of(item: &Item) -> Option<Self> {
        let Term::Filter(filter) = item.term() else {
            return None;
        };
        if item.is_excluded() {
            return matches!(filter, Filter::Is(State::Read)).then_some(Self::Unread);
        }
        match filter {
            Filter::From(_) => Some(Self::From),
            Filter::Before(_) | Filter::After(_) | Filter::On(_) => Some(Self::Date),
            Filter::In(_) | Filter::Account(_) => Some(Self::Folder),
            Filter::Is(State::Unread) => Some(Self::Unread),
            Filter::Is(State::Flagged) => Some(Self::Flagged),
            Filter::HasAttachment => Some(Self::Files),
            _ => None,
        }
    }
}

/// What a filter is set to.
#[derive(Clone, PartialEq, Eq)]
pub enum FilterValue {
    /// From somebody, by their address or name.
    From(String),
    /// A time.
    Date(DateRange),
    /// In a folder; in the account with this address, where several have one of the name.
    Folder {
        /// The folder's name.
        name: String,
        /// The account's address.
        account: Option<String>,
    },
    /// Not read.
    Unread,
    /// Flagged.
    Flagged,
    /// With attachments.
    Files,
}

impl std::fmt::Debug for FilterValue {
    /// Without names and addresses.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::From(_) => "From",
            Self::Date(_) => "Date",
            Self::Folder { .. } => "Folder",
            Self::Unread => "Unread",
            Self::Flagged => "Flagged",
            Self::Files => "Files",
        })
    }
}

/// The times that can be chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateRange {
    /// "Today".
    Today,
    /// "Last 7 days".
    Last7Days,
    /// "Last 30 days".
    Last30Days,
    /// "This year".
    ThisYear,
    /// "Between two dates…", both days included, in either order.
    Between(Day, Day),
}

/// A filter that is set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetFilter {
    /// Which.
    pub filter: SearchFilter,
    /// To what; `None` when it was typed in a way that none of the choices has ("before:2024", two
    /// people). [`SetFilter::typed`] has it then.
    pub value: Option<FilterValue>,
    /// The values as they were typed, in order.
    pub typed: Vec<String>,
}

/// The filters set in a search, in the order of [`SearchFilter::ALL`].
#[must_use]
pub fn filters_set(text: &str, order: DateOrder) -> Vec<SetFilter> {
    let query = Query::parse_with(text, order);
    let set = SearchFilter::ALL.into_iter().filter_map(|filter| {
        let items: Vec<&Item> = query
            .items()
            .iter()
            .filter(|item| SearchFilter::of(item) == Some(filter))
            .collect();
        if items.is_empty() {
            return None;
        }
        let terms: Vec<&Filter> = items
            .iter()
            .filter_map(|item| match item.term() {
                Term::Filter(filter) => Some(filter),
                _ => None,
            })
            .collect();
        Some(SetFilter {
            filter,
            value: value(filter, &terms),
            typed: terms.iter().map(|filter| written(filter)).collect(),
        })
    });
    set.collect()
}

/// The value of a filter as it was written, without its name and quotes.
fn written(filter: &Filter) -> String {
    match filter {
        Filter::From(text) | Filter::In(text) | Filter::Account(text) => text.as_str().to_owned(),
        // "before" and "after" say what the date is to it.
        Filter::Before(_) | Filter::After(_) => filter.to_string().replacen(':', " ", 1),
        Filter::On(when) => when.to_string(),
        _ => String::new(),
    }
    .replace('"', "")
}

fn value(filter: SearchFilter, terms: &[&Filter]) -> Option<FilterValue> {
    Some(match (filter, terms) {
        (SearchFilter::From, [Filter::From(who)]) => FilterValue::From(who.as_str().to_owned()),
        (SearchFilter::Date, [Filter::On(when)]) => FilterValue::Date(match when {
            When::Today => DateRange::Today,
            When::Past(7, Unit::Day) => DateRange::Last7Days,
            When::Past(30, Unit::Day) => DateRange::Last30Days,
            When::This(Unit::Year) => DateRange::ThisYear,
            When::Day(day) => DateRange::Between(from_date(*day)?, from_date(*day)?),
            _ => return None,
        }),
        (
            SearchFilter::Date,
            [
                Filter::After(When::Day(first)),
                Filter::Before(When::Day(end)),
            ]
            | [
                Filter::Before(When::Day(end)),
                Filter::After(When::Day(first)),
            ],
        ) => {
            let last = end.checked_sub(1.day()).ok()?;
            if last < *first {
                return None;
            }
            FilterValue::Date(DateRange::Between(from_date(*first)?, from_date(last)?))
        }
        (SearchFilter::Folder, [Filter::In(name)]) => FilterValue::Folder {
            name: name.as_str().to_owned(),
            account: None,
        },
        (
            SearchFilter::Folder,
            [Filter::In(name), Filter::Account(account)]
            | [Filter::Account(account), Filter::In(name)],
        ) => FilterValue::Folder {
            name: name.as_str().to_owned(),
            account: Some(account.as_str().to_owned()),
        },
        (SearchFilter::Unread, _) => FilterValue::Unread,
        (SearchFilter::Flagged, _) => FilterValue::Flagged,
        (SearchFilter::Files, _) => FilterValue::Files,
        _ => return None,
    })
}

/// The text with a filter set, in the place of what that filter was before.
#[must_use]
pub fn set_filter(text: &str, order: DateOrder, value: &FilterValue) -> String {
    let (filter, wanted) = match value {
        FilterValue::From(who) => (SearchFilter::From, vec![Filter::From(Text::exact(who))]),
        FilterValue::Date(range) => (SearchFilter::Date, dates(*range)),
        FilterValue::Folder { name, account } => {
            let folder = Filter::In(Text::exact(name));
            let account = account.as_deref().map(Text::exact).map(Filter::Account);
            (
                SearchFilter::Folder,
                std::iter::once(folder).chain(account).collect(),
            )
        }
        FilterValue::Unread => (SearchFilter::Unread, vec![Filter::Is(State::Unread)]),
        FilterValue::Flagged => (SearchFilter::Flagged, vec![Filter::Is(State::Flagged)]),
        FilterValue::Files => (SearchFilter::Files, vec![Filter::HasAttachment]),
    };
    wanted
        .iter()
        .fold(clear_filter(text, order, filter), |text, filter| {
            Query::parse_with(&text, order).with(filter)
        })
}

/// The text without a filter.
#[must_use]
pub fn clear_filter(text: &str, order: DateOrder, filter: SearchFilter) -> String {
    without(text, order, |item| SearchFilter::of(item) == Some(filter))
}

/// "Mail from Mara": everything from an address, in the place of the words that found it. The other
/// filters stay.
#[must_use]
pub fn mail_from(text: &str, order: DateOrder, address: &str) -> String {
    let text = without(text, order, |item| !matches!(item.term(), Term::Filter(_)));
    set_filter(&text, order, &FilterValue::From(address.to_owned()))
}

/// Whether a text searches for anything yet. "from:" and a lone quotation mark do not: they would
/// find every message, so the folder stays as it is.
#[must_use]
pub fn searches_for_anything(text: &str, order: DateOrder) -> bool {
    let query = Query::parse_with(text, order);
    let calendar = Calendar::system(Weekday::Monday);
    LocalQuery::new(&query, &Places::default(), &calendar).limits_anything()
}

fn without(text: &str, order: DateOrder, is_meant: impl Fn(&Item) -> bool) -> String {
    let mut text = text.to_owned();
    loop {
        let query = Query::parse_with(&text, order);
        // The last first: what is before it does not move.
        let Some(at) = query.items().iter().rposition(&is_meant) else {
            return text;
        };
        let shorter = query.without(at);
        if shorter.len() >= text.len() {
            return text;
        }
        text = shorter;
    }
}

fn dates(range: DateRange) -> Vec<Filter> {
    match range {
        DateRange::Today => vec![Filter::On(When::Today)],
        DateRange::Last7Days => vec![Filter::On(When::Past(7, Unit::Day))],
        DateRange::Last30Days => vec![Filter::On(When::Past(30, Unit::Day))],
        DateRange::ThisYear => vec![Filter::On(When::This(Unit::Year))],
        DateRange::Between(one, other) => {
            let (first, last) = (to_date(one.min(other)), to_date(one.max(other)));
            match (first, last) {
                (Some(first), Some(last)) if first == last => vec![Filter::On(When::Day(first))],
                (Some(first), Some(last)) => {
                    let mut dates = vec![Filter::After(When::Day(first))];
                    // After the last day of the calendar there is nothing to leave out.
                    if let Ok(end) = last.checked_add(1.day()) {
                        dates.push(Filter::Before(When::Day(end)));
                    }
                    dates
                }
                _ => Vec::new(),
            }
        }
    }
}

fn to_date(day: Day) -> Option<Date> {
    let (year, month, day) = day.date();
    Date::new(
        i16::try_from(year).ok()?,
        i8::try_from(month).ok()?,
        i8::try_from(day).ok()?,
    )
    .ok()
}

fn from_date(date: Date) -> Option<Day> {
    Day::new(
        u16::try_from(date.year()).ok()?,
        u8::try_from(date.month()).ok()?,
        u8::try_from(date.day()).ok()?,
    )
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const ORDER: DateOrder = DateOrder::DayFirst;

    fn day(year: u16, month: u8, day: u8) -> Day {
        Day::new(year, month, day).unwrap()
    }

    fn values() -> Vec<FilterValue> {
        vec![
            FilterValue::From("nadia@example.com".into()),
            FilterValue::Date(DateRange::Today),
            FilterValue::Date(DateRange::Last7Days),
            FilterValue::Date(DateRange::Last30Days),
            FilterValue::Date(DateRange::ThisYear),
            FilterValue::Date(DateRange::Between(day(2026, 12, 3), day(2026, 12, 31))),
            FilterValue::Date(DateRange::Between(day(2024, 2, 29), day(2024, 2, 29))),
            FilterValue::Folder {
                name: "Old projects".into(),
                account: None,
            },
            FilterValue::Folder {
                name: "Inbox".into(),
                account: Some("me@example.com".into()),
            },
            FilterValue::Unread,
            FilterValue::Flagged,
            FilterValue::Files,
        ]
    }

    #[test]
    fn what_is_set_is_read_back_and_cleared() {
        for order in [DateOrder::DayFirst, DateOrder::MonthFirst] {
            for value in values() {
                let text = set_filter("budget", order, &value);
                let set = filters_set(&text, order);
                assert_eq!(set.len(), 1, "{text}");
                assert_eq!(set[0].value.as_ref(), Some(&value), "{text}");
                assert_eq!(clear_filter(&text, order, set[0].filter), "budget");
            }
        }
    }

    #[test]
    fn a_filter_takes_the_place_of_itself_only() {
        let mut text = "budget".to_owned();
        for value in values() {
            text = set_filter(&text, ORDER, &value);
        }
        let set = filters_set(&text, ORDER);
        let kinds: Vec<_> = set.iter().map(|set| set.filter).collect();
        assert_eq!(kinds, SearchFilter::ALL);
        assert_eq!(
            set[1].value,
            Some(FilterValue::Date(DateRange::Between(
                day(2024, 2, 29),
                day(2024, 2, 29)
            )))
        );
        for filter in SearchFilter::ALL {
            text = clear_filter(&text, ORDER, filter);
        }
        assert_eq!(text, "budget");
    }

    #[test]
    fn typed_filters_set_the_same_ones() {
        let typed = |text: &str| {
            filters_set(text, ORDER)
                .into_iter()
                .map(|set| (set.filter, set.value.is_some(), set.typed.join("|")))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            typed("from:nadia budget -is:read"),
            [
                (SearchFilter::From, true, "nadia".to_owned()),
                (SearchFilter::Unread, true, String::new())
            ]
        );
        assert_eq!(
            typed("from:nadia from:omar"),
            [(SearchFilter::From, false, "nadia|omar".to_owned())]
        );
        assert_eq!(
            typed("before:2024 in:\"old projects\""),
            [
                (SearchFilter::Date, false, "before 2024".to_owned()),
                (SearchFilter::Folder, true, "old projects".to_owned())
            ]
        );
        assert_eq!(
            typed("on:\"last 7 days\" account:work"),
            [
                (SearchFilter::Date, true, "last 7 days".to_owned()),
                (SearchFilter::Folder, false, "work".to_owned())
            ]
        );
        assert_eq!(typed("after:2026-12-05 before:2026-12-05").len(), 1);
        assert!(!typed("after:2026-12-05 before:2026-12-05")[0].1);
        for text in ["", "budget", "-from:nadia", "is:read", "-has:attachment"] {
            assert_eq!(typed(text), [], "{text}");
        }
    }

    #[test]
    fn two_dates_can_come_in_either_order() {
        let (one, other) = (day(2026, 12, 9), day(2026, 12, 3));
        let text = set_filter(
            "",
            ORDER,
            &FilterValue::Date(DateRange::Between(one, other)),
        );
        assert_eq!(text, "after:2026-12-03 before:2026-12-10");
    }

    #[test]
    fn mail_from_somebody_drops_the_words() {
        assert_eq!(
            mail_from(
                "mara is:unread \"release notes\"",
                ORDER,
                "mara@example.com"
            ),
            "is:unread from:\"mara@example.com\""
        );
        assert_eq!(
            mail_from("from:nadia", ORDER, "mara@example.com"),
            "from:\"mara@example.com\""
        );
    }

    #[test]
    fn a_phrase_that_is_open_does_not_swallow_a_filter() {
        let text = set_filter("\"release no", ORDER, &FilterValue::Unread);
        assert_eq!(text, "\"release no\" is:unread");
    }

    #[test]
    fn debug_names_nobody() {
        let text = format!("{:?}", FilterValue::From("nadia@example.com".into()));
        assert_eq!(text, "From");
    }

    proptest! {
        #[test]
        fn any_text_can_be_filtered(text in ".{0,60}", at in 0_usize..12) {
            let value = values().swap_remove(at);
            let set = set_filter(&text, ORDER, &value);
            for filter in SearchFilter::ALL {
                let cleared = clear_filter(&set, ORDER, filter);
                prop_assert!(!filters_set(&cleared, ORDER).iter().any(|set| set.filter == filter));
            }
        }
    }

    #[test]
    fn an_unfinished_filter_searches_for_nothing() {
        for text in ["", "   ", "from:", "\"", "...", "from: in:"] {
            assert!(!searches_for_anything(text, DateOrder::DayFirst), "{text}");
        }
        for text in [
            "b",
            "from:nadia",
            "in:inbox",
            "is:unread",
            "budget from:",
            "-budget",
        ] {
            assert!(searches_for_anything(text, DateOrder::DayFirst), "{text}");
        }
    }
}
