//! Rules for new mail that the server runs, in the one form for a rule ([`Rule`]), whichever server it is.
//!
//! - **What prevents a rule from running there** is [`rule_obstacles`], which asks nobody.
//! - **Nothing is changed that says something else by now** than the user saw: [`ServerRule::said`] is kept with what is shown, and given
//!   back with a change.
//! - **A creation is never made twice.** Microsoft gives a rule no name of ours, so the ids there were before are noted before it is asked,
//!   and a rule that is there since and says the same is the one ([`ServerRules::create`]).
//! - What a rule says that this form has no words for is [`ServerRule::lock`]: it is shown, and never written.

use std::collections::{HashMap, HashSet};

use my_mail_graph::{
    self as graph, AccessTokens, ForwardKind, GraphClient, MailKind, RuleAction as GraphAction,
    RuleId, RuleLock as GraphLock, RuleRecord, RuleTest as GraphTest, RuleWish, Sensitivity, ToMe,
    WishedAction,
};
use my_mail_model::{
    Importance, Rule, RuleAction, RuleLine, RuleLock, RuleMailKind, RulePerson, RulePrivacy,
    RuleTest, RuleToMe, ServerId,
};
use my_mail_store::ServerRule;
use serde_json::json;

use crate::error::{ErrorKind, ProviderError};
use crate::gmail::{
    FilterDraft, FilterLock, FilterObstacle, FilterOutcome, FilterRule, GmailMailbox, obstacles,
};

/// Whose rules they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RulesAt {
    /// Microsoft's: they have names, an order and a switch.
    Microsoft,
    /// Google's filters: they have none of these.
    Google,
}

/// What keeps a rule from running at the server. Each names its lines, so that the editor can say which to take away.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RuleObstacle {
    /// One condition is to be enough, and these are about something else than the first.
    OneOfDifferentFields(Vec<RuleLine>),
    /// All conditions are to be met, and these ask for a field once more.
    FieldTwice(Vec<RuleLine>),
    /// The server cannot look for this.
    NoSuchTest(RuleLine),
    /// The server cannot do this.
    NoSuchAction(RuleLine),
    /// The second folder, importance or label of a rule that can have one.
    SecondOfItsKind(RuleLine),
    /// A rule gives one label there, and these are more.
    OneLabel(Vec<RuleLine>),
    /// A word is longer than the server takes.
    TooLong(RuleLine),
    /// All conditions together are longer than the server takes.
    AllTooLong,
    /// Its label or folder is not there.
    FolderGone(RuleLine),
    /// The rules there have no order, so none can end the others.
    NoOrder,
    /// The server takes no rule for every message.
    EveryMessage,
    /// It does nothing.
    NothingToDo,
}

/// What became of a change to a rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleOutcome {
    /// Done; the rule as it is now. It can have another id.
    Done(Box<ServerRule>),
    /// The server took it, and the rule says something else than was asked.
    Differently(Box<ServerRule>),
    /// Not done: it says something else than the user saw.
    ChangedElsewhere(Box<ServerRule>),
    /// Not done: it is not there any more.
    Gone,
}

/// What prevents `rule` from running at the server, without asking it; nothing when it can.
#[must_use]
pub fn rule_obstacles(at: RulesAt, rule: &Rule<ServerId>) -> Vec<RuleObstacle> {
    let Some(wish) = wish_of(rule) else {
        let lines = rule.actions.iter().enumerate();
        let gone = lines.filter(|(_, action)| action.folder().is_some_and(|id| !is_id(id)));
        return gone
            .map(|(at, _)| RuleObstacle::FolderGone(RuleLine::Action(at)))
            .collect();
    };
    let mut found = unsure_domains(rule);
    let of_server = match at {
        RulesAt::Google => obstacles(&wish).into_iter().map(of_google).collect(),
        RulesAt::Microsoft => {
            let mut found: Vec<RuleObstacle> = match wish.for_microsoft() {
                Ok(_) => Vec::new(),
                Err(obstacles) => obstacles.into_iter().map(of_microsoft).collect(),
            };
            if rule.actions.is_empty() {
                found.push(RuleObstacle::NothingToDo);
            }
            found
        }
    };
    for obstacle in of_server {
        if !found.contains(&obstacle) {
            found.push(obstacle);
        }
    }
    found
}

