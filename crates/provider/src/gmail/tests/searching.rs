//! Finding messages at Gmail.

use jiff::civil::date;
use jiff::tz::TimeZone;
use my_mail_model::{
    Account, AccountId, AppRegistration, DisplayName, IdentityKey, MailAccess, TenantId, Timestamp,
};
use my_mail_search::{Calendar, Places, Query, Weekday};
use proptest::prelude::*;

use super::search::words_of;
use super::*;
use crate::reading::{Found, Search, SearchOn};

fn calendar() -> Calendar {
    let now = date(2025, 12, 23)
        .at(12, 0, 0, 0)
        .to_zoned_datetime(TimeZone::UTC)
        .unwrap();
    Calendar::at(&now, Weekday::Monday)
}

fn words(text: &str) -> Vec<String> {
    words_for(&[], text)
}

/// The words for somebody with these addresses.
fn words_for(addresses: &[&str], text: &str) -> Vec<String> {
    let query = Query::parse(text);
    let account = |address: &&str| Account {
        id: AccountId::random(),
        identity: IdentityKey {
            tenant_id: TenantId::PERSONAL_ACCOUNTS,
            object_id: "00000000-0000-0000-0123-456789abcdef".parse().unwrap(),
        }
        .into(),
        address: address.parse().unwrap(),
        display_name: DisplayName::new("Ada"),
        registration: AppRegistration::MyMail,
        access: MailAccess::Graph,
        added_at: Timestamp::from_unix_millis(0),
        position: 0,
        removal_pending: false,
    };
    let accounts: Vec<Account> = addresses.iter().map(account).collect();
    let places = Places {
        accounts: &accounts,
        folders: &[],
    };
    words_of(&Search {
        query: &query,
        places: &places,
        calendar: &calendar(),
    })
}

async fn found(mailbox: &GmailMailbox, text: &str, folder: Option<&str>) -> Vec<String> {
    subjects(&search(mailbox, text, folder).await.unwrap())
}

async fn search(
    mailbox: &GmailMailbox,
    text: &str,
    folder: Option<&str>,
) -> Result<Found, ProviderError> {
    search_on(mailbox, text, folder, None).await
}

async fn search_on(
    mailbox: &GmailMailbox,
    text: &str,
    folder: Option<&str>,
    after: Option<&SearchOn>,
) -> Result<Found, ProviderError> {
    let query = Query::parse(text);
    let places = Places {
        accounts: &[],
        folders: &[],
    };
    let calendar = calendar();
    let search = Search {
        query: &query,
        places: &places,
        calendar: &calendar,
    };
    let folder: Option<ServerId> = folder.map(|folder| folder.parse().unwrap());
    assert_eq!(GmailMailbox::can_search(search), !words(text).is_empty());
    mailbox.search(search, folder.as_ref(), after).await
}

fn subjects(found: &Found) -> Vec<String> {
    let mut all: Vec<String> = found
        .messages
        .iter()
        .map(|one| one.message.subject.as_str().to_owned())
        .collect();
    all.sort();
    all
}

#[test]
fn a_query_is_said_in_gmails_words() {
    for (text, wanted) in [
        ("plan", &["plan"][..]),
        ("OR", &["or"]),
        // Wide letters, and one nobody sees.
        ("\u{ff2f}\u{ff32}", &["or"]),
        ("A\u{200b}ND", &["and"]),
        ("\u{201e}the plan\u{201c} or*", &["\"the plan\"", "or"]),
        ("a\\b", &["\"a b\""]),
        ("x{y}", &["\"x{y}\""]),
        ("\"the plan\"", &["\"the plan\""]),
        ("a-b", &["\"a-b\""]),
        ("-draft", &["-draft"]),
        ("from:bob", &["from:bob"]),
        ("from:bob from:eve plan", &["plan", "{from:bob from:eve}"]),
        ("-from:bob", &["-from:bob"]),
        ("to:bob@example.com", &["to:\"bob@example.com\""]),
        ("subject:\"in the\"", &["subject:\"in the\""]),
        ("has:attachment is:unread", &["has:attachment", "is:unread"]),
        ("is:flagged -is:read", &["is:starred", "-is:read"]),
        ("attachment:plan.pdf", &["filename:\"plan.pdf\""]),
        ("larger:1MB", &["larger:1048576"]),
        // Seconds, not days, which would be California's.
        ("before:2025-12-02", &["before:1764633600"]),
        ("after:2025-12-02", &["after:1764633599"]),
        ("-before:2025-12-02", &["after:1764633599"]),
        ("on:2025-12-02", &["after:1764633599", "before:1764720000"]),
        // Whoever asks looks at these himself.
        ("in:inbox category:Trip -larger:1MB", &[]),
        ("!!!", &[]),
        ("", &[]),
    ] {
        assert_eq!(words(text), wanted, "{text}");
    }
    let long = vec!["word"; 600].join(" ");
    let all = words(&long);
    assert!(
        all.len() > 200 && all.join(" ").len() <= 1_500,
        "{}",
        all.len()
    );
}

