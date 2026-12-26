//! From what was found of a message to what is shown of it: the table of `docs/DESIGN.md` §3.39.
//!
//! **No `_` in a `match` over [`Verdict`], [`Unchecked`] or [`Closed`]**: a case that is new in those crates must not compile here
//! until somebody has said what the user is told.

use my_mail_layers::{Closed, Unchecked};
use my_mail_seal::facts::{WhyWithdrawn, Withdrawn};
use my_mail_seal::verdict::{HowKnown as Why, InOrder, LookedUp as Looked, Verdict};
use my_mail_store::OwnKeyId;

use super::view::{
    CannotOpen, Doubt, HowKnown, KeyChoice, LookedUp, NotKnown, ProtectionNotice as Notice,
    SignatureMark as Mark,
};
use crate::keys::{NoKey, NoPassphrase, NoStore};

fn signed_by(who: &InOrder) -> Mark {
    Mark::SignedBy {
        who: who.who().to_owned(),
        how: match who.how_known() {
            Why::Certified => HowKnown::Certified,
            Why::Compared => HowKnown::Compared,
        },
        looked_up: match who.looked_up() {
            Looked::NotWithdrawn => LookedUp::NotWithdrawn,
            Looked::NotYet => LookedUp::NotYet,
            Looked::Nowhere => LookedUp::Nowhere,
        },
    }
}

/// The mark of a signature, and the notice over the text. `is_by_sender`: whether the key that is said to have signed bears the
/// sender's address, which matters only when the signature doesn't fit.
pub(crate) fn signature(verdict: &Verdict, is_by_sender: bool) -> (Mark, Option<Notice>) {
    match verdict {
        Verdict::InOrder(who) | Verdict::NotChecked(who) => (signed_by(who), None),
        Verdict::NotCompared { is_first } => (
            Mark::NotCompared {
                is_first: *is_first,
            },
            is_first.then_some(Notice::FirstKey),
        ),
        Verdict::KeyChanged => (Mark::NewKey, Some(Notice::KeyChanged { until: None })),
        Verdict::OtherSender(addresses) => (
            Mark::SomebodyElse,
            Some(Notice::OtherSigner(addresses.clone())),
        ),
        Verdict::BytesChanged => (Mark::DoesNotMatch, Some(Notice::Changed { is_by_sender })),
        Verdict::UnknownKey(_) => (Mark::KeyNotKnown, None),
        Verdict::Untrusted => (Mark::Doubtful(Doubt::Untrusted), None),
        Verdict::NotTheirs => (Mark::NotTheirKey, Some(Notice::NotTheirKey)),
        Verdict::Ended => (Mark::Doubtful(Doubt::Ended), None),
        Verdict::Withdrawn(withdrawn) => {
            let (mark, notice) = taken_back(*withdrawn);
            (mark, Some(notice))
        }
        Verdict::TooWeak => (Mark::NotChecked(NotKnown::TooWeak), None),
        Verdict::NotSupported => (Mark::NotChecked(NotKnown::NotSupported), None),
        // Whether it was compared is said in the details.
        Verdict::ForOthers { is_compared: _ } => {
            (Mark::ForSomebodyElse, Some(Notice::ForSomebodyElse))
        }
    }
}

fn taken_back(withdrawn: Withdrawn) -> (Mark, Notice) {
    let since = withdrawn.when;
    match withdrawn.why {
        WhyWithdrawn::Unchecked => (Mark::PerhapsWithdrawn, Notice::PerhapsWithdrawn),
        // Nobody can say that it isn't so, where its issuer gave no such reason.
        WhyWithdrawn::Unsafe | WhyWithdrawn::Other => (
            Mark::Doubtful(Doubt::WithdrawnUnsafe(since)),
            Notice::Withdrawn {
                since,
                is_retired: false,
            },
        ),
        WhyWithdrawn::Retired => (
            Mark::Doubtful(Doubt::WithdrawnRetired(since)),
            Notice::Withdrawn {
                since,
                is_retired: true,
            },
        ),
    }
}

/// The mark when there is a signature and nothing is known of it.
pub(crate) fn unchecked(why: Unchecked) -> Mark {
    Mark::NotChecked(match why {
        Unchecked::Damaged => NotKnown::Damaged,
        Unchecked::TooLarge => NotKnown::TooLarge,
        Unchecked::Unavailable => NotKnown::NotHere,
    })
}

/// What is known around a message that stayed closed.
#[derive(Debug, Default)]
pub(crate) struct Around<'a> {
    /// The key it is about, by its number here.
    pub(crate) key: Option<OwnKeyId>,
    /// Whether its passphrase comes out of the keyring, and not from the user.
    pub(crate) is_kept: bool,
    /// Why the key wasn't given out ([`Opener::why`](crate::keys::Opener)).
    pub(crate) why: Option<&'a NoKey>,
    /// For [`Closed::WhichKey`], and after a chosen key didn't open it: the keys it may be for.
    pub(crate) choices: Vec<KeyChoice>,
    /// Those of them that were tried.
    pub(crate) tried: Vec<OwnKeyId>,
}

/// What stands in the place of a text that stayed closed.
pub(crate) fn closed(why: &Closed, around: Around<'_>) -> Notice {
    let unlock = |is_wrong| match around.key {
        Some(key) => Notice::Unlock { key, is_wrong },
        None => Notice::KeyUnreadable,
    };
    match why {
        Closed::NotForUs => Notice::NoKey,
        Closed::PartElsewhere(_) => Notice::PartElsewhere,
        Closed::Locked(_) => unlock(false),
        // Nobody typed it: what is in the keyring doesn't fit the key any more.
        Closed::WrongPassphrase(_) if around.is_kept => Notice::PassphraseGone,
        Closed::WrongPassphrase(_) => unlock(true),
        Closed::KeyUnavailable(_) => match around.why {
            Some(NoKey::Passphrase(NoPassphrase::Store(NoStore::Missing))) => {
                Notice::KeyringMissing
            }
            Some(NoKey::Passphrase(NoPassphrase::Gone)) => Notice::PassphraseGone,
            Some(NoKey::NotHere | NoKey::Store(_)) => Notice::KeyUnreadable,
            Some(NoKey::Passphrase(NoPassphrase::Ask)) => unlock(false),
            // Whatever else is wrong with the keyring counts as locked: it can be tried again.
            Some(NoKey::Passphrase(NoPassphrase::Store(_))) | None => Notice::KeyringLocked,
        },
        Closed::WhichKey(_) => Notice::WhichKey {
            choices: around.choices,
            tried: around.tried,
        },
        // Which of several keys it was for is still open then.
        Closed::Damaged if !around.choices.is_empty() => Notice::WhichKey {
            choices: around.choices,
            tried: around.tried,
        },
        Closed::Damaged => Notice::Damaged,
        Closed::NoIntegrity => Notice::CannotOpen(CannotOpen::NoIntegrity),
        Closed::SharedPassphrase => Notice::CannotOpen(CannotOpen::SharedPassphrase),
        Closed::OnlyGnuPg => Notice::CannotOpen(CannotOpen::OnlyGnuPg),
        Closed::Unsupported => Notice::CannotOpen(CannotOpen::Unsupported),
        Closed::TooLarge => Notice::CannotOpen(CannotOpen::TooLarge),
        Closed::TooDeep => Notice::CannotOpen(CannotOpen::TooDeep),
        Closed::Unavailable => Notice::CannotOpen(CannotOpen::NotHere),
    }
}