/// The lines with a domain that is read in other letters than it is sent in ("münchen.example" is "xn--mnchen-3ya.example"). Neither
/// server says which of the two its rules compare, and one that never fits protects nothing; this computer knows both.
fn unsure_domains(rule: &Rule<ServerId>) -> Vec<RuleObstacle> {
    let is_unsure = |text: &str| {
        text.rsplit_once('@')
            .is_some_and(|(_, domain)| !domain.is_ascii() || domain.contains("xn--"))
    };
    let of = |tests: &[RuleTest], line: fn(usize) -> RuleLine| {
        let has_one = |test: &RuleTest| {
            let words = match test {
                RuleTest::FromHas(words) | RuleTest::SentToHas(words) => &words[..],
                _ => &[],
            };
            test.people().iter().any(|one| is_unsure(&one.address))
                || words.iter().any(|word| is_unsure(word))
        };
        let lines = tests.iter().enumerate().filter(|(_, test)| has_one(test));
        lines
            .map(|(at, _)| RuleObstacle::NoSuchTest(line(at)))
            .collect::<Vec<_>>()
    };
    let mut found = of(&rule.tests, RuleLine::Test);
    found.extend(of(&rule.exceptions, RuleLine::Exception));
    found
}

fn is_id(id: &ServerId) -> bool {
    graph::FolderId::from_stored(id.as_str()).is_some()
}

fn line(line: graph::RuleLine) -> RuleLine {
    match line {
        graph::RuleLine::Test(at) => RuleLine::Test(at),
        graph::RuleLine::Exception(at) => RuleLine::Exception(at),
        graph::RuleLine::Action(at) => RuleLine::Action(at),
    }
}

fn lines(lines: Vec<graph::RuleLine>) -> Vec<RuleLine> {
    lines.into_iter().map(line).collect()
}

fn of_microsoft(obstacle: graph::RuleObstacle) -> RuleObstacle {
    use graph::RuleObstacle as There;
    match obstacle {
        There::OneOfDifferentFields(others) => RuleObstacle::OneOfDifferentFields(lines(others)),
        There::FieldTwice(again) => RuleObstacle::FieldTwice(lines(again)),
        There::NoSuchAction(at) => RuleObstacle::NoSuchAction(line(at)),
        There::SecondOfItsKind(at) => RuleObstacle::SecondOfItsKind(line(at)),
        There::TooLong(at) => RuleObstacle::TooLong(line(at)),
    }
}

fn of_google(obstacle: FilterObstacle) -> RuleObstacle {
    match obstacle {
        FilterObstacle::NoSuchTest(at) => RuleObstacle::NoSuchTest(line(at)),
        FilterObstacle::NoSuchAction(at) => RuleObstacle::NoSuchAction(line(at)),
        FilterObstacle::OneLabel(all) => RuleObstacle::OneLabel(lines(all)),
        FilterObstacle::SecondPlace(at) => RuleObstacle::SecondOfItsKind(line(at)),
        FilterObstacle::LabelIsGone(at) => RuleObstacle::FolderGone(line(at)),
        FilterObstacle::NoOrder => RuleObstacle::NoOrder,
        FilterObstacle::EveryMessage => RuleObstacle::EveryMessage,
        FilterObstacle::NothingToDo => RuleObstacle::NothingToDo,
        FilterObstacle::TooLong => RuleObstacle::AllTooLong,
    }
}

// ----- The form, there and back -----

const KINDS: [(RuleMailKind, MailKind); 11] = [
    (RuleMailKind::ApprovalRequest, MailKind::ApprovalRequest),
    (RuleMailKind::AutomaticForward, MailKind::AutomaticForward),
    (RuleMailKind::AutomaticReply, MailKind::AutomaticReply),
    (RuleMailKind::Encrypted, MailKind::Encrypted),
    (RuleMailKind::MeetingRequest, MailKind::MeetingRequest),
    (RuleMailKind::MeetingResponse, MailKind::MeetingResponse),
    (RuleMailKind::NonDeliveryReport, MailKind::NonDeliveryReport),
    (
        RuleMailKind::PermissionControlled,
        MailKind::PermissionControlled,
    ),
    (RuleMailKind::ReadReceipt, MailKind::ReadReceipt),
    (RuleMailKind::Signed, MailKind::Signed),
    (RuleMailKind::Voicemail, MailKind::Voicemail),
];