#[tokio::test]
async fn messages_are_found_wherever_they_are() {
    let gmail = FakeGmail::start().await;
    let inbox = gmail.deliver_text("bob@example.com", "Plan 1", "Hello");
    let spam = gmail.deliver_text("eve@example.com", "Plan 2", "Hello");
    gmail.relabel(&spam, &["SPAM"], &["INBOX"]);
    let archived = gmail.deliver_text("bob@example.com", "Plan 3", "Hello");
    gmail.relabel(&archived, &["STARRED"], &["INBOX", "UNREAD"]);
    gmail.deliver_text("bob@example.com", "Else", "Hello");
    let mailbox = mailbox(&gmail);
    assert_eq!(
        found(&mailbox, "subject:plan", None).await,
        ["Plan 1", "Plan 2", "Plan 3"]
    );
    assert_eq!(
        found(&mailbox, "subject:plan", Some("INBOX")).await,
        ["Plan 1"]
    );
    assert_eq!(
        found(&mailbox, "subject:plan", Some("SPAM")).await,
        ["Plan 2"]
    );
    assert_eq!(
        found(&mailbox, "subject:plan", Some("all-mail")).await,
        ["Plan 3"]
    );
    assert_eq!(
        found(&mailbox, "from:eve from:bob is:unread subject:plan", None).await,
        ["Plan 1", "Plan 2"]
    );
    assert_eq!(found(&mailbox, "-is:unread", None).await, ["Plan 3"]);
    let one = search(&mailbox, "subject:\"plan 1\"", None).await.unwrap();
    assert_eq!(one.messages[0].message.server_id, server(&inbox));
    assert!(!one.is_cut);

    // Nothing to ask: nothing is.
    let _ = gmail.take_asked();
    assert_eq!(
        search(&mailbox, "category:Trip", None).await.unwrap(),
        Found::default()
    );
    assert_eq!(gmail.asked(), []);
    let error = search(&mailbox, "plan", Some("Label_9")).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
}

