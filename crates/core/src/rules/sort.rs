//! Runs rules on this computer: on new mail by themselves, and on the Inbox when the user asks.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use my_mail_model::{AccountId, MailAction, MessageId, Rule, RuleFolder, Timestamp};
use my_mail_model::{ServerId, address_key, rule_text};
use my_mail_provider::{Client, ErrorKind};
use my_mail_sanitize::Limits;
use my_mail_store::{
    Acted, BodyKind, KeptRule, RuleDoes, RuleLook, RuleMail, RuleRun, Store, StoreError, Touched,
    mail_actions,
};

use super::fits::{Course, Fit, Seen, Text, Turn, course, fits};
use crate::mail::Mailbox;

/// How many messages are looked at at once.
const PIECE: u32 = 50;
/// How often a text the server fails to give is asked for.
const TRIES: u32 = 3;
/// As much of a text as is looked at.
const MOST_TEXT: usize = 1024 * 1024;

/// What sorting new mail did.
#[derive(Debug, Default)]
pub(super) struct Sorted {
    pub(super) touched: Touched,
    /// When the next message is to be looked at again.
    pub(super) later: Option<Timestamp>,
}

enum Found {
    Is(Text),
    /// Ask again later; `true`: the server failed, which counts.
    Later(bool),
}

/// The rules that sort here now, with what they do; `None`: one that can do nothing, as its folder is gone. It is gone through all the same:
/// what it would have moved stays in the Inbox, and is not left to the rules after it.
fn active(rules: &[KeptRule]) -> Vec<(&KeptRule, Option<Vec<MailAction>>)> {
    let active = rules.iter().filter(|rule| !rule.at_server && rule.is_on);
    let does = |rule: &KeptRule| (!rule.is_folder_gone()).then(|| mail_actions(&rule.rule));
    active.map(|rule| (rule, does(rule).flatten())).collect()
}

/// The user's own addresses, as rules compare them.
pub(super) fn mine(addresses: &[String]) -> Vec<String> {
    addresses
        .iter()
        .map(|address| address_key(address))
        .collect()
}

/// Gives every message that waits its turn. A message whose text is not to be had now waits for `again`.
pub(super) async fn sort<M: Mailbox>(
    store: &Store,
    client: Option<&Client<M>>,
    account: AccountId,
    again: Duration,
) -> Result<Sorted, StoreError> {
    let mut sorted = Sorted::default();
    loop {
        let (mails, later) = store.rule_mail(account, PIECE, Timestamp::now()).await?;
        sorted.later = later;
        if mails.is_empty() {
            return Ok(sorted);
        }
        let kept = store.rules(account).await?;
        let rules = active(&kept);
        let addresses = store.account_addresses(account).await?;
        let mine = mine(&addresses);
        let turns: Vec<_> = rules
            .iter()
            .map(|(rule, actions)| Turn {
                rule: &rule.rule,
                since: rule.since,
                is_broken: actions.is_none(),
            })
            .collect();
        let mut finished = Vec::with_capacity(mails.len());
        let mut unread: BTreeSet<usize> = BTreeSet::new();
        let mut does: BTreeMap<(usize, bool), Vec<MessageId>> = BTreeMap::new();
        for mail in mails {
            // Somebody was quicker: it is where they want it.
            if !mail.is_in_inbox {
                finished.push(mail);
                continue;
            }
            let mut now = course(&turns, &Seen::new(&mail, Text::NotAsked), &mine);
            let asks = now == Course::AskText;
            if asks {
                let text = match text(store, client, &mail).await? {
                    Found::Is(text) => text,
                    Found::Later(failed) if !failed || mail.tries + 1 < TRIES => {
                        let at = after(again);
                        store.rule_mail_later(mail.id, failed, at).await?;
                        continue;
                    }
                    Found::Later(_) => Text::Unreadable,
                };
                now = course(&turns, &Seen::new(&mail, text), &mine);
            }
            if let Course::Does { rules: all, unsure } = now {
                for one in all {
                    does.entry(one).or_default().push(mail.id);
                }
                // Without a word when it is not the text: some servers don't say how large a message is.
                unread.extend(unsure.filter(|_| asks));
            }
            finished.push(mail);
        }
        let does = does.into_iter().map(|((at, with_place), messages)| {
            let (rule, actions) = &rules[at];
            let is_place =
                |action: &MailAction| matches!(action, MailAction::MoveTo(_) | MailAction::Delete);
            let actions = actions
                .iter()
                .flatten()
                .filter(|action| with_place || !is_place(action));
            RuleDoes {
                rule: rule.id,
                actions: actions.cloned().collect(),
                messages,
            }
        });
        let stamps = rules.iter().map(|(rule, _)| rule.stamp()).collect();
        let unread = unread.into_iter().map(|at| rules[at].0.id).collect();
        let look = RuleLook {
            addresses,
            mails: finished,
        };
        let done = store
            .rules_did(
                account,
                stamps,
                does.collect(),
                unread,
                look,
                Timestamp::now(),
            )
            .await?;
        // The user changed a rule meanwhile: the same messages are looked at once more, by the rules of now. A message that changed meanwhile
        // still waits, and comes again too.
        let Some(touched) = done else {
            continue;
        };
        sorted.touched.messages.extend(touched.messages);
        sorted.touched.removed.extend(touched.removed);
        sorted.touched.accounts.extend(touched.accounts);
    }
}

