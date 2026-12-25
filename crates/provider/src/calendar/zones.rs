//! Which state of the world's zone rules this computer has. Countries change them, and then every day that was worked out
//! before has to be worked out again.

use jiff::Timestamp;
use jiff::tz::TimeZoneDatabase;
use sha2::{Digest, Sha256};

/// The changes of the clock between these moments count, in seconds: from 2000 to 2050.
const FROM: i64 = 946_684_800;
const UNTIL: i64 = 2_524_608_000;

/// A name for the rules by which times on a zone's clock become moments: the same as long as no zone's clock goes another way
/// between 2000 and 2050. It is stored with what was worked out by them.
///
/// It reads the rules of every zone, some hundred small files: not on a thread that answers others.
#[must_use]
pub fn zone_rules() -> String {
    of(jiff::tz::db())
}

fn of(zones: &TimeZoneDatabase) -> String {
    let mut names: Vec<String> = zones.available().map(|name| name.to_string()).collect();
    names.sort_unstable();
    let mut hash = Sha256::new();
    let from = Timestamp::from_second(FROM).unwrap_or(Timestamp::UNIX_EPOCH);
    for name in names {
        let Ok(zone) = zones.get(&name) else {
            continue;
        };
        hash.update(name.as_bytes());
        hash.update([0]);
        hash.update(zone.to_offset(from).seconds().to_be_bytes());
        for change in zone.following(from) {
            let at = change.timestamp().as_second();
            if at >= UNTIL {
                break;
            }
            hash.update(at.to_be_bytes());
            hash.update(change.offset().seconds().to_be_bytes());
        }
    }
    let hash = hash.finalize();
    // Half of it names a state just as well.
    hash.iter().take(16).fold(String::new(), |mut text, byte| {
        use std::fmt::Write as _;
        let _ = write!(text, "{byte:02x}");
        text
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of zones as systems have it, with one zone of this one rule.
    fn zones(name: &str, rule: &str) -> TimeZoneDatabase {
        let folder = format!("my-mail-zones-{}-{name}", std::process::id());
        let folder = std::env::temp_dir().join(folder);
        // The second version of the format: an empty first part, an empty second one, and the rule for all time.
        let head = |version: u8| {
            let mut head = b"TZif".to_vec();
            head.push(version);
            head.extend([0; 15]);
            for count in [0_u32, 0, 0, 0, 1, 4] {
                head.extend(count.to_be_bytes());
            }
            head.extend(0_i32.to_be_bytes());
            head.extend([0, 0]);
            head.extend(b"LMT\0");
            head
        };
        let mut file = head(b'2');
        file.extend(head(b'2'));
        file.extend(format!("\n{rule}\n").as_bytes());
        std::fs::create_dir_all(folder.join("Test")).unwrap();
        std::fs::write(folder.join("Test/Town"), file).unwrap();
        let zones = TimeZoneDatabase::from_dir(&folder).unwrap();
        // It is read when it is asked for, and kept then.
        assert!(zones.get("Test/Town").is_ok());
        std::fs::remove_dir_all(&folder).unwrap();
        zones
    }

    #[test]
    fn another_rule_of_one_zone_is_another_state() {
        let summer = zones("one", "CET-1CEST,M3.5.0,M10.5.0/3");
        let same = zones("two", "CET-1CEST,M3.5.0,M10.5.0/3");
        let none = zones("three", "CET-1");
        let always = zones("four", "CEST-2");
        assert_eq!(summer.available().count(), 1);
        assert_eq!(of(&summer), of(&same));
        assert_ne!(of(&summer), of(&none));
        assert_ne!(of(&always), of(&none));
        assert_eq!(zone_rules(), zone_rules());
        assert_eq!(zone_rules().len(), 32);
    }
}
