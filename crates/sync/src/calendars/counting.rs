//! When series take place, worked out beside everything else: no server is asked, so it goes on while the account is signed out or
//! offline, and it can take a while, so nobody waits for it.

use std::sync::Arc;
use std::time::Duration;

use my_mail_model::{AccountId, EventId};
use my_mail_provider::calendar::{Calendars, Span};
use my_mail_store::{Counted, Store, StoreError, ToCount};
use tokio::sync::Notify;

/// So many are handed out at first, each with its text.
const AT_ONCE: u32 = 16;
/// The wait after the store failed.
const AGAIN: Duration = Duration::from_secs(30);

/// Counts for an account whenever `wake` says that there may be something, for as long as it is polled, and calls `told` when
/// something may take place at another time.
pub(super) async fn count<M, G>(
    account: AccountId,
    calendars: Calendars<M, G>,
    store: Store,
    wake: Arc<Notify>,
    told: impl Fn(),
) where
    M: Send + Sync + 'static,
    G: Send + Sync + 'static,
{
    loop {
        match all(account, &calendars, &store, &told).await {
            Ok(()) => wake.notified().await,
            // The engine's next job meets the same, and ends.
            Err(StoreError::Closed) => return,
            Err(error) => {
                tracing::warn!(%error, "when events take place could not be stored");
                tokio::time::sleep(AGAIN).await;
            }
        }
    }
}

async fn all<M, G>(
    account: AccountId,
    calendars: &Calendars<M, G>,
    store: &Store,
    told: &impl Fn(),
) -> Result<(), StoreError>
where
    M: Send + Sync + 'static,
    G: Send + Sync + 'static,
{
    let mut last: Vec<(EventId, i64)> = Vec::new();
    loop {
        let some = some(account, store).await?;
        let these: Vec<_> = some.iter().map(|one| (one.event, one.revision)).collect();
        if these.is_empty() {
            return Ok(());
        }
        let mut has_stored = false;
        for one in some {
            let (event, revision) = (one.event, one.revision);
            let counted = counted(calendars, one).await;
            has_stored |= store.put_occurrences(event, revision, counted).await?;
        }
        if has_stored {
            told();
        }
        if these == last {
            // They were counted, and are asked for once more in the same state: it would never end.
            tracing::error!("events are counted again and again");
            return Ok(());
        }
        last = these;
    }
}

/// The next ones of this account. The store hands them out of all accounts, and those of one nobody counts for now must not stand
/// before the others.
async fn some(account: AccountId, store: &Store) -> Result<Vec<ToCount>, StoreError> {
    let mut most = AT_ONCE;
    loop {
        let all = store.events_to_count(most).await?;
        let is_all = all.len() < most as usize;
        let own: Vec<_> = all
            .into_iter()
            .filter(|one| one.account == account)
            .collect();
        if is_all || !own.is_empty() {
            return Ok(own);
        }
        most = most.saturating_mul(4);
    }
}

/// Counts one on a thread of its own.
async fn counted<M, G>(calendars: &Calendars<M, G>, one: ToCount) -> Counted
where
    M: Send + Sync + 'static,
    G: Send + Sync + 'static,
{
    // A zone this computer does not know leaves the one the client has.
    let calendars = calendars
        .clone()
        .in_zone(&one.zone)
        .unwrap_or_else(|| calendars.clone());
    let done = tokio::task::spawn_blocking(move || {
        let span = Span {
            from: one.from,
            until: one.until,
        };
        calendars.counted(&one.what, span)
    });
    match done.await {
        Ok(Ok(occurrences)) => Counted {
            rows: occurrences.rows,
            is_cut_off: occurrences.is_cut,
            is_unknown: false,
        },
        // Nobody here can say when it is, or the counting broke: its first day is shown, and it is not tried for ever.
        Ok(Err(_)) | Err(_) => Counted {
            rows: Vec::new(),
            is_cut_off: false,
            is_unknown: true,
        },
    }
}
