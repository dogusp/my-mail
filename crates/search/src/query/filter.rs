//! The filters of the search box: their names, their values, and how those are read and written.

use std::fmt;

use crate::dates::{DateOrder, When, could_become_date};

/// The kinds of filter, each with the name it is written with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FilterKey {
    /// `from:`, who a message is from.
    From,
    /// `to:`, who is on its To line.
    To,
    /// `cc:`, who is on its Cc line.
    Cc,
    /// `subject:`, words of the subject.
    Subject,
    /// `attachment:`, words of an attachment's name.
    Attachment,
    /// `has:`, only `has:attachment`.
    Has,
    /// `is:`, read, unread or flagged.
    Is,
    /// `in:`, the folder.
    In,
    /// `account:`, the account by its name or address.
    Account,
    /// `category:`, the name of a category.
    Category,
    /// `before:`, received earlier than the date.
    Before,
    /// `after:`, received on the date or later.
    After,
    /// `on:`, received on the date.
    On,
    /// `larger:`, more than a size.
    Larger,
    /// `smaller:`, less than a size.
    Smaller,
}

/// Every name a filter is known by, the ones of Outlook and Gmail included. The first of each key is
/// how it is written and offered.
const NAMES: [(&str, FilterKey); 33] = [
    ("from", FilterKey::From),
    ("to", FilterKey::To),
    ("cc", FilterKey::Cc),
    ("subject", FilterKey::Subject),
    ("has", FilterKey::Has),
    ("is", FilterKey::Is),
    ("in", FilterKey::In),
    ("account", FilterKey::Account),
    ("category", FilterKey::Category),
    ("before", FilterKey::Before),
    ("after", FilterKey::After),
    ("on", FilterKey::On),
    ("larger", FilterKey::Larger),
    ("smaller", FilterKey::Smaller),
    ("attachment", FilterKey::Attachment),
    ("attachments", FilterKey::Attachment),
    ("filename", FilterKey::Attachment),
    ("hasattachment", FilterKey::Has),
    ("hasattachments", FilterKey::Has),
    ("folder", FilterKey::In),
    ("label", FilterKey::Category),
    ("older", FilterKey::Before),
    ("older_than", FilterKey::Before),
    ("until", FilterKey::Before),
    ("newer", FilterKey::After),
    ("newer_than", FilterKey::After),
    ("since", FilterKey::After),
    ("date", FilterKey::On),
    ("received", FilterKey::On),
    ("sent", FilterKey::On),
    ("size", FilterKey::Larger),
    ("larger_than", FilterKey::Larger),
    ("smaller_than", FilterKey::Smaller),
];

impl FilterKey {
    /// Every filter, in the order they are offered.
    pub const ALL: [Self; 15] = [
        Self::From,
        Self::To,
        Self::Cc,
        Self::Subject,
        Self::Has,
        Self::Is,
        Self::In,
        Self::Account,
        Self::Category,
        Self::Before,
        Self::After,
        Self::On,
        Self::Larger,
        Self::Smaller,
        Self::Attachment,
    ];

    /// Its name, without the colon.
    #[must_use]
    pub fn name(self) -> &'static str {
        NAMES
            .iter()
            .find(|(_, key)| *key == self)
            .map_or("", |(name, _)| name)
    }

    /// The filter with this name, in any case.
    pub(crate) fn named(name: &str) -> Option<Self> {
        NAMES
            .iter()
            .find(|(known, _)| known.eq_ignore_ascii_case(name))
            .map(|(_, key)| *key)
    }

    /// Whether its value is a date, which may be several words without quotes.
    pub(crate) const fn takes_date(self) -> bool {
        matches!(self, Self::Before | Self::After | Self::On)
    }
}

/// A piece of text in a query, and how it was written.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Text {
    value: String,
    form: Form,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Form {
    /// One word as it is.
    Bare,
    /// In quotes.
    Quoted,
    /// In quotes that are not closed yet; always the end of the query.
    Open,
}

impl Text {
    pub(crate) fn new(value: impl Into<String>, form: Form) -> Self {
        Self {
            value: value.into(),
            form,
        }
    }

    /// Exactly this text, as if it was typed in quotes.
    #[must_use]
    pub fn exact(value: &str) -> Self {
        Self::new(value, Form::Quoted)
    }

    /// The text, without quotes.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.value
    }

    /// Whether its last word stands for itself only. A word without quotes, and one still being
    /// typed, also finds the words that begin with it.
    #[must_use]
    pub const fn is_exact(&self) -> bool {
        matches!(self.form, Form::Quoted)
    }
}