fn after(wait: Duration) -> Timestamp {
    let wait = i64::try_from(wait.as_millis()).unwrap_or(i64::MAX);
    Timestamp::from_unix_millis(Timestamp::now().unix_millis().saturating_add(wait))
}

/// The text of a message: as it is kept here, else from the server.
async fn text<M: Mailbox>(
    store: &Store,
    client: Option<&Client<M>>,
    mail: &RuleMail,
) -> Result<Found, StoreError> {
    if let Some(text) = text_here(store, mail.id).await? {
        return Ok(Found::Is(text));
    }
    let Some(client) = client else {
        return Ok(Found::Later(false));
    };
    Ok(match ask(client, &mail.server_id).await {
        Ok(Some((kind, content))) => Found::Is(words(kind, content).await),
        // It is gone, which the next look at the folder says.
        Ok(None) => Found::Later(true),
        Err(is_answer) => Found::Later(is_answer),
    })
}

/// `Err(true)`: the server has it and does not give it; `Err(false)`: it could not be asked.
async fn ask<M: Mailbox>(
    client: &Client<M>,
    id: &ServerId,
) -> Result<Option<(BodyKind, String)>, bool> {
    match client.body(id).await {
        Ok(body) => Ok(body.map(|body| (body.kind, body.content))),
        Err(error) => {
            tracing::debug!(kind = ?error.kind(), "a text for a rule could not be read");
            Err(!matches!(
                error.kind(),
                ErrorKind::Offline
                    | ErrorKind::PrivateServer
                    | ErrorKind::NotSecure
                    | ErrorKind::Throttled
                    | ErrorKind::ServiceUnavailable
                    | ErrorKind::SignInAgain
                    | ErrorKind::PermissionMissing
                    | ErrorKind::MailboxUnavailable
                    | ErrorKind::Cancelled
            ))
        }
    }
}

async fn text_here(store: &Store, id: MessageId) -> Result<Option<Text>, StoreError> {
    Ok(match store.body(id).await? {
        Some((body, true)) => Some(words(body.kind, body.content).await),
        _ => None,
    })
}

/// A text as rules compare it, made off the runtime's threads: it can be long.
async fn words(kind: BodyKind, content: String) -> Text {
    let made = tokio::task::spawn_blocking(move || {
        let limits = Limits {
            max_output_bytes: MOST_TEXT,
            ..Limits::default()
        };
        match kind {
            BodyKind::Html => {
                let plain = my_mail_sanitize::plain_text(&content, &limits);
                // It ends before the character that would be too much, which has four bytes at most.
                let is_whole = content.len() <= limits.max_input_bytes
                    && plain.len() + 4 <= limits.max_output_bytes;
                Text::Is(rule_text(&plain), is_whole)
            }
            BodyKind::Text => Text::Is(rule_text(&content), true),
        }
    });
    made.await.unwrap_or(Text::Unreadable)
}