fn importance_there(importance: Importance) -> graph::Importance {
    match importance {
        Importance::Low => graph::Importance::Low,
        Importance::Normal => graph::Importance::Normal,
        Importance::High => graph::Importance::High,
    }
}

/// `None` for one that came after this was written.
fn importance_here(importance: graph::Importance) -> Option<Importance> {
    match importance {
        graph::Importance::Low => Some(Importance::Low),
        graph::Importance::Normal => Some(Importance::Normal),
        graph::Importance::High => Some(Importance::High),
        _ => None,
    }
}

fn test_there(test: &RuleTest) -> GraphTest {
    let people = |people: &[RulePerson]| {
        let person = |one: &RulePerson| graph::Mailbox {
            name: one.name.clone(),
            address: one.address.clone(),
        };
        people.iter().map(person).collect()
    };
    match test {
        RuleTest::From(list) => GraphTest::From(people(list)),
        RuleTest::FromHas(words) => GraphTest::FromHas(words.clone()),
        RuleTest::SentTo(list) => GraphTest::SentTo(people(list)),
        RuleTest::SentToHas(words) => GraphTest::SentToHas(words.clone()),
        RuleTest::SubjectHas(words) => GraphTest::SubjectHas(words.clone()),
        RuleTest::TextHas(words) => GraphTest::BodyHas(words.clone()),
        RuleTest::SubjectOrTextHas(words) => GraphTest::SubjectOrBodyHas(words.clone()),
        RuleTest::HeadersHave(words) => GraphTest::HeadersHave(words.clone()),
        RuleTest::InCategory(names) => GraphTest::InCategory(names.clone()),
        RuleTest::WithFiles => GraphTest::WithFiles,
        RuleTest::OfImportance(importance) => {
            GraphTest::OfImportance(importance_there(*importance))
        }
        RuleTest::OfPrivacy(privacy) => GraphTest::OfSensitivity(match privacy {
            RulePrivacy::Normal => Sensitivity::Normal,
            RulePrivacy::Personal => Sensitivity::Personal,
            RulePrivacy::Private => Sensitivity::Private,
            RulePrivacy::Confidential => Sensitivity::Confidential,
        }),
        RuleTest::ToMe(how) => GraphTest::ToMe(match how {
            RuleToMe::To => ToMe::To,
            RuleToMe::Cc => ToMe::Cc,
            RuleToMe::ToOrCc => ToMe::ToOrCc,
            RuleToMe::Only => ToMe::Only,
            RuleToMe::Not => ToMe::Not,
        }),
        RuleTest::OfKind(kind) => {
            let there = KINDS.iter().find(|(here, _)| here == kind);
            // Every kind is in the list, which a test goes through.
            GraphTest::OfKind(there.map_or(MailKind::Signed, |(_, there)| *there))
        }
        RuleTest::FlaggedFor(flag) => GraphTest::FlaggedFor(flag.clone()),
        RuleTest::Size { least, most } => GraphTest::Size(*least, *most),
    }
}