impl fmt::Display for Text {
    /// As it is typed.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.form {
            Form::Bare => f.write_str(&self.value),
            Form::Quoted | Form::Open => {
                let quoted = self.value.replace('"', "\"\"");
                let end = if self.form == Form::Open { "" } else { "\"" };
                write!(f, "\"{quoted}{end}")
            }
        }
    }
}

impl fmt::Debug for Text {
    /// Redacted: what someone searches for is private.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Text({:?}, <redacted>)", self.form)
    }
}

/// What a message `is:`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum State {
    /// Read.
    Read,
    /// Not read.
    Unread,
    /// Flagged for follow-up and not complete.
    Flagged,
}

/// A filter with a value that makes sense.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Filter {
    /// Who it is from.
    From(Text),
    /// Who is on the To line.
    To(Text),
    /// Who is on the Cc line.
    Cc(Text),
    /// Words of the subject.
    Subject(Text),
    /// Words of an attachment's name.
    Attachment(Text),
    /// It has attachments.
    HasAttachment,
    /// Read, unread, flagged.
    Is(State),
    /// In a folder.
    In(Text),
    /// In an account.
    Account(Text),
    /// In a category.
    Category(Text),
    /// Received before the date begins.
    Before(When),
    /// Received when the date begins or later.
    After(When),
    /// Received on the date.
    On(When),
    /// Larger than so many bytes.
    Larger(u64),
    /// Smaller than so many bytes.
    Smaller(u64),
}

impl Filter {
    /// Which filter it is.
    #[must_use]
    pub const fn key(&self) -> FilterKey {
        match self {
            Self::From(_) => FilterKey::From,
            Self::To(_) => FilterKey::To,
            Self::Cc(_) => FilterKey::Cc,
            Self::Subject(_) => FilterKey::Subject,
            Self::Attachment(_) => FilterKey::Attachment,
            Self::HasAttachment => FilterKey::Has,
            Self::Is(_) => FilterKey::Is,
            Self::In(_) => FilterKey::In,
            Self::Account(_) => FilterKey::Account,
            Self::Category(_) => FilterKey::Category,
            Self::Before(_) => FilterKey::Before,
            Self::After(_) => FilterKey::After,
            Self::On(_) => FilterKey::On,
            Self::Larger(_) => FilterKey::Larger,
            Self::Smaller(_) => FilterKey::Smaller,
        }
    }

    /// Reads a filter's value; `None` when it makes no sense (yet).
    pub(crate) fn read(key: FilterKey, value: Text, order: DateOrder) -> Option<Self> {
        if value.as_str().trim().is_empty() {
            return None;
        }
        Some(match key {
            FilterKey::From => Self::From(value),
            FilterKey::To => Self::To(value),
            FilterKey::Cc => Self::Cc(value),
            FilterKey::Subject => Self::Subject(value),
            FilterKey::Attachment => Self::Attachment(value),
            FilterKey::In => Self::In(value),
            FilterKey::Account => Self::Account(value),
            FilterKey::Category => Self::Category(value),
            FilterKey::Has => word(HAS, &value)?.clone(),
            FilterKey::Is => word(IS, &value)?.clone(),
            FilterKey::Before => Self::Before(When::parse(value.as_str(), order)?),
            FilterKey::After => Self::After(When::parse(value.as_str(), order)?),
            FilterKey::On => Self::On(When::parse(value.as_str(), order)?),
            FilterKey::Larger | FilterKey::Smaller => {
                let text = value.as_str().trim();
                // Outlook's `size:>5mb` and `size:<5mb`.
                let (key, text) = match text.as_bytes() {
                    [b'>', ..] => (FilterKey::Larger, &text[1..]),
                    [b'<', ..] => (FilterKey::Smaller, &text[1..]),
                    _ => (key, text),
                };
                let bytes = parse_size(text.trim_start_matches('='))?;
                if key == FilterKey::Larger {
                    Self::Larger(bytes)
                } else {
                    Self::Smaller(bytes)
                }
            }
        })
    }
}

impl fmt::Display for Filter {
    /// As it is typed, with its name.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:", self.key().name())?;
        match self {
            Self::From(text)
            | Self::To(text)
            | Self::Cc(text)
            | Self::Subject(text)
            | Self::Attachment(text)
            | Self::In(text)
            | Self::Account(text)
            | Self::Category(text) => text.fmt(f),
            Self::HasAttachment => f.write_str("attachment"),
            Self::Is(State::Read) => f.write_str("read"),
            Self::Is(State::Unread) => f.write_str("unread"),
            Self::Is(State::Flagged) => f.write_str("flagged"),
            Self::Before(when) | Self::After(when) | Self::On(when) => when.fmt(f),
            Self::Larger(bytes) | Self::Smaller(bytes) => write_size(*bytes, f),
        }
    }
}

