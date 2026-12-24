//! Reading the list of rules and changing it.
//!
//! <https://learn.microsoft.com/graph/api/mailfolder-list-messagerules>, `mailfolder-post-messagerules`,
//! `messagerule-update`, `messagerule-delete` (read 2026-12-23).
//!
//! - A rule has no version. So one is read right before it is changed and compared, and the change leaves within
//!   [`CHECK_HOLDS`](crate::CHECK_HOLDS) of that or not at all.
//! - A changed rule's conditions, exceptions and actions are each written whole: in Microsoft's example an update of the
//!   actions leaves nothing of the old ones.
//! - A rule can carry no name of the app's own. One whose creation got no answer is found by what it says, among those
//!   that were not there before ([`GraphClient::settle_new_rule`]).

use std::collections::HashSet;

use serde_json::{Value, json};
use url::Url;

use super::record::{RuleId, RuleRecord, folders_of, parse_rule};
use super::wish::RuleDraft;
use crate::client::{Call, GraphClient, Repeat, unexpected};
use crate::drafts::in_doubt;
use crate::error::GraphError;
use crate::folders::FolderId;
use crate::pages::parse_object;
use crate::tokens::AccessTokens;

/// The most rules read. Exchange keeps 256 KB of them.
const MAX_RULES: usize = 2_000;
/// How often a rule is looked at again when a change could not leave in time.
const LOOKS: u32 = 3;
/// How often the order is put right before it is given up.
const ORDERINGS: u32 = 3;

/// What became of a change to a rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleOutcome {
    /// Done; the rule as it is now.
    Changed(Box<RuleRecord>),
    /// Outlook took the change and the rule says something else than was asked. This is how it is now.
    TakenDifferently(Box<RuleRecord>),
    /// Not done: it was changed elsewhere since it was read. "Keep mine" is asking again with this one as the
    /// known rule.
    ChangedElsewhere(Box<RuleRecord>),
    /// Not done: the rule is not there any more.
    Gone,
}

impl<T: AccessTokens> GraphClient<T> {
    fn rules_url(&self) -> Url {
        self.me(["mailFolders", "inbox", "messageRules"])
    }

    fn rule_url(&self, id: &RuleId) -> Url {
        self.me(["mailFolders", "inbox", "messageRules", id.as_str()])
    }

    /// The rules for new mail, in the order they run.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`].
    pub async fn rules(&self) -> Result<Vec<RuleRecord>, GraphError> {
        let mut rules = self
            .whole_list(self.rules_url(), &[], MAX_RULES, parse_rule)
            .await?;
        rules.sort_by_key(|rule| rule.order);
        Ok(rules)
    }

    /// The folders of `rules` that are not there any more. Mail for such a rule stays in the Inbox. Folders in `known`
    /// are taken to be there; the others are asked for one by one.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found".
    pub async fn lost_rule_folders(
        &self,
        rules: &[RuleRecord],
        known: &HashSet<FolderId>,
    ) -> Result<HashSet<FolderId>, GraphError> {
        let mut lost = HashSet::new();
        for folder in folders_of(rules) {
            if !known.contains(folder) && self.fetch_folder(folder).await?.is_none() {
                lost.insert(folder.clone());
            }
        }
        Ok(lost)
    }

    /// Creates a rule at `order` (one more than the last rule's, to put it at the end), switched on.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]: [`GraphError::InvalidInput`] for a rule that makes no sense, and nothing was sent;
    /// [`ErrorKind::AccessDenied`](crate::ErrorKind::AccessDenied) where the organisation does not allow it;
    /// [`GraphError::OutcomeUnknown`] when nobody knows whether it was created: ask
    /// [`GraphClient::settle_new_rule`].
    pub async fn create_rule(
        &self,
        rule: &RuleDraft,
        order: i32,
    ) -> Result<RuleRecord, GraphError> {
        let mut body = rule.to_json()?;
        body.insert("sequence".to_owned(), json!(order));
        body.insert("isEnabled".to_owned(), json!(true));
        let call = Call::post(self.rules_url(), Repeat::Never).json(&Value::Object(body));
        self.answer(&call, parse_rule).await
    }