fn test_here(test: &GraphTest) -> Option<RuleTest> {
    let people = |people: &[graph::Mailbox]| {
        let person = |one: &graph::Mailbox| RulePerson {
            name: one.name.clone(),
            address: one.address.clone(),
        };
        people.iter().map(person).collect()
    };
    Some(match test {
        GraphTest::From(list) => RuleTest::From(people(list)),
        GraphTest::FromHas(words) => RuleTest::FromHas(words.clone()),
        GraphTest::SentTo(list) => RuleTest::SentTo(people(list)),
        GraphTest::SentToHas(words) => RuleTest::SentToHas(words.clone()),
        GraphTest::SubjectHas(words) => RuleTest::SubjectHas(words.clone()),
        GraphTest::BodyHas(words) => RuleTest::TextHas(words.clone()),
        GraphTest::SubjectOrBodyHas(words) => RuleTest::SubjectOrTextHas(words.clone()),
        GraphTest::HeadersHave(words) => RuleTest::HeadersHave(words.clone()),
        GraphTest::InCategory(names) => RuleTest::InCategory(names.clone()),
        GraphTest::WithFiles => RuleTest::WithFiles,
        GraphTest::OfImportance(importance) => {
            RuleTest::OfImportance(importance_here(*importance)?)
        }
        GraphTest::OfSensitivity(sensitivity) => RuleTest::OfPrivacy(match sensitivity {
            Sensitivity::Normal => RulePrivacy::Normal,
            Sensitivity::Personal => RulePrivacy::Personal,
            Sensitivity::Private => RulePrivacy::Private,
            Sensitivity::Confidential => RulePrivacy::Confidential,
        }),
        GraphTest::ToMe(how) => RuleTest::ToMe(match how {
            ToMe::To => RuleToMe::To,
            ToMe::Cc => RuleToMe::Cc,
            ToMe::ToOrCc => RuleToMe::ToOrCc,
            ToMe::Only => RuleToMe::Only,
            ToMe::Not => RuleToMe::Not,
        }),
        GraphTest::OfKind(kind) => {
            RuleTest::OfKind(KINDS.iter().find(|(_, there)| there == kind)?.0)
        }
        GraphTest::FlaggedFor(flag) => RuleTest::FlaggedFor(flag.clone()),
        GraphTest::Size(least, most) => RuleTest::Size {
            least: *least,
            most: *most,
        },
    })
}

/// `None` when a folder has an id no server gives.
fn wish_of(rule: &Rule<ServerId>) -> Option<RuleWish> {
    let folder = |id: &ServerId| graph::FolderId::from_stored(id.as_str());
    let action = |action: &RuleAction<ServerId>| {
        Some(WishedAction::Do(match action {
            RuleAction::Flag => return Some(WishedAction::Flag),
            RuleAction::MoveTo(id) => GraphAction::MoveTo(folder(id)?),
            RuleAction::CopyTo(id) => GraphAction::CopyTo(folder(id)?),
            RuleAction::Delete => GraphAction::Delete,
            RuleAction::MarkRead => GraphAction::MarkRead,
            RuleAction::SetImportance(importance) => {
                GraphAction::SetImportance(importance_there(*importance))
            }
            RuleAction::Categorise(names) => GraphAction::Categorise(names.clone()),
        }))
    };
    Some(RuleWish {
        name: rule.name.clone(),
        tests: rule.tests.iter().map(test_there).collect(),
        one_is_enough: rule.one_is_enough,
        exceptions: rule.exceptions.iter().map(test_there).collect(),
        actions: rule.actions.iter().map(action).collect::<Option<_>>()?,
        stops: rule.stops,
    })
}

/// The rule in our words, and whether every part of it is in there.
fn read(wish: &RuleWish) -> (Rule<ServerId>, bool) {
    let action = |action: &WishedAction| {
        Some(match action {
            WishedAction::Flag => RuleAction::Flag,
            WishedAction::Do(action) => match action {
                GraphAction::MoveTo(id) => RuleAction::MoveTo(id.as_str().parse().ok()?),
                GraphAction::CopyTo(id) => RuleAction::CopyTo(id.as_str().parse().ok()?),
                GraphAction::Delete => RuleAction::Delete,
                GraphAction::MarkRead => RuleAction::MarkRead,
                GraphAction::SetImportance(importance) => {
                    RuleAction::SetImportance(importance_here(*importance)?)
                }
                GraphAction::Categorise(names) => RuleAction::Categorise(names.clone()),
            },
        })
    };
    let rule = Rule {
        name: wish.name.clone(),
        tests: wish.tests.iter().filter_map(test_here).collect(),
        one_is_enough: wish.one_is_enough,
        exceptions: wish.exceptions.iter().filter_map(test_here).collect(),
        actions: wish.actions.iter().filter_map(action).collect(),
        stops: wish.stops,
    };
    let is_whole = rule.tests.len() == wish.tests.len()
        && rule.exceptions.len() == wish.exceptions.len()
        && rule.actions.len() == wish.actions.len();
    (rule, is_whole)
}

fn nothing() -> Rule<ServerId> {
    Rule {
        name: String::new(),
        tests: Vec::new(),
        one_is_enough: false,
        exceptions: Vec::new(),
        actions: Vec::new(),
        stops: false,
    }
}

