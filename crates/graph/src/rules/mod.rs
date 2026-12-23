//! Rules for new mail in the Inbox, which run at Microsoft.
//!
//! <https://learn.microsoft.com/graph/api/resources/messagerule>, `messagerulepredicates`, `messageruleactions` (read
//! 2026-12-23). They need `MailboxSettings.ReadWrite`, which my-mail signs in with, on work and personal accounts.
//!
//! How a rule is understood is said in Exchange's own guide
//! (<https://learn.microsoft.com/exchange/client-developer/exchange-web-services/inbox-management-and-ews-in-exchange>):
//! a message must meet **all** conditions and **none** of the exceptions, rules are gone through from top to
//! bottom, and only when a message arrives. Rules that Outlook runs itself ("on this computer only") are not
//! given to any other program.
//!
//! **Changing any rule may remove some.** Exchange's page on `New-InboxRule` warns: "When you create, modify, remove,
//! enable, or disable an Inbox rule …, any client-side rules disabled by Microsoft Outlook and outbound rules are
//! removed." Graph's pages say nothing about it.

mod record;
mod wish;
mod write;

#[cfg(feature = "fuzzing")]
pub(crate) use record::parse_rule;

pub use record::{
    Forward, ForwardKind, MailKind, RuleAction, RuleId, RuleLock, RuleRecord, RuleTest, ToMe,
};
pub use wish::{RuleDraft, RuleLine, RuleObstacle, RuleWish, WishedAction};
pub use write::RuleOutcome;
