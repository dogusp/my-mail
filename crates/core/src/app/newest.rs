//! Whether there is a newer my-mail (DESIGN §3.47): asked at GitHub's public list of releases when the user presses the
//! button, and at no other time. Nothing is downloaded. How old this version is needs nobody: the day of its release is inside.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use jiff::tz::TimeZone;
use my_mail_discover::{NoFile, SmallFile};
use my_mail_model::{Day, Timestamp};
use serde::Deserialize;

use crate::times;

/// GitHub's own words for the newest release of this project that is no draft and no trial.
const LIST: &str = "https://api.github.com/repos/dogusp/my-mail/releases/latest";

/// How long the answer may take.
const LIMIT: Duration = Duration::from_secs(20);

/// The age at which my-mail says how old it is.
pub(super) const OLD: u32 = 3;

/// The day this version was released; `None` for one that was not.
#[must_use]
pub fn released() -> Option<Day> {
    day(env!("RELEASED"))
}

/// How many whole months ago `released` was, where the user is.
#[must_use]
pub fn months_since(released: Day, now: Timestamp, zone: &TimeZone) -> u32 {
    let today = times::today(now, zone);
    let ((year, month, _), (then, before, _)) = (today.date(), released.date());
    let months = (i32::from(year) - i32::from(then)) * 12 + i32::from(month) - i32::from(before);
    // The day of the month may not have come yet; the last one of a short month counts for the longer ones'.
    let full = times::plus_months(released, months) <= today;
    u32::try_from(if full { months } else { months - 1 }).unwrap_or(0)
}

/// What came of asking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewVersion {
    /// This is the newest.
    None,
    /// There is a newer one.
    Out {
        /// Its number, "1.1.0".
        version: String,
        /// The day it was released.
        released: Option<Day>,
    },
    /// This one is newer than the newest that was released: it was built from the source code.
    Ahead {
        /// The number of the newest one.
        newest: String,
    },
    /// The computer is offline.
    Offline,
    /// Nobody answered, or not in a way that can be understood.
    NoAnswer,
}

/// Brings GitHub's answer. The tests have their own.
pub(super) type Ask =
    Arc<dyn Fn() -> Pin<Box<dyn Future<Output = Result<Vec<u8>, NoFile>> + Send>> + Send + Sync>;

/// GitHub itself. The client is made for the one question, so that nothing stays behind that could ask another.
pub(super) fn github() -> Ask {
    Arc::new(|| {
        Box::pin(async {
            let file = SmallFile::load(LIMIT).await;
            let file = file.map_err(|error| {
                tracing::error!(%error, "a new version cannot be asked for");
                NoFile::NoAnswer
            })?;
            file.get(LIST).await
        })
    })
}

/// What the answer means for my-mail `own`.
pub(super) fn read(answer: Result<Vec<u8>, NoFile>, own: &str) -> NewVersion {
    let answer = match answer {
        Ok(answer) => answer,
        Err(error) => {
            tracing::info!(%error, "GitHub did not say which version is the newest");
            return NewVersion::NoAnswer;
        }
    };
    let Ok(release) = serde_json::from_slice::<Release>(&answer) else {
        tracing::warn!("GitHub's answer about the newest version cannot be read");
        return NewVersion::NoAnswer;
    };
    let newest = release.tag_name.strip_prefix('v').unwrap_or_default();
    let (Some(theirs), Some(ours)) = (numbers(newest), numbers(own)) else {
        tracing::warn!("the newest version has no number");
        return NewVersion::NoAnswer;
    };
    let version = theirs.map(|number| number.to_string()).join(".");
    match theirs.cmp(&ours) {
        std::cmp::Ordering::Equal => NewVersion::None,
        std::cmp::Ordering::Less => NewVersion::Ahead { newest: version },
        std::cmp::Ordering::Greater => NewVersion::Out {
            version,
            released: release.published_at.as_deref().and_then(day),
        },
    }
}

/// What is read of GitHub's answer. Its addresses are not: my-mail knows where its page is.
#[derive(Deserialize)]
struct Release {
    tag_name: String,
    published_at: Option<String>,
}

