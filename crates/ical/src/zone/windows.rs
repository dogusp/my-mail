//! Windows' names of time zones against IANA's.

use super::windows_table::{IANA_OF_WINDOWS, WINDOWS_OF_IANA};

fn find(table: &'static [(&str, &str)], name: &str) -> Option<&'static str> {
    let at = table.binary_search_by(|(known, _)| (*known).cmp(name));
    at.ok().map(|at| table[at].1)
}

/// The IANA zone Windows calls `name` (`W. Europe Standard Time`); `None` when `name` is no Windows name.
#[must_use]
pub fn iana_zone(name: &str) -> Option<&'static str> {
    find(IANA_OF_WINDOWS, name)
}

/// What Windows calls the IANA zone `name` (old names of zones are known too); `None` when it has no name for it.
#[must_use]
pub fn windows_zone(name: &str) -> Option<&'static str> {
    find(WINDOWS_OF_IANA, name)
}