/// The values of `has:`; the first is offered. `yes` and `true` are for Outlook's
/// `hasattachments:yes`.
pub(crate) const HAS: &[(&str, Filter)] = &[
    ("attachment", Filter::HasAttachment),
    ("attachments", Filter::HasAttachment),
    ("file", Filter::HasAttachment),
    ("files", Filter::HasAttachment),
    ("yes", Filter::HasAttachment),
    ("true", Filter::HasAttachment),
];

/// The values of `is:`; the first three are offered.
pub(crate) const IS: &[(&str, Filter)] = &[
    ("unread", Filter::Is(State::Unread)),
    ("read", Filter::Is(State::Read)),
    ("flagged", Filter::Is(State::Flagged)),
    ("starred", Filter::Is(State::Flagged)),
];

fn word<'a>(known: &'a [(&str, Filter)], value: &Text) -> Option<&'a Filter> {
    let value = value.as_str().trim();
    known
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(value))
        .map(|(_, filter)| filter)
}

/// Whether typing on could make `value` one the filter takes. Any text can be a name.
pub(crate) fn could_become_value(key: FilterKey, value: &str) -> bool {
    let value = value.trim().to_ascii_lowercase();
    let starts = |known: &[(&str, Filter)]| known.iter().any(|(name, _)| name.starts_with(&value));
    match key {
        FilterKey::Has => starts(HAS),
        FilterKey::Is => starts(IS),
        FilterKey::Before | FilterKey::After | FilterKey::On => could_become_date(&value),
        FilterKey::Larger | FilterKey::Smaller => {
            let number = value.trim_start_matches(['<', '>', '=']);
            number.is_empty() || parse_size(number.trim_end_matches(['.', ','])).is_some()
        }
        _ => true,
    }
}

const UNITS: [(&str, u64); 4] = [("GB", 1 << 30), ("MB", 1 << 20), ("KB", 1 << 10), ("B", 1)];

/// Reads `5MB`, `1.5m`, `300 kb`, `1000`: bytes without a unit, and 1024 of each in the next.
fn parse_size(text: &str) -> Option<u64> {
    let text = text.trim();
    let end = text
        .find(|c: char| !c.is_ascii_digit() && c != '.' && c != ',')
        .unwrap_or(text.len());
    let (number, unit) = (&text[..end], text[end..].trim());
    let factor = if unit.is_empty() {
        1
    } else {
        UNITS
            .iter()
            .find(|(name, _)| {
                name.eq_ignore_ascii_case(unit) || name[..1].eq_ignore_ascii_case(unit)
            })?
            .1
    };
    let (whole, part) = number.split_once(['.', ',']).unwrap_or((number, "0"));
    let bytes = whole.parse::<u64>().ok()?.checked_mul(factor)?;
    // Three decimals of a unit are finer than anyone means; the rest must still be digits.
    if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let thousandths = format!("{part:0<3}")[..3].parse::<u64>().ok()?;
    // Bytes are counted in SQLite's signed integers.
    bytes
        .checked_add(factor * thousandths / 1000)
        .filter(|bytes| i64::try_from(*bytes).is_ok())
}

fn write_size(bytes: u64, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    let unit = UNITS
        .iter()
        .find(|(_, factor)| bytes > 0 && bytes.is_multiple_of(*factor));
    match unit {
        Some((name, factor)) if *factor > 1 => write!(f, "{}{name}", bytes / factor),
        _ => write!(f, "{bytes}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_filter_has_a_name_of_its_own() {
        for key in FilterKey::ALL {
            assert_ne!(key.name(), "");
            assert_eq!(FilterKey::named(&key.name().to_uppercase()), Some(key));
        }
        assert_eq!(FilterKey::named("re"), None);
    }

    #[test]
    fn sizes_are_read_and_written() {
        for (text, bytes, written) in [
            ("5MB", 5 << 20, "5MB"),
            ("5m", 5 << 20, "5MB"),
            ("1.5 mb", 3 << 19, "1536KB"),
            ("1,5mb", 3 << 19, "1536KB"),
            ("300 KB", 300 << 10, "300KB"),
            ("2G", 2 << 30, "2GB"),
            ("1000", 1000, "1000"),
            ("10b", 10, "10"),
            ("0", 0, "0"),
        ] {
            assert_eq!(parse_size(text), Some(bytes), "{text}");
            assert_eq!(
                Filter::Larger(bytes).to_string(),
                format!("larger:{written}")
            );
            assert_eq!(parse_size(written), Some(bytes));
        }
        for text in [
            "",
            "mb",
            "5xb",
            "-5",
            "1.2.3",
            "5.",
            ".5",
            "99999999999999999999",
            "9999999999gb",
        ] {
            assert_eq!(parse_size(text), None, "{text}");
        }
    }
}
