//! Gmail's automatic reply ("vacation responder") as the common form has it.
//!
//! | At Gmail | Here |
//! |---|---|
//! | one text, as HTML or plain | the same text for everybody ([`Client::has_one_reply_text`](crate::Client::has_one_reply_text)) |
//! | a first day without a last one | on without an end, from then on |
//! | a last day without a first one | from 1970, so that it is on and ends when it ends |
//! | a subject of its own | not shown, and it stays |
//! | only contacts, only the organisation | the audience, which is changed only when somebody asks for another |
//!
//! Gmail takes the setting only as a whole, so a change reads it first. It has no version to compare: what another device changes
//! in the moment between is overwritten.

use std::sync::Arc;

use my_mail_gmail::{GmailError, Vacation};
use my_mail_graph::{OutsideAudience, WallTime};
use my_mail_model::Timestamp;

use super::GmailMailbox;
use crate::error::ProviderError;
use crate::replies::{AutomaticReplies, AutomaticRepliesChange, Narrowed, ReplyPeriod};

/// The beginning of a reply that has only an end.
const LONG_AGO: Timestamp = Timestamp::from_unix_millis(0);

/// Plain text as HTML that says the same.
fn html_of(text: &str) -> String {
    let mut html = String::with_capacity(text.len());
    for letter in text.trim_end().chars() {
        match letter {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            '\n' => html.push_str("<br>"),
            '\r' => {}
            letter => html.push(letter),
        }
    }
    html
}

const fn audience(vacation: &Vacation) -> OutsideAudience {
    if vacation.only_domain {
        OutsideAudience::Nobody
    } else if vacation.only_contacts {
        OutsideAudience::Contacts
    } else {
        OutsideAudience::Everybody
    }
}

const fn narrowed(vacation: &Vacation) -> Option<Narrowed> {
    match (vacation.only_contacts, vacation.only_domain) {
        (false, false) => None,
        (true, false) => Some(Narrowed::Contacts),
        (false, true) => Some(Narrowed::Organisation),
        (true, true) => Some(Narrowed::ContactsInOrganisation),
    }
}

fn common(vacation: &Vacation) -> AutomaticReplies {
    let text = if vacation.html.trim().is_empty() {
        html_of(&vacation.text)
    } else {
        vacation.html.clone()
    };
    AutomaticReplies {
        period: match (vacation.is_on, vacation.from, vacation.until) {
            (false, ..) => ReplyPeriod::Off,
            (true, from, None) => ReplyPeriod::Always(from),
            (true, from, Some(until)) => ReplyPeriod::Between {
                start: WallTime::utc(from.unwrap_or(LONG_AGO)),
                end: WallTime::utc(until),
            },
        },
        outside: audience(vacation),
        narrowed: narrowed(vacation),
        inside_reply: text.clone(),
        outside_reply: text,
    }
}

/// Writes what `change` says over `vacation`.
fn apply(
    vacation: &mut Vacation,
    change: AutomaticRepliesChange,
    now: Timestamp,
) -> Result<(), GmailError> {
    match change.period {
        None => {}
        // The days stay there unused, as at Microsoft.
        Some(ReplyPeriod::Off) => vacation.is_on = false,
        Some(ReplyPeriod::Always(from)) => {
            vacation.is_on = true;
            // One that is past says no more than none, and this computer's clock may be ahead.
            vacation.from = from.filter(|from| *from > now);
            vacation.until = None;
        }
        Some(ReplyPeriod::Between { start, end }) => {
            let moment = |time: &WallTime| {
                time.moment()
                    .ok_or(GmailError::InvalidInput("the time is not in UTC"))
            };
            (vacation.from, vacation.until) = (Some(moment(&start)?), Some(moment(&end)?));
            vacation.is_on = true;
        }
    }
    if let Some(outside) = change
        .outside
        .filter(|wanted| *wanted != audience(vacation))
    {
        vacation.only_contacts = outside == OutsideAudience::Contacts;
        vacation.only_domain = outside == OutsideAudience::Nobody;
    }
    if let Some(text) = change.inside_reply.or(change.outside_reply) {
        vacation.html = text;
        // It would say something else than the HTML.
        vacation.text = String::new();
    }
    Ok(())
}

/// Whether the change may have been made although it ended with `error`.
const fn is_open(error: &GmailError) -> bool {
    matches!(
        error,
        GmailError::Network(_)
            | GmailError::Timeout
            | GmailError::Decode(_)
            | GmailError::UnexpectedResponse { .. }
            | GmailError::ServiceUnavailable { .. }
    )
}