// ----- What the servers have -----

/// Everything a rule of Microsoft's says, locked parts included.
fn said_by(record: &RuleRecord, rule: &Rule<ServerId>) -> String {
    let forwards = record.forwards.iter().map(|forward| {
        let kind = match forward.kind {
            ForwardKind::Forward => "forward",
            ForwardKind::AsAttachment => "attachment",
            ForwardKind::Redirect => "redirect",
        };
        let to: Vec<&str> = forward.to.iter().map(|one| one.address.as_str()).collect();
        json!([kind, to])
    });
    let folders: Vec<&str> = record.folders().map(graph::FolderId::as_str).collect();
    let rule = rule
        .clone()
        .with_folders(|_| Ok::<_, std::convert::Infallible>(String::new()));
    let Ok(rule) = rule;
    json!({
        "rule": rule,
        "folders": folders,
        "forwards": forwards.collect::<Vec<_>>(),
        "deletes": record.deletes_for_good,
        "unknown": record.unknown,
    })
    .to_string()
}

fn of_filter(filter: &FilterRule) -> ServerRule {
    let (rule, is_whole) = filter.wish.as_ref().map_or_else(|| (nothing(), true), read);
    ServerRule {
        id: filter.id().as_str().to_owned(),
        name: String::new(),
        rule,
        lock: match filter.lock {
            Some(FilterLock::Forwards) => Some(RuleLock::Forwards),
            Some(FilterLock::Unknown) => Some(RuleLock::Unknown),
            None => (!is_whole).then_some(RuleLock::Unknown),
        },
        said: filter.said(),
        is_on: true,
        is_broken: filter.label_is_gone,
        is_folder_gone: filter.label_is_gone,
    }
}

/// The rules of an account at its server.
#[derive(Debug)]
pub struct ServerRules<'a, T>(Server<'a, T>);

