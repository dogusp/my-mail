//! "Find encrypted mail by its text" (DESIGN §3.41): off at first, and off means that nothing of such a text is on this computer in readable
//! form. The store has the rule itself ([`my_mail_store::OpenedTexts`]); here it is switched, and what was begun is finished.

use my_mail_store::{OpenedTexts, Store};

use super::view::InsideEncrypted;

/// How it stands.
pub(super) async fn state(store: &Store) -> InsideEncrypted {
    match store.opened_texts().await {
        Ok(OpenedTexts::NotKept) => InsideEncrypted::Off,
        Ok(OpenedTexts::Kept) => InsideEncrypted::On,
        Ok(OpenedTexts::Leaving) => InsideEncrypted::Leaving,
        Err(error) => {
            // Nothing is said to be deleted that may be there.
            tracing::warn!(%error, "whether encrypted mail is found by its text could not be read");
            InsideEncrypted::NotLeft
        }
    }
}

pub(super) async fn switch_on(store: &Store) -> InsideEncrypted {
    match store.keep_opened_texts().await {
        Ok(()) => state(store).await,
        Err(error) => {
            tracing::warn!(%error, "finding encrypted mail by its text could not be switched on");
            InsideEncrypted::NotOn
        }
    }
}

/// Deletes what was kept, also what an earlier run had begun with.
pub(super) async fn switch_off(store: &Store) -> InsideEncrypted {
    match store.forget_opened_texts().await {
        // It may have been switched on again meanwhile.
        Ok(()) => state(store).await,
        Err(error) => {
            tracing::warn!(%error, "not all of what was kept of encrypted mail could be deleted");
            InsideEncrypted::NotLeft
        }
    }
}