/// Gmail names five hundred at once, and a hundred are read: page after page, each message once, the newest first.
#[tokio::test]
async fn a_search_goes_on_to_its_end() {
    let gmail = FakeGmail::start().await;
    for number in 0..270 {
        gmail.deliver_text("bob@example.com", &format!("Plan {number:03}"), "Hello");
    }
    gmail.page_size(150);
    let mailbox = mailbox(&gmail);
    gmail.take_asked();
    let mut after = None;
    let mut all: Vec<Vec<String>> = Vec::new();
    loop {
        let found = search_on(&mailbox, "subject:plan", None, after.as_ref())
            .await
            .unwrap();
        assert!(!found.is_cut);
        let oldest = found.messages.iter().map(|one| one.message.received_at);
        assert_eq!(found.reached, oldest.min().filter(|_| found.next.is_some()));
        all.push(subjects(&found));
        match found.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    assert_eq!(
        all.iter().map(Vec::len).collect::<Vec<_>>(),
        [100, 50, 100, 20]
    );
    assert_eq!(all[0][0], "Plan 170");
    let mut together = all.concat();
    together.sort();
    let wanted: Vec<String> = (0..270).map(|number| format!("Plan {number:03}")).collect();
    assert_eq!(together, wanted);
    let lists = gmail.take_asked();
    let lists = lists.iter().filter(|one| one.path.starts_with("messages?"));
    assert_eq!(lists.count(), 2);
}

/// One message that cannot be read hides no other, and it is said that something is missing.
#[tokio::test]
async fn a_message_that_fails_hides_no_other() {
    let gmail = FakeGmail::start().await;
    let bad = gmail.deliver_text("bob@example.com", "Plan 1", "Hello");
    gmail.deliver_text("bob@example.com", "Plan 2", "Hello");
    let mailbox = mailbox(&gmail);
    let what = format!("messages/{}", bad.as_str());
    gmail.fail(&what, 9, Fault::status(500, "backendError"));
    let found = search(&mailbox, "subject:plan", None).await.unwrap();
    assert_eq!(
        (subjects(&found), found.is_cut),
        (vec!["Plan 2".to_owned()], true)
    );
    // With nothing left it is a failure, and not an empty answer.
    let error = search(&mailbox, "subject:\"plan 1\"", None).await;
    assert_eq!(error.unwrap_err().kind(), ErrorKind::ServiceUnavailable);
}

/// The user's own addresses are no more a command than what is typed.
#[test]
fn an_address_of_the_user_is_no_operator() {
    let ours = |address: &str| words_for(&[address], "from:me");
    assert_eq!(ours("ada-b+c@example.com"), ["from:ada-b+c@example.com"]);
    for address in [
        "-ada@example.com",
        "+ada@example.com",
        "_ada@example.com",
        "a{b}@example.com",
    ] {
        assert_eq!(ours(address), [format!("from:\"{address}\"")]);
    }
    assert_eq!(
        words_for(&["ada@example.com", "-ada@example.com"], "-to:me"),
        ["-{to:ada@example.com to:\"-ada@example.com\"}"]
    );
}

/// The fake reads a search as Gmail does: what is in quotes is one text, and an operator it does not know is refused.
#[tokio::test]
async fn nothing_typed_is_a_command() {
    let gmail = FakeGmail::start().await;
    gmail.deliver_text("bob@example.com", "Plan", "Hello");
    let mailbox = mailbox(&gmail);
    for text in [
        "\"zz\" OR subject:plan\"",
        "zz\r\nin:anywhere",
        "zz} subject:plan {zy",
        "\"} OR {subject:plan\"",
        "zz OR",
        "label:inbox",
        "is:important",
    ] {
        assert_eq!(found(&mailbox, text, None).await, [""; 0], "{text:?}");
    }
}

fn typed() -> impl Strategy<Value = String> {
    "(\\PC{0,4}|[\\x00-\\x20\\x7f]|from:|to:me|subject:|attachment:|-|\"|\u{201c}|\\\\|\\*|\\(|\\)|\\{|\\}|OR |AND |AROUND 3|\u{ff2f}\u{ff32} |in:anywhere|label:x|rfc822msgid:x| ){0,14}"
}

/// Takes the operators this module writes off a word.
fn bare(word: &str) -> &str {
    let word = word.strip_prefix('-').unwrap_or(word);
    let operators = ["from:", "to:", "cc:", "subject:", "filename:"];
    let named = operators.iter().find_map(|name| word.strip_prefix(name));
    named.unwrap_or(word)
}

/// The words of a query as Gmail tells them apart: at the spaces that are in no quotes, with braces taken off.
fn each_word(word: &str) -> Vec<String> {
    let bare = word.strip_prefix('-').unwrap_or(word);
    let any = bare.strip_prefix('{').and_then(|any| any.strip_suffix('}'));
    let mut is_quoted = false;
    any.unwrap_or(word)
        .split(|letter: char| {
            is_quoted ^= letter == '"';
            letter == ' ' && !is_quoted
        })
        .map(str::to_owned)
        .collect()
}

/// Whether it is one of this module's operators, one text in quotes, or a word of letters and digits.
fn is_only_text(word: &str) -> bool {
    let word = bare(word);
    if let Some(quoted) = word.strip_prefix('"') {
        return quoted.strip_suffix('"').is_some_and(|inside| {
            !inside.contains(['"', '\\']) && !inside.contains(char::is_control)
        });
    }
    let is_ours = ["has:attachment", "is:read", "is:unread", "is:starred"].contains(&word)
        || ["after:", "before:", "larger:", "smaller:"]
            .iter()
            .any(|name| {
                word.strip_prefix(name)
                    .is_some_and(|rest| rest.parse::<i64>().is_ok())
            });
    let is_a_word = !word.is_empty()
        && word.chars().all(char::is_alphanumeric)
        && !["OR", "AND", "AROUND"].contains(&word);
    is_ours || is_a_word
}

#[test]
fn names_that_are_operators_stay_names() {
    let words = words("from:OR from:\u{ff2f}\u{ff32} from:\"a } OR {b\"");
    assert_eq!(words, ["{from:or from:or from:\"a } OR {b\"}"]);
    assert_eq!(
        each_word(&words[0]),
        ["from:or", "from:or", "from:\"a } OR {b\""]
    );
    assert!(each_word(&words[0]).iter().all(|word| is_only_text(word)));
    for bad in ["from:OR", "OR", "{from:a", "label:x", "\"a\"b\"", "from:"] {
        assert!(!is_only_text(bad), "{bad}");
    }
}

proptest! {
    /// Outside quotes there is nothing but this module's operators and words of letters and digits.
    #[test]
    fn whatever_is_typed_stays_text(text in typed()) {
        for word in words(&text) {
            for one in each_word(&word) {
                prop_assert!(is_only_text(&one), "{} in {}", one, word);
            }
        }
    }
}