/// "1.10.2" as numbers.
fn numbers(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.split('.');
    let mut next = || {
        let part = parts.next()?;
        let plain = part.len() <= 6 && part.bytes().all(|byte| byte.is_ascii_digit());
        plain.then(|| part.parse().ok()).flatten()
    };
    let numbers = [next()?, next()?, next()?];
    parts.next().is_none().then_some(numbers)
}

/// The day a text begins with: "2027-02-14T09:30:00Z".
fn day(text: &str) -> Option<Day> {
    let mut parts = text.get(..10)?.split('-');
    let year = parts.next()?.parse().ok()?;
    let month = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    parts.next().is_none().then_some(())?;
    Day::new(year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(text: &str) -> NewVersion {
        read(Ok(text.as_bytes().to_vec()), "1.2.0")
    }

    #[test]
    fn the_answer_is_compared_by_its_numbers() {
        let of = |tag: &str| {
            answer(&format!(
                r#"{{"tag_name": "{tag}", "published_at": "2027-02-14T09:30:00Z", "assets": [{{}}]}}"#
            ))
        };
        assert_eq!(of("v1.2.0"), NewVersion::None);
        let out = |version: &str| NewVersion::Out {
            version: version.to_owned(),
            released: Day::new(2027, 2, 14),
        };
        assert_eq!(of("v1.10.0"), out("1.10.0"));
        assert_eq!(of("v2.0.0"), out("2.0.0"));
        let newest = "1.1.9".to_owned();
        assert_eq!(of("v1.1.9"), NewVersion::Ahead { newest });
        // What is written is made of the numbers, whatever stood there.
        assert_eq!(of("v1.02.1"), out("1.2.1"));
    }

    #[test]
    fn what_cannot_be_understood_is_no_answer() {
        for text in [
            "",
            "[]",
            "{}",
            "<html>",
            r#"{"tag_name": "1.3.0"}"#,
            r#"{"tag_name": "v1.3"}"#,
            r#"{"tag_name": "v1.3.0.1"}"#,
            r#"{"tag_name": "v1.3.0-rc.1"}"#,
            r#"{"tag_name": "v1.+3.0"}"#,
            r#"{"tag_name": "v1..0"}"#,
            r#"{"tag_name": "v1.3.99999999999"}"#,
            r#"{"tag_name": 3}"#,
        ] {
            assert_eq!(answer(text), NewVersion::NoAnswer, "{text}");
        }
        for error in [NoFile::NoAnswer, NoFile::NotThere] {
            assert_eq!(read(Err(error), "1.2.0"), NewVersion::NoAnswer);
        }
        let undated = answer(r#"{"tag_name": "v1.3.0", "published_at": null}"#);
        assert!(matches!(undated, NewVersion::Out { released: None, .. }));
    }

    #[test]
    fn the_page_and_the_list_are_of_the_same_project() {
        let project = crate::REPOSITORY.strip_prefix("https://github.com/");
        assert!(LIST.contains(&format!("/repos/{}/", project.unwrap())));
    }

    #[test]
    fn only_a_real_day_is_one() {
        assert_eq!(day("2027-01-20"), Day::new(2027, 1, 20));
        for text in [
            "",
            "2027-02-30",
            "2027-1-20",
            "20-01-2027",
            "2027-01-2é",
            "Unreleased",
        ] {
            assert_eq!(day(text), None, "{text}");
        }
    }

    #[test]
    fn months_are_counted_by_the_calendar() {
        let at = |text: &str| {
            let at: jiff::Timestamp = format!("{text}T12:00:00Z").parse().unwrap();
            Timestamp::from_unix_millis(at.as_millisecond())
        };
        for (from, to, months) in [
            ("2027-01-20", "2027-01-20", 0),
            ("2027-01-20", "2027-04-19", 2),
            ("2027-01-20", "2027-04-20", 3),
            ("2027-11-30", "2028-02-28", 2),
            ("2027-11-30", "2028-02-29", 3),
            ("2027-01-20", "2028-01-20", 12),
            // The computer's clock is wrong.
            ("2027-01-20", "2026-01-20", 0),
        ] {
            let from_day = day(from).unwrap();
            assert_eq!(
                months_since(from_day, at(to), &TimeZone::UTC),
                months,
                "{from} {to}"
            );
        }
    }
}
