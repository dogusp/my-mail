//! Windows' names of time zones against IANA's. Exchange, Outlook and files made with them name zones as Windows does; my-mail and
//! everybody else as IANA does.

mod table;

pub use table::{IANA_OF_WINDOWS, WINDOWS_OF_IANA};

fn find(table: &'static [(&str, &str)], name: &str) -> Option<&'static str> {
    let at = table.binary_search_by(|(known, _)| (*known).cmp(name));
    at.ok().map(|at| table[at].1)
}

/// The IANA zone Windows calls `name` (`W. Europe Standard Time`); `None` when `name` is no Windows name, and for UTC, which has
/// one name on both sides.
#[must_use]
pub fn iana_zone(name: &str) -> Option<&'static str> {
    find(IANA_OF_WINDOWS, name)
}

/// What Windows calls the IANA zone `name` (old names of zones are known too); `None` when it has no name for it.
#[must_use]
pub fn windows_zone(name: &str) -> Option<&'static str> {
    find(WINDOWS_OF_IANA, name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_is_found() {
        for table in [IANA_OF_WINDOWS, WINDOWS_OF_IANA] {
            assert!(table.windows(2).all(|pair| pair[0].0 < pair[1].0));
        }
        for (windows, iana) in IANA_OF_WINDOWS {
            assert_eq!(iana_zone(windows), Some(*iana));
        }
        for (iana, windows) in WINDOWS_OF_IANA {
            assert_eq!(windows_zone(iana), Some(*windows));
        }
    }

    #[test]
    fn each_side_knows_only_its_own_names() {
        assert_eq!(iana_zone("Turkey Standard Time"), Some("Europe/Istanbul"));
        assert_eq!(
            windows_zone("Europe/Istanbul"),
            Some("Turkey Standard Time")
        );
        assert_eq!(windows_zone("Asia/Calcutta"), windows_zone("Asia/Kolkata"));
        for name in ["Europe/Istanbul", "UTC", "turkey standard time", ""] {
            assert_eq!(iana_zone(name), None, "{name}");
        }
        for name in ["Turkey Standard Time", "Mars/Olympus", ""] {
            assert_eq!(windows_zone(name), None, "{name}");
        }
    }
}