#[derive(Debug)]
enum Server<'a, T> {
    Microsoft(&'a GraphClient<T>),
    Google(&'a GmailMailbox),
}

impl<'a, T> ServerRules<'a, T> {
    pub(crate) const fn graph(client: &'a GraphClient<T>) -> Self {
        Self(Server::Microsoft(client))
    }

    pub(crate) const fn gmail(mailbox: &'a GmailMailbox) -> Self {
        Self(Server::Google(mailbox))
    }

    /// Whose they are.
    #[must_use]
    pub const fn at(&self) -> RulesAt {
        match self.0 {
            Server::Microsoft(_) => RulesAt::Microsoft,
            Server::Google(_) => RulesAt::Google,
        }
    }
}

impl<T: AccessTokens> ServerRules<'_, T> {
    /// The rules, in the order they run where there is one. `known` are the ids of the folders that are there for certain; others are asked for,
    /// as Microsoft can name a folder by another of its ids.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`].
    pub async fn list(&self, known: &HashSet<ServerId>) -> Result<Vec<ServerRule>, ProviderError> {
        match self.0 {
            Server::Google(mailbox) => Ok(mailbox.rules().await?.iter().map(of_filter).collect()),
            Server::Microsoft(client) => {
                let mut names = HashMap::new();
                let mut rules = Vec::new();
                for record in client.rules().await? {
                    rules.push(of_record(client, &record, known, &mut names).await?);
                }
                Ok(rules)
            }
        }
    }

    /// Makes a rule, the last of all, switched on. `before` are the ids the caller noted before it asked for the first time; with
    /// `may_be_there` it was asked before, and one that is there since and says the same is the one.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]; after [`ErrorKind::OutcomeUnknown`] ask again with `may_be_there`.
    pub async fn create(
        &self,
        rule: &Rule<ServerId>,
        before: &[String],
        may_be_there: bool,
    ) -> Result<RuleOutcome, ProviderError> {
        let wish = wish_of(rule).ok_or(refused("a folder of the rule has no usable id"))?;
        match self.0 {
            Server::Google(mailbox) => {
                let draft = google(mailbox, &wish).await?;
                Ok(of_draft(&mailbox.create_rule(&draft).await?, &draft))
            }
            Server::Microsoft(client) => {
                let draft = wish
                    .for_microsoft()
                    .map_err(|_| refused("Microsoft cannot run this rule"))?;
                let there = if may_be_there {
                    let before: Vec<RuleId> = before
                        .iter()
                        .filter_map(|id| RuleId::from_stored(id))
                        .collect();
                    client.settle_new_rule(&draft, &before).await?
                } else {
                    None
                };
                let made = if let Some(there) = there {
                    there
                } else {
                    let last = client.rules().await?.last().map_or(0, |last| last.order);
                    client.create_rule(&draft, last.saturating_add(1)).await?
                };
                self.outcome(client, &made, rule).await
            }
        }
    }

    /// Makes the rule `id` say `wanted`. `seen` is what it said when the user saw it last ([`ServerRule::said`]).
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]. Asking again does no harm.
    pub async fn change(
        &self,
        id: &str,
        seen: &str,
        wanted: &Rule<ServerId>,
    ) -> Result<RuleOutcome, ProviderError> {
        let wish = wish_of(wanted).ok_or(refused("a folder of the rule has no usable id"))?;
        match self.0 {
            Server::Google(mailbox) => {
                let draft = google(mailbox, &wish).await?;
                let rules = mailbox.rules().await?;
                let Some(there) = rules.iter().find(|rule| rule.id().as_str() == id) else {
                    // The new one was made before and the old one deleted, and nobody heard of it. It is known by what it does, as one filter
                    // can be said in several ways.
                    let is_it = |rule: &&FilterRule| draft.is_kept_in(rule);
                    return Ok(rules.iter().find(is_it).map_or(RuleOutcome::Gone, |rule| {
                        RuleOutcome::Done(Box::new(of_filter(rule)))
                    }));
                };
                if there.said() != seen {
                    return Ok(RuleOutcome::ChangedElsewhere(Box::new(of_filter(there))));
                }
                Ok(match mailbox.change_rule(there, &draft).await? {
                    FilterOutcome::Done(rule) => of_draft(&rule, &draft),
                    FilterOutcome::Gone => RuleOutcome::Gone,
                })
            }
            Server::Microsoft(client) => {
                let draft = wish
                    .for_microsoft()
                    .map_err(|_| refused("Microsoft cannot run this rule"))?;
                let Some(now) = record(client, id).await? else {
                    return Ok(RuleOutcome::Gone);
                };
                let there = of_record_as_named(&now);
                if there.said != seen {
                    // What it says is what was asked for, by an earlier try nobody answered or by somebody else.
                    return match self.outcome(client, &now, wanted).await? {
                        done @ RuleOutcome::Done(_) => Ok(done),
                        RuleOutcome::Differently(rule) => Ok(RuleOutcome::ChangedElsewhere(rule)),
                        other => Ok(other),
                    };
                }
                match client.change_rule(&now, &draft).await? {
                    graph::RuleOutcome::Changed(rule)
                    | graph::RuleOutcome::TakenDifferently(rule) => {
                        self.outcome(client, &rule, wanted).await
                    }
                    graph::RuleOutcome::ChangedElsewhere(rule) => Ok(
                        RuleOutcome::ChangedElsewhere(Box::new(one(client, &rule).await?)),
                    ),
                    graph::RuleOutcome::Gone => Ok(RuleOutcome::Gone),
                }
            }
        }
    }

    /// Switches a rule on or off, also one that is locked for another reason than being read-only. One that says something else than `seen` by
    /// now is switched off all the same, but not on.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]; [`ErrorKind::Unsupported`] at Google, whose filters have no switch.
    pub async fn switch(
        &self,
        id: &str,
        seen: &str,
        is_on: bool,
    ) -> Result<RuleOutcome, ProviderError> {
        let Server::Microsoft(client) = self.0 else {
            return Err(ProviderError::Unsupported(crate::gmail::NAME));
        };
        let Some(now) = record(client, id).await? else {
            return Ok(RuleOutcome::Gone);
        };
        if is_on && of_record_as_named(&now).said != seen {
            let now = one(client, &now).await?;
            return Ok(RuleOutcome::ChangedElsewhere(Box::new(now)));
        }
        Ok(match client.switch_rule(&now, is_on).await? {
            graph::RuleOutcome::Changed(rule) | graph::RuleOutcome::TakenDifferently(rule) => {
                RuleOutcome::Done(Box::new(one(client, &rule).await?))
            }
            graph::RuleOutcome::ChangedElsewhere(rule) => {
                RuleOutcome::ChangedElsewhere(Box::new(one(client, &rule).await?))
            }
            graph::RuleOutcome::Gone => RuleOutcome::Gone,
        })
    }

    /// Deletes a rule, if it says what the user saw (`seen`, [`ServerRule::said`]); with `seen_on`, if it is on or off as they saw it, too.
    /// [`RuleOutcome::Gone`]: it is not there, whoever deleted it; [`RuleOutcome::ChangedElsewhere`]: it is, and nothing was written.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`] but "not found".
    pub async fn delete(
        &self,
        id: &str,
        seen: &str,
        seen_on: Option<bool>,
    ) -> Result<RuleOutcome, ProviderError> {
        let is_other =
            |now: &ServerRule| now.said != seen || seen_on.is_some_and(|on| on != now.is_on);
        match self.0 {
            Server::Google(mailbox) => {
                let rules = mailbox.rules().await?;
                if let Some(rule) = rules.iter().find(|rule| rule.id().as_str() == id) {
                    let now = of_filter(rule);
                    if is_other(&now) {
                        return Ok(RuleOutcome::ChangedElsewhere(Box::new(now)));
                    }
                    mailbox.delete_rule(rule).await?;
                }
            }
            Server::Microsoft(client) => {
                if let Some(rule) = record(client, id).await? {
                    if is_other(&of_record_as_named(&rule)) {
                        let now = one(client, &rule).await?;
                        return Ok(RuleOutcome::ChangedElsewhere(Box::new(now)));
                    }
                    if let graph::RuleOutcome::ChangedElsewhere(rule) =
                        client.delete_rule(&rule).await?
                    {
                        let now = one(client, &rule).await?;
                        return Ok(RuleOutcome::ChangedElsewhere(Box::new(now)));
                    }
                }
            }
        }
        Ok(RuleOutcome::Gone)
    }

    /// Puts the rules in this order. Those not named go to the end.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]; [`ErrorKind::Unsupported`] at Google, whose filters have no order.
    pub async fn order(&self, ids: &[String]) -> Result<(), ProviderError> {
        let Server::Microsoft(client) = self.0 else {
            return Err(ProviderError::Unsupported(crate::gmail::NAME));
        };
        let ids: Vec<RuleId> = ids
            .iter()
            .filter_map(|id| RuleId::from_stored(id))
            .collect();
        client.order_rules(&ids).await?;
        Ok(())
    }

    /// Whether `record` says what was asked for.
    async fn outcome(
        &self,
        client: &GraphClient<T>,
        record: &RuleRecord,
        wanted: &Rule<ServerId>,
    ) -> Result<RuleOutcome, ProviderError> {
        // It is done, whatever becomes of the question about a folder.
        let rule = match one(client, record).await {
            Ok(rule) => rule,
            Err(error) if error.kind() == ErrorKind::NotFound => of_record_as_named(record),
            // Its folder is not known by its name here. All the rest is: a condition the server left out is said.
            Err(_) => {
                let rule = of_record_as_named(record);
                let is_it = rule.lock.is_none() && is_as_wished(&rule.rule, wanted, |_, _| true);
                let rule = Box::new(rule);
                return Ok(if is_it {
                    RuleOutcome::Done(rule)
                } else {
                    RuleOutcome::Differently(rule)
                });
            }
        };
        let is_it = rule.lock.is_none() && is_as_wished(&rule.rule, wanted, |a, b| a == b);
        let rule = Box::new(rule);
        Ok(if is_it {
            RuleOutcome::Done(rule)
        } else {
            RuleOutcome::Differently(rule)
        })
    }
}

