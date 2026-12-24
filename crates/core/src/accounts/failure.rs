//! Turns what went wrong into what the interface shows: auth's errors into the sign-in states of
//! `docs/DESIGN.md` §3.3, and every error into the technical lines of "Details".

use std::error::Error;
use std::fmt::Write as _;
use std::time::{SystemTime, UNIX_EPOCH};

use my_mail_auth::{AuthError, AuthErrorKind};

use super::view::SignInFailure;

/// The state a failed sign-in leads to.
pub(crate) fn sign_in_failure(error: &AuthError) -> SignInFailure {
    match error {
        AuthError::AdminConsentRequired { client_id, .. } => SignInFailure::AdminApprovalNeeded {
            client_id: client_id.to_string(),
            details: details(error),
        },
        AuthError::BlockedByPolicy { code, .. } => SignInFailure::Blocked {
            code: *code,
            summary: blocked_summary(*code, error),
            details: details(error),
        },
        _ => match error.kind() {
            AuthErrorKind::Cancelled => SignInFailure::Cancelled,
            AuthErrorKind::Offline => SignInFailure::Offline {
                retries_when_online: false,
            },
            _ => SignInFailure::Other {
                details: details(error),
            },
        },
    }
}

/// The copy box of state 7: `AADSTS53003 · ` and the first sentence of Microsoft's description
/// (without its own `AADSTS53003: ` prefix).
fn blocked_summary(code: u32, error: &AuthError) -> String {
    let sentence = error
        .server_error()
        .and_then(|server| server.description())
        .map(first_sentence)
        .filter(|sentence| !sentence.is_empty());
    match sentence {
        Some(sentence) => format!("AADSTS{code} \u{b7} {sentence}"),
        None => format!("AADSTS{code}"),
    }
}

/// The first sentence of Microsoft's description: its first line, without a leading
/// `AADSTSnnnnn:`, up to and including the first full stop that ends a sentence.
fn first_sentence(description: &str) -> String {
    let line = description.lines().next().unwrap_or_default().trim();
    let line = match line.strip_prefix("AADSTS") {
        Some(rest) => rest
            .trim_start_matches(|c: char| c.is_ascii_digit())
            .trim_start_matches(':')
            .trim_start(),
        None => line,
    };
    match line.find(". ") {
        Some(end) => line[..=end].to_owned(),
        None => line.to_owned(),
    }
}

/// The technical lines of a sign-in error, then the time in UTC.
pub(crate) fn details(error: &AuthError) -> String {
    with_time(error.technical_details())
}

/// The technical lines of any error: its message and every cause, then the time in UTC.
pub(crate) fn error_details(error: &dyn Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let _ = write!(text, "\nCaused by: {cause}");
        source = cause.source();
    }
    with_time(text)
}

pub(crate) fn with_time(mut text: String) -> String {
    let _ = write!(text, "\nTime (UTC): {}", utc(SystemTime::now()));
    text
}

/// `time` as `YYYY-MM-DD HH:MM:SSZ`, the form Microsoft's own error pages use.
pub(crate) fn utc(time: SystemTime) -> String {
    let seconds = match time.duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_secs()).unwrap_or(i64::MAX),
        Err(before) => -i64::try_from(before.duration().as_secs()).unwrap_or(i64::MAX),
    };
    let days = seconds.div_euclid(86_400);
    let of_day = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}Z",
        of_day / 3600,
        of_day % 3600 / 60,
        of_day % 60
    )
}

/// The proleptic Gregorian date of `days` since 1970-01-01 (Howard Hinnant's `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    // `day` is 1..=31 and `month` 1..=12 by construction.
    (
        year,
        u32::try_from(month).unwrap_or(1),
        u32::try_from(day).unwrap_or(1),
    )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn times_are_written_in_utc() {
        assert_eq!(utc(UNIX_EPOCH), "1970-01-01 00:00:00Z");
        assert_eq!(
            utc(UNIX_EPOCH + Duration::from_mins(29_955_450)),
            "2026-12-15 09:30:00Z"
        );
        assert_eq!(
            utc(UNIX_EPOCH + Duration::from_hours(264_384)),
            "2000-02-29 00:00:00Z"
        );
        assert_eq!(
            utc(UNIX_EPOCH + Duration::from_secs(4_107_542_399)),
            "2100-02-28 23:59:59Z"
        );
        assert_eq!(
            utc(UNIX_EPOCH - Duration::from_secs(1)),
            "1969-12-31 23:59:59Z"
        );
        assert_eq!(
            utc(UNIX_EPOCH - Duration::from_hours(24 * 365)),
            "1969-01-01 00:00:00Z"
        );
    }

    #[test]
    fn every_day_of_four_centuries_follows_the_one_before() {
        let mut previous = civil_from_days(-1);
        for days in 0..146_097 * 2 {
            let date = civil_from_days(days);
            let (year, month, day) = date;
            let next_day = (previous.0, previous.1, previous.2 + 1);
            let next_month = (previous.0, previous.1 + 1, 1);
            let next_year = (previous.0 + 1, 1, 1);
            assert!(
                date == next_day || date == next_month || date == next_year,
                "{previous:?} then {date:?}"
            );
            assert!(
                (1..=12).contains(&month) && (1..=31).contains(&day),
                "{date:?}"
            );
            let _ = year;
            previous = date;
        }
    }

    #[test]
    fn the_first_sentence_drops_the_code_and_the_rest() {
        assert_eq!(
            first_sentence(
                "AADSTS53003: Access has been blocked by Conditional Access policies. The access \
                 policy does not allow token issuance.\r\nTrace ID: x"
            ),
            "Access has been blocked by Conditional Access policies."
        );
        assert_eq!(first_sentence("No code here"), "No code here");
        assert_eq!(first_sentence("AADSTS50076:"), "");
        assert_eq!(first_sentence(""), "");
        assert_eq!(
            first_sentence("Version 2.0 is used. Then"),
            "Version 2.0 is used."
        );
    }

    #[test]
    fn error_details_follow_every_cause() {
        #[derive(Debug)]
        struct Outer(std::io::Error);
        impl std::fmt::Display for Outer {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("the outer error")
            }
        }
        impl Error for Outer {
            fn source(&self) -> Option<&(dyn Error + 'static)> {
                Some(&self.0)
            }
        }
        let inner = std::io::Error::other("the inner cause");
        let text = error_details(&Outer(inner));
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "the outer error");
        assert_eq!(lines[1], "Caused by: the inner cause");
        assert!(lines[2].starts_with("Time (UTC): "), "{text}");
        assert!(lines[2].ends_with('Z'));
    }

    #[test]
    fn errors_without_microsofts_answer_are_other_or_their_own_state() {
        assert!(matches!(
            sign_in_failure(&AuthError::Stopped),
            SignInFailure::Other { .. }
        ));
        let failure = sign_in_failure(&AuthError::InvalidIdToken("the answer has no ID token"));
        let SignInFailure::Other { details } = failure else {
            panic!("{failure:?}");
        };
        assert!(details.starts_with("the ID token cannot be used: the answer has no ID token"));
        assert!(details.contains("\nTime (UTC): "));
        assert!(matches!(
            sign_in_failure(&AuthError::AccountMismatch),
            SignInFailure::Other { .. }
        ));
    }
}