    /// The rule that was created although the answer was lost, if there is one: it says the same as `rule` and is
    /// none of `before`, the rules there were.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`].
    pub async fn settle_new_rule(
        &self,
        rule: &RuleDraft,
        before: &[RuleId],
    ) -> Result<Option<RuleRecord>, GraphError> {
        for there in self.rules().await? {
            if !before.contains(&there.id) && self.is_that_rule(rule, &there).await? {
                return Ok(Some(there));
            }
        }
        Ok(None)
    }

    /// Whether `there` says what `rule` says, the folders included. A folder may be named there by another of its ids; then
    /// Microsoft is asked which it is.
    async fn is_that_rule(&self, rule: &RuleDraft, there: &RuleRecord) -> Result<bool, GraphError> {
        if !rule.is_in(there) {
            return Ok(false);
        }
        for (wanted, named) in rule.folder_pairs(there) {
            if wanted != named
                && self
                    .fetch_folder(named)
                    .await?
                    .map(|folder| folder.id)
                    .as_ref()
                    != Some(wanted)
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Changes what a rule says. Its place and whether it is on stay.
    ///
    /// Asked for again after an outcome that is not known, it does no harm.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]: [`GraphError::InvalidInput`] for a rule that is locked ([`RuleRecord::lock`]) or a draft
    /// that makes no sense, and nothing was sent; [`GraphError::CheckAgain`] when the change could not leave in time after
    /// the look, several times; a throttled change ([`ErrorKind::Throttled`](crate::ErrorKind::Throttled)) was not
    /// made; [`GraphError::OutcomeUnknown`] when nobody knows whether it was done.
    pub async fn change_rule(
        &self,
        known: &RuleRecord,
        wanted: &RuleDraft,
    ) -> Result<RuleOutcome, GraphError> {
        if known.lock().is_some() {
            return Err(GraphError::InvalidInput("this rule cannot be changed here"));
        }
        let body = Value::Object(wanted.to_json()?);
        for look in 1.. {
            let Some(now) = self.rule(&known.id).await? else {
                return Ok(RuleOutcome::Gone);
            };
            if !now.says_the_same_as(known) {
                // What is as wanted already was done by this change before, or by somebody who wants the same.
                return Ok(if self.is_that_rule(wanted, &now).await? {
                    RuleOutcome::Changed(Box::new(now))
                } else {
                    RuleOutcome::ChangedElsewhere(Box::new(now))
                });
            }
            let call = Call::patch(self.rule_url(&known.id), Repeat::Checked).json(&body);
            match self.answer(&call, parse_rule).await {
                // It is done, whatever becomes of the question about a folder.
                Ok(rule) => {
                    let is_it = self.is_that_rule(wanted, &rule).await.unwrap_or(false);
                    let rule = Box::new(rule);
                    return Ok(if is_it {
                        RuleOutcome::Changed(rule)
                    } else {
                        RuleOutcome::TakenDifferently(rule)
                    });
                }
                Err(GraphError::CheckAgain) if look < LOOKS => {}
                Err(error) if error.is_missing_item() => return Ok(RuleOutcome::Gone),
                Err(error) => return Err(in_doubt(error)),
            }
        }
        unreachable!("the last look ends it")
    }

    async fn rule(&self, id: &RuleId) -> Result<Option<RuleRecord>, GraphError> {
        let Some(answer) = self.get_item(self.rule_url(id), &[]).await? else {
            return Ok(None);
        };
        parse_object(&answer.bytes)
            .and_then(|rule| parse_rule(&rule))
            .map(Some)
            .map_err(|problem| unexpected(answer.status, problem))
    }

    /// Switches a rule on or off, also one that is locked for another reason than being read-only: whoever finds a
    /// rule that sends their mail away can stop it.
    ///
    /// `known` is the rule as the user saw it. One that says something else by now is switched **off** all the
    /// same, but not on ([`RuleOutcome::ChangedElsewhere`]): it may send mail away since.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`], as [`GraphClient::change_rule`]; [`GraphError::InvalidInput`] for a read-only rule.
    pub async fn switch_rule(
        &self,
        known: &RuleRecord,
        is_on: bool,
    ) -> Result<RuleOutcome, GraphError> {
        for look in 1.. {
            let Some(now) = self.rule(&known.id).await? else {
                return Ok(RuleOutcome::Gone);
            };
            changeable(&now)?;
            if is_on && !now.says_the_same_as(known) {
                return Ok(RuleOutcome::ChangedElsewhere(Box::new(now)));
            }
            let call = Call::patch(self.rule_url(&known.id), Repeat::Checked)
                .json(&json!({ "isEnabled": is_on }));
            match self.answer(&call, parse_rule).await {
                Ok(rule) => return Ok(RuleOutcome::Changed(Box::new(rule))),
                Err(GraphError::CheckAgain) if look < LOOKS => {}
                Err(error) if error.is_missing_item() => return Ok(RuleOutcome::Gone),
                Err(error) => return Err(in_doubt(error)),
            }
        }
        unreachable!("the last look ends it")
    }

    /// Deletes a rule, if it is still as in `known`: nothing brings back what somebody wrote into it since. [`RuleOutcome::Gone`]: it is not
    /// there, whoever deleted it.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`], as [`GraphClient::change_rule`]; [`GraphError::InvalidInput`] for a read-only rule.
    pub async fn delete_rule(&self, known: &RuleRecord) -> Result<RuleOutcome, GraphError> {
        for look in 1.. {
            let Some(now) = self.rule(&known.id).await? else {
                return Ok(RuleOutcome::Gone);
            };
            changeable(&now)?;
            if !now.says_the_same_as(known) || now.is_on != known.is_on {
                return Ok(RuleOutcome::ChangedElsewhere(Box::new(now)));
            }
            let call = Call::delete_checked(self.rule_url(&known.id));
            match self.gone(&call).await {
                Ok(()) => return Ok(RuleOutcome::Gone),
                Err(GraphError::CheckAgain) if look < LOOKS => {}
                Err(error) => return Err(in_doubt(error)),
            }
        }
        unreachable!("the last look ends it")
    }

    /// Puts the rules in this order and returns them as they are then, which the caller shows: when somebody else
    /// changes the order at the same time, it may be another.
    ///
    /// Rules not in `order` (made elsewhere meanwhile) go to the end; ids that are gone are passed over. Microsoft
    /// does not say whether giving a rule a place moves the others. So places are given from the top, which is right
    /// either way, and the list is read again.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]: [`GraphError::InvalidInput`] when a read-only rule would have to move, and nothing was
    /// changed. After any other error some rules may have moved: read them again.
    pub async fn order_rules(&self, order: &[RuleId]) -> Result<Vec<RuleRecord>, GraphError> {
        let mut rules = self.rules().await?;
        for _ in 0..ORDERINGS {
            let moves = places(&rules, order)?;
            if moves.is_empty() {
                break;
            }
            for (id, place) in moves {
                let call = Call::patch(self.rule_url(&id), Repeat::Harmless)
                    .json(&json!({ "sequence": place }));
                match self.answer(&call, parse_rule).await {
                    Err(error) if !error.is_missing_item() => return Err(error),
                    _ => {}
                }
            }
            rules = self.rules().await?;
        }
        Ok(rules)
    }
}

fn changeable(rule: &RuleRecord) -> Result<(), GraphError> {
    if rule.is_read_only {
        Err(GraphError::InvalidInput(
            "Outlook lets no other program change this rule",
        ))
    } else {
        Ok(())
    }
}

/// The places to give, from the top; nothing when `rules`, which are in the order they run, are right already.
fn places(rules: &[RuleRecord], order: &[RuleId]) -> Result<Vec<(RuleId, i32)>, GraphError> {
    let rank = |rule: &RuleRecord| order.iter().position(|id| *id == rule.id);
    let mut wanted: Vec<&RuleRecord> = rules.iter().collect();
    // Stable: those that are not named keep their order among themselves.
    wanted.sort_by_key(|rule| rank(rule).unwrap_or(usize::MAX));
    let is_right = wanted
        .iter()
        .zip(rules)
        .all(|(wanted, rule)| wanted.id == rule.id)
        && rules.windows(2).all(|pair| pair[0].order < pair[1].order);
    if is_right {
        return Ok(Vec::new());
    }
    // The places there are, unless two rules share one, or one did not say its own.
    let mut free: Vec<i32> = rules.iter().map(|rule| rule.order).collect();
    free.dedup();
    if free.len() < rules.len() || free.contains(&i32::MAX) {
        free = (1..).take(rules.len()).collect();
    }
    let mut moves = Vec::new();
    for (rule, place) in wanted.into_iter().zip(free) {
        if rule.order != place {
            changeable(rule)?;
            moves.push((rule.id.clone(), place));
        }
    }
    Ok(moves)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(orders: &[i32]) -> Vec<RuleRecord> {
        let rules = orders.iter().enumerate().map(|(at, order)| {
            let rule = json!({"id": format!("r{at}"), "sequence": order, "isEnabled": true});
            parse_rule(&rule).unwrap()
        });
        rules.collect()
    }

    #[test]
    fn a_place_nobody_said_is_given_to_no_rule() {
        let mut rules = rules(&[3, 5]);
        let odd = parse_rule(&json!({"id": "odd", "isEnabled": true})).unwrap();
        rules.push(odd);
        let ids = ["odd", "r0", "r1"].map(|id| RuleId::from_stored(id).unwrap());
        let moves = places(&rules, &ids).unwrap();
        let numbers: Vec<_> = moves.iter().map(|(_, place)| *place).collect();
        assert_eq!(numbers, [1, 2, 3]);
    }

    fn ids(ids: &[&str]) -> Vec<RuleId> {
        ids.iter()
            .map(|id| RuleId::from_stored(id).unwrap())
            .collect()
    }

    fn moved(rules: &[RuleRecord], order: &[&str]) -> Vec<(String, i32)> {
        let places = places(rules, &ids(order)).unwrap();
        places
            .into_iter()
            .map(|(id, place)| (id.as_str().to_owned(), place))
            .collect()
    }

    fn pairs(pairs: &[(&str, i32)]) -> Vec<(String, i32)> {
        pairs
            .iter()
            .map(|(id, place)| ((*id).to_owned(), *place))
            .collect()
    }

    #[test]
    fn only_rules_that_stand_elsewhere_are_moved() {
        let three = rules(&[1, 2, 5]);
        assert_eq!(moved(&three, &["r0", "r1", "r2"]), []);
        assert_eq!(
            moved(&three, &["r0", "r2", "r1"]),
            pairs(&[("r2", 2), ("r1", 5)])
        );
        // One that is gone, and one nobody named.
        assert_eq!(
            moved(&three, &["gone", "r1", "r0"]),
            pairs(&[("r1", 1), ("r0", 2)])
        );
        assert_eq!(
            moved(&three, &["r2"]),
            pairs(&[("r2", 1), ("r0", 2), ("r1", 5)])
        );
        // Two in one place are told apart.
        assert_eq!(
            moved(&rules(&[4, 4]), &["r0", "r1"]),
            pairs(&[("r0", 1), ("r1", 2)])
        );
        assert_eq!(moved(&[], &["r1"]), []);
    }

    #[test]
    fn a_read_only_rule_keeps_its_place() {
        let mut three = rules(&[1, 2, 3]);
        three[0].is_read_only = true;
        assert_eq!(
            moved(&three, &["r0", "r2", "r1"]),
            pairs(&[("r2", 2), ("r1", 3)])
        );
        assert!(places(&three, &ids(&["r1", "r0", "r2"])).is_err());
    }
}