/// Whether Microsoft's rule says what `wanted` says once its lines are joined as Microsoft has them.
fn is_as_wished(
    there: &Rule<ServerId>,
    wanted: &Rule<ServerId>,
    is_folder: impl Fn(&ServerId, &ServerId) -> bool,
) -> bool {
    let joined = |rule: &Rule<ServerId>| {
        let draft = wish_of(rule)?.for_microsoft().ok()?;
        Some(read(&draft.to_wish()).0)
    };
    let (Some(there), Some(wanted)) = (joined(there), joined(wanted)) else {
        return false;
    };
    there.says_the_same_as(&wanted, is_folder)
}

/// What Google made of `draft`. A filter that says something else, as it left a part of it out, is said to.
fn of_draft(made: &FilterRule, draft: &FilterDraft) -> RuleOutcome {
    let rule = Box::new(of_filter(made));
    if draft.is_kept_in(made) {
        RuleOutcome::Done(rule)
    } else {
        RuleOutcome::Differently(rule)
    }
}

fn refused(why: &'static str) -> ProviderError {
    graph::GraphError::InvalidInput(why).into()
}

async fn google(mailbox: &GmailMailbox, wish: &RuleWish) -> Result<FilterDraft, ProviderError> {
    let draft = mailbox.rule_for_google(wish).await?;
    draft.map_err(|obstacles| {
        let is_gone = |one: &FilterObstacle| matches!(one, FilterObstacle::LabelIsGone(_));
        if obstacles.iter().any(is_gone) {
            ProviderError::Gone(crate::gmail::NAME)
        } else {
            my_mail_gmail::GmailError::InvalidInput("Google cannot run this rule").into()
        }
    })
}