/// The messages in the Inbox a rule fits, the newest first.
#[derive(Debug, Default)]
pub(super) struct Fitting {
    /// What was looked at, of those it fits.
    pub(super) look: RuleLook,
    /// How many nobody can tell.
    pub(super) unread: u32,
}

/// Looks through the Inbox. Without a client only texts that are kept here are read. `tell` hears how many there are and how far it is.
pub(super) async fn find<M: Mailbox>(
    store: &Store,
    client: Option<&Client<M>>,
    account: AccountId,
    rule: &Rule<RuleFolder>,
    tell: impl Fn(u32, u8),
) -> Result<Fitting, StoreError> {
    let ids = store.inbox_for_rules(account).await?;
    let mut fitting = Fitting::default();
    fitting.look.addresses = store.account_addresses(account).await?;
    look_at(store, client, rule, &ids, &mut fitting, tell).await?;
    Ok(fitting)
}

/// Looks at the messages `ids`, by the addresses in `fitting`, and adds those the rule fits.
async fn look_at<M: Mailbox>(
    store: &Store,
    client: Option<&Client<M>>,
    rule: &Rule<RuleFolder>,
    ids: &[MessageId],
    fitting: &mut Fitting,
    tell: impl Fn(u32, u8),
) -> Result<(), StoreError> {
    let mine = mine(&fitting.look.addresses);
    let all = u32::try_from(ids.len()).unwrap_or(u32::MAX);
    let mut done = 0_usize;
    let mut told = None;
    for piece in ids.chunks(100) {
        for mail in store.mails_for_rules(piece.to_vec()).await? {
            let percent = u8::try_from(done * 100 / ids.len().max(1)).unwrap_or(100);
            if told != Some(percent) {
                tell(all, percent);
                told = Some(percent);
            }
            done += 1;
            let mut fit = fits(rule, &Seen::new(&mail, Text::NotAsked), &mine);
            if fit == Fit::AskText {
                let text = match text(store, client, &mail).await? {
                    Found::Is(text) => text,
                    Found::Later(_) => Text::Unreadable,
                };
                fit = fits(rule, &Seen::new(&mail, text), &mine);
            }
            match fit {
                Fit::Yes => fitting.look.mails.push(mail),
                Fit::Unknown | Fit::AskText => fitting.unread += 1,
                Fit::No => {}
            }
        }
    }
    Ok(())
}

/// Runs a rule on the Inbox: all of it in one step the user can undo, so that stopping before leaves nothing half done. `None`: the rule was
/// changed meanwhile, and nothing was done. What changed about a message meanwhile is looked at again first.
pub(super) async fn run<M: Mailbox>(
    store: &Store,
    client: Option<&Client<M>>,
    rule: &KeptRule,
    tell: impl Fn(u32, u8),
) -> Result<Option<(Acted, u32)>, StoreError> {
    let Some(actions) = mail_actions(&rule.rule) else {
        return Ok(Some((Acted::default(), 0)));
    };
    let mut fitting = find(store, client, rule.account, &rule.rule, tell).await?;
    loop {
        if fitting.look.mails.is_empty() {
            return Ok(Some((Acted::default(), fitting.unread)));
        }
        let (look, actions) = (fitting.look.clone(), actions.clone());
        let ran = store
            .run_rule(rule.stamp(), look, actions, Timestamp::now())
            .await?;
        match ran {
            RuleRun::Done(acted) => return Ok(Some((*acted, fitting.unread))),
            RuleRun::OtherRule => return Ok(None),
            RuleRun::LookAgain(ids) => {
                let again: BTreeSet<MessageId> = ids.iter().copied().collect();
                fitting.look.mails.retain(|mail| !again.contains(&mail.id));
                fitting.look.addresses = store.account_addresses(rule.account).await?;
                look_at(store, client, &rule.rule, &ids, &mut fitting, |_, _| {}).await?;
            }
        }
    }
}