impl GmailMailbox {
    pub(crate) async fn automatic_replies(&self) -> Result<AutomaticReplies, ProviderError> {
        Ok(common(&self.client.vacation().await?))
    }

    pub(crate) async fn change_automatic_replies(
        &self,
        change: AutomaticRepliesChange,
    ) -> Result<AutomaticReplies, ProviderError> {
        // Whatever goes wrong here, nothing was sent yet.
        let mut vacation = self.client.vacation().await?;
        apply(&mut vacation, change, Timestamp::now())?;
        match self.client.set_vacation(&vacation).await {
            Ok(vacation) => Ok(common(&vacation)),
            Err(error) if is_open(&error) => {
                Err(GmailError::OutcomeUnknown(Arc::new(error)).into())
            }
            Err(error) => Err(error.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use my_mail_gmail::fake::{FakeGmail, Fault};

    use super::super::tests::mailbox;
    use super::*;
    use crate::{Client, ErrorKind};

    /// Only Microsoft Graph asks it for a token.
    struct NotMicrosoft;

    impl my_mail_graph::AccessTokens for NotMicrosoft {
        fn access_token(
            &self,
        ) -> impl Future<Output = Result<my_mail_auth::AccessToken, my_mail_graph::TokenUnavailable>>
        {
            std::future::pending()
        }

        fn reject(&self, _: &my_mail_auth::AccessToken) -> impl Future<Output = ()> {
            std::future::pending()
        }
    }

    const NOW: Timestamp = Timestamp::from_unix_millis(1_000_000);

    fn at(millis: i64) -> Timestamp {
        Timestamp::from_unix_millis(millis)
    }

    fn vacation(from: Option<i64>, until: Option<i64>) -> Vacation {
        let mut vacation = Vacation::default();
        vacation.is_on = true;
        "Away".clone_into(&mut vacation.subject);
        "<p>Back on Monday</p>".clone_into(&mut vacation.html);
        vacation.from = from.map(at);
        vacation.until = until.map(at);
        vacation
    }

    fn period(period: ReplyPeriod) -> AutomaticRepliesChange {
        AutomaticRepliesChange {
            period: Some(period),
            ..AutomaticRepliesChange::default()
        }
    }

    fn between(from: i64, until: i64) -> ReplyPeriod {
        ReplyPeriod::Between {
            start: WallTime::utc(at(from)),
            end: WallTime::utc(at(until)),
        }
    }

    #[test]
    fn each_way_to_be_on_has_its_period() {
        let read = |vacation: &Vacation| common(vacation).period;
        assert_eq!(read(&vacation(None, None)), ReplyPeriod::Always(None));
        assert_eq!(
            read(&vacation(Some(5_000), None)),
            ReplyPeriod::Always(Some(at(5_000)))
        );
        assert_eq!(
            read(&vacation(Some(5_000), Some(9_000))),
            between(5_000, 9_000)
        );
        assert_eq!(read(&vacation(None, Some(9_000))), between(0, 9_000));
        let mut off = vacation(Some(5_000), Some(9_000));
        off.is_on = false;
        assert_eq!(read(&off), ReplyPeriod::Off);
    }

    #[test]
    fn a_plain_text_is_shown_as_it_was_written() {
        let mut plain = vacation(None, None);
        " ".clone_into(&mut plain.html);
        "I'm <away> & well\r\nAda\n".clone_into(&mut plain.text);
        let read = common(&plain);
        assert_eq!(read.inside_reply, "I'm &lt;away&gt; &amp; well<br>Ada");
        assert_eq!(read.inside_reply, read.outside_reply);
    }

    #[test]
    fn whom_it_is_narrowed_to_is_told() {
        for (switches, whom) in [
            ((false, false), None),
            ((true, false), Some(Narrowed::Contacts)),
            ((false, true), Some(Narrowed::Organisation)),
            ((true, true), Some(Narrowed::ContactsInOrganisation)),
        ] {
            let mut one = vacation(None, None);
            (one.only_contacts, one.only_domain) = switches;
            assert_eq!(common(&one).narrowed, whom);
        }
    }

    #[test]
    fn only_what_is_asked_for_changes() {
        let mut both = vacation(Some(5_000), Some(9_000));
        (both.only_contacts, both.only_domain) = (true, true);
        let before = both.clone();
        apply(&mut both, period(ReplyPeriod::Off), NOW).unwrap();
        assert!(!both.is_on);
        both.is_on = true;
        assert_eq!(both, before);

        // The audience it has already is no change of the two switches behind it.
        let mut same = before.clone();
        let change = AutomaticRepliesChange {
            outside: Some(common(&before).outside),
            ..AutomaticRepliesChange::default()
        };
        apply(&mut same, change, NOW).unwrap();
        assert_eq!(same, before);
        for (wanted, switches) in [
            (OutsideAudience::Everybody, (false, false)),
            (OutsideAudience::Contacts, (true, false)),
            (OutsideAudience::Nobody, (false, true)),
        ] {
            let mut changed = vacation(None, None);
            changed.only_contacts = wanted == OutsideAudience::Everybody;
            let change = AutomaticRepliesChange {
                outside: Some(wanted),
                ..AutomaticRepliesChange::default()
            };
            apply(&mut changed, change, NOW).unwrap();
            assert_eq!((changed.only_contacts, changed.only_domain), switches);
            assert_eq!(common(&changed).outside, wanted);
        }

        let mut text = before.clone();
        "old".clone_into(&mut text.text);
        let change = AutomaticRepliesChange {
            inside_reply: Some("<p>New</p>".to_owned()),
            outside_reply: Some("<p>New</p>".to_owned()),
            ..AutomaticRepliesChange::default()
        };
        apply(&mut text, change, NOW).unwrap();
        assert_eq!((text.html.as_str(), text.text.as_str()), ("<p>New</p>", ""));
        assert_eq!((&text.subject, text.from), (&before.subject, before.from));
    }

    #[test]
    fn a_beginning_is_kept_only_while_it_is_ahead() {
        for (from, kept) in [
            (None, None),
            (Some(NOW), None),
            (Some(at(1_000_001)), Some(at(1_000_001))),
        ] {
            let mut on = vacation(Some(5_000), Some(9_000));
            on.is_on = false;
            apply(&mut on, period(ReplyPeriod::Always(from)), NOW).unwrap();
            assert_eq!((on.is_on, on.from, on.until), (true, kept, None));
        }
        let mut on = vacation(None, None);
        apply(&mut on, period(between(7_000, 8_000)), NOW).unwrap();
        assert_eq!((on.from, on.until), (Some(at(7_000)), Some(at(8_000))));
        let elsewhere = ReplyPeriod::Between {
            start: WallTime::new((2026, 12, 24), (18, 0, 0), "Europe/Istanbul").unwrap(),
            end: WallTime::utc(at(8)),
        };
        assert!(apply(&mut on, period(elsewhere), NOW).is_err());
    }

    #[tokio::test]
    async fn a_change_leaves_the_rest_as_gmail_has_it() {
        let gmail = FakeGmail::start().await;
        let own = mailbox(&gmail);
        let client: Client<NotMicrosoft> = own.clone().into();
        let own = own.client();
        own.set_vacation(&vacation(None, None)).await.unwrap();
        assert!(client.has_one_reply_text() && client.capabilities().automatic_replies);
        assert_eq!(client.mailbox_time_zone().await.unwrap(), None);
        let read = client.automatic_replies().await.unwrap();
        assert_eq!(read, common(&vacation(None, None)));

        let off = period(ReplyPeriod::Off);
        let answer = client.change_automatic_replies(off.clone()).await.unwrap();
        assert_eq!(answer.period, ReplyPeriod::Off);
        let mut kept = own.vacation().await.unwrap();
        assert!(!kept.is_on);
        kept.is_on = true;
        assert_eq!(kept, vacation(None, None));

        // Nothing was sent when it could not be read before; without an answer to the change itself nobody knows.
        for (what, fault, kind, is_open) in [
            (
                "GET settings/vacation",
                Fault::status(503, "backendError"),
                ErrorKind::ServiceUnavailable,
                false,
            ),
            (
                "PUT settings/vacation",
                Fault::LostAnswer,
                ErrorKind::OutcomeUnknown,
                true,
            ),
            (
                "PUT settings/vacation",
                Fault::status(403, "insufficientPermissions"),
                ErrorKind::PermissionMissing,
                false,
            ),
        ] {
            let gmail = FakeGmail::start().await;
            let client: Client<NotMicrosoft> = mailbox(&gmail).into();
            gmail.fail(what, 9, fault);
            let error = client
                .change_automatic_replies(off.clone())
                .await
                .unwrap_err();
            assert_eq!(
                (error.kind(), error.may_have_arrived()),
                (kind, is_open),
                "{error}"
            );
        }
    }
}