async fn record<T: AccessTokens>(
    client: &GraphClient<T>,
    id: &str,
) -> Result<Option<RuleRecord>, ProviderError> {
    let rules = client.rules().await?;
    Ok(rules.into_iter().find(|rule| rule.id.as_str() == id))
}

/// A rule whose folders have the names Microsoft gave them in it.
fn of_record_as_named(record: &RuleRecord) -> ServerRule {
    let wish = RuleWish {
        name: record.name.clone(),
        tests: record.tests.clone(),
        one_is_enough: false,
        exceptions: record.exceptions.clone(),
        actions: record
            .actions
            .iter()
            .cloned()
            .map(WishedAction::Do)
            .collect(),
        stops: record.stops,
    };
    let (rule, is_whole) = read(&wish);
    ServerRule {
        id: record.id.as_str().to_owned(),
        name: record.name.clone(),
        lock: match record.lock() {
            Some(GraphLock::ReadOnly) => Some(RuleLock::ReadOnly),
            Some(GraphLock::Forwards) => Some(RuleLock::Forwards),
            Some(GraphLock::DeletesForGood) => Some(RuleLock::DeletesForGood),
            Some(GraphLock::Unknown(_)) => Some(RuleLock::Unknown),
            None => (!is_whole).then_some(RuleLock::Unknown),
        },
        said: said_by(record, &rule),
        rule,
        is_on: record.is_on,
        is_broken: record.has_error,
        is_folder_gone: false,
    }
}

async fn one<T: AccessTokens>(
    client: &GraphClient<T>,
    record: &RuleRecord,
) -> Result<ServerRule, ProviderError> {
    of_record(client, record, &HashSet::new(), &mut HashMap::new()).await
}

/// The same with the ids the folders are known by here. `names` remembers what was asked.
async fn of_record<T: AccessTokens>(
    client: &GraphClient<T>,
    record: &RuleRecord,
    known: &HashSet<ServerId>,
    names: &mut HashMap<ServerId, Option<ServerId>>,
) -> Result<ServerRule, ProviderError> {
    let mut rule = of_record_as_named(record);
    for action in &mut rule.rule.actions {
        let (RuleAction::MoveTo(folder) | RuleAction::CopyTo(folder)) = action else {
            continue;
        };
        if known.contains(folder) {
            continue;
        }
        if !names.contains_key(folder) {
            let id = graph::FolderId::from_stored(folder.as_str());
            let there = match &id {
                Some(id) => client.fetch_folder(id).await?,
                None => None,
            };
            let name = there.and_then(|there| there.id.as_str().parse().ok());
            names.insert(folder.clone(), name);
        }
        match names.get(folder) {
            Some(Some(name)) => *folder = name.clone(),
            _ => rule.is_folder_gone = true,
        }
    }
    rule.is_broken |= rule.is_folder_gone;
    Ok(rule)
}

#[cfg(test)]
mod tests;
