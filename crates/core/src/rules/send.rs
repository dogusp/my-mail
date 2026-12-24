//! Brings the rules at a server and those here together: sends what waits, one thing after the other, then reads the list.

use std::collections::HashSet;

use my_mail_model::{AccountId, RuleId, ServerId, Timestamp};
use my_mail_provider::{Client, ErrorKind, ProviderError, RuleOutcome, RulesAt, ServerRules};
use my_mail_store::{RuleProblem, RuleSent, RuleWork, Store, StoreError};

use crate::mail::Mailbox;

/// More than this in a row is a server that takes everything and keeps nothing.
const MOST_STEPS: usize = 500;

/// How it ended.
#[derive(Debug)]
pub(super) enum Ended {
    /// Everything was sent that could be.
    Well,
    /// The same, but a rule the user wanted back while it was being deleted is gone for good.
    Lost,
    /// The organisation lets nobody change rules from here. What waited is dropped.
    Forbidden,
    /// The server could not be asked.
    Server(ProviderError),
    /// The database could not be asked.
    Store(StoreError),
}

impl From<StoreError> for Ended {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

impl From<ProviderError> for Ended {
    fn from(error: ProviderError) -> Self {
        Self::Server(error)
    }
}

/// What an error means for a change.
#[derive(Debug, PartialEq, Eq)]
enum Means {
    Forbidden,
    /// Nothing is wrong with the rule: ask again later.
    Later,
    NotThere,
    Refused,
}

fn means(error: &ProviderError) -> Means {
    match error.kind() {
        ErrorKind::AccessDenied | ErrorKind::BlockedByAdmin => Means::Forbidden,
        ErrorKind::NotFound => Means::NotThere,
        ErrorKind::SignInAgain
        | ErrorKind::PermissionMissing
        | ErrorKind::ApiDisabled
        | ErrorKind::Offline
        | ErrorKind::NotSecure
        | ErrorKind::PrivateServer
        | ErrorKind::Throttled
        | ErrorKind::ServiceUnavailable
        | ErrorKind::MailboxUnavailable
        | ErrorKind::OutcomeUnknown
        | ErrorKind::Cancelled => Means::Later,
        _ => Means::Refused,
    }
}

/// Sends what waits of `account`, and reads the list when `lists` or something was sent.
pub(super) async fn sync<M: Mailbox>(
    store: &Store,
    client: &Client<M>,
    account: AccountId,
    lists: bool,
) -> Ended {
    match go(store, client, account, lists).await {
        Ok(ended) | Err(ended) => ended,
    }
}

async fn go<M: Mailbox>(
    store: &Store,
    client: &Client<M>,
    account: AccountId,
    lists: bool,
) -> Result<Ended, Ended> {
    let Some(rules) = client.rules() else {
        return Ok(Ended::Well);
    };
    let known: HashSet<ServerId> = store
        .folders(account)
        .await?
        .into_iter()
        .map(|folder| folder.server_id)
        .collect();
    let (mut lists, mut ended) = (lists, Ended::Well);
    for _ in 0..MOST_STEPS {
        let Some(work) = store.next_rule_work(account, Timestamp::now()).await? else {
            break;
        };
        lists = true;
        match send(store, &rules, account, work, &known).await? {
            Sending::Went => {}
            Sending::Lost => ended = Ended::Lost,
            Sending::Forbidden => {
                store.drop_rule_changes(account).await?;
                ended = Ended::Forbidden;
                break;
            }
        }
    }
    if lists {
        let there = rules.list(&known).await?;
        store.rules_listed(account, there, Timestamp::now()).await?;
    }
    Ok(ended)
}

/// What became of one thing that was sent.
enum Sending {
    /// It was answered, and the answer is kept.
    Went,
    /// It was a deletion the user took back too late.
    Lost,
    /// Changing rules is not allowed.
    Forbidden,
}

/// Sends one thing.
async fn send<M: Mailbox>(
    store: &Store,
    rules: &ServerRules<'_, M>,
    account: AccountId,
    work: RuleWork,
    known: &HashSet<ServerId>,
) -> Result<Sending, Ended> {
    let (id, version, answer, is_about_place) = match work {
        RuleWork::Order(ids) => {
            return match rules.order(&ids).await {
                Ok(()) => {
                    store.rules_ordered(account, ids).await?;
                    Ok(Sending::Went)
                }
                Err(error) => match means(&error) {
                    Means::Forbidden => Ok(Sending::Forbidden),
                    Means::Later => Err(error.into()),
                    // The order of the server is what is shown then.
                    Means::NotThere | Means::Refused => {
                        store.rules_ordered(account, ids).await?;
                        Ok(Sending::Went)
                    }
                },
            };
        }
        RuleWork::Create {
            id,
            version,
            rule,
            before,
        } => {
            let was_asked = before.is_some();
            let before = match before {
                Some(before) => before,
                None => note_those_before(store, rules, id, known).await?,
            };
            let made = rules.create(&rule, &before, was_asked).await;
            (id, version, made, true)
        }
        RuleWork::Change {
            id,
            version,
            server,
            seen,
            rule,
        } => {
            let changed = rules.change(&server, &seen, &rule).await;
            (id, version, changed, true)
        }
        RuleWork::Switch {
            id,
            version,
            server,
            seen,
            is_on,
        } => {
            let switched = rules.switch(&server, &seen, is_on).await;
            (id, version, switched, false)
        }
        RuleWork::Delete {
            id,
            version,
            server,
            seen,
            seen_on,
        } => {
            let deleted = rules.delete(&server, &seen, seen_on).await;
            match deleted {
                Ok(RuleOutcome::Gone) => {
                    let is_kept = store.rule_sent(id, version, RuleSent::Deleted).await?;
                    return Ok(if is_kept {
                        Sending::Went
                    } else {
                        Sending::Lost
                    });
                }
                other => (id, version, other, false),
            }
        }
    };
    let sent = match answer {
        Ok(RuleOutcome::Done(rule)) => RuleSent::Done(rule),
        Ok(RuleOutcome::Differently(rule)) => RuleSent::Differently(rule),
        Ok(RuleOutcome::ChangedElsewhere(rule)) => RuleSent::ChangedElsewhere(rule),
        Ok(RuleOutcome::Gone) => RuleSent::Gone,
        Err(error) => match means(&error) {
            Means::Forbidden => return Ok(Sending::Forbidden),
            Means::Later => return Err(error.into()),
            Means::NotThere if is_about_place => RuleSent::Refused(RuleProblem::FolderGone),
            Means::NotThere => RuleSent::Gone,
            Means::Refused => {
                tracing::debug!(kind = ?error.kind(), "the server did not take a rule");
                RuleSent::Refused(RuleProblem::Refused)
            }
        },
    };
    store.rule_sent(id, version, sent).await?;
    Ok(Sending::Went)
}

/// Writes down the rules there are, right before a new one is asked for the first time.
async fn note_those_before<M: Mailbox>(
    store: &Store,
    rules: &ServerRules<'_, M>,
    id: RuleId,
    known: &HashSet<ServerId>,
) -> Result<Vec<String>, Ended> {
    // Google has no two of the same, so nothing has to be told apart there.
    let before: Vec<String> = if rules.at() == RulesAt::Google {
        Vec::new()
    } else {
        let there = rules.list(known).await?;
        there.into_iter().map(|rule| rule.id).collect()
    };
    store.rule_begins(id, before.clone()).await?;
    Ok(before)
}
