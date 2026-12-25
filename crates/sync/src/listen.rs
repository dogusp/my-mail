//! Listening to a server that says by itself when something changed (`IDLE`): mail is here the moment it comes, and not with the
//! next regular look.
//!
//! What it says is a sign to look and never the news. Nothing depends on it: the regular looks go on, and a server that says
//! nothing, or a line that is missed, only costs time.
//!
//! **The Inbox is listened to, after each look at it**, or at the whole mailbox where that is read as one. A look that went well is also what ends the wait after an error, so
//! nothing is tried here while the account is offline, paused, or waits for the user; there is no back-off of its own.

use std::time::Duration;

use my_mail_graph::AccessTokens;
use my_mail_model::ServerId;
use my_mail_provider::{Client, ErrorKind, Heard, ProviderError};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use crate::status::Connectivity;

/// Who can be listened to: the account's client, and in the tests what they say.
pub(crate) trait Teller: Sync {
    fn watch(
        &self,
        folder: &ServerId,
        stop: impl Future<Output = ()> + Send,
    ) -> impl Future<Output = Result<Option<Heard>, ProviderError>> + Send;
}

impl<T: AccessTokens> Teller for Client<T> {
    async fn watch(
        &self,
        folder: &ServerId,
        stop: impl Future<Output = ()> + Send,
    ) -> Result<Option<Heard>, ProviderError> {
        self.watch(folder, stop).await
    }
}

/// Listens for as long as anybody wants to hear it, and returns when nobody does or the server never says anything.
/// `looked` has the Inbox, told again after every look at it. What is heard is passed on once in `every` at most.
pub(crate) async fn listen(
    server: &impl Teller,
    mut looked: watch::Receiver<Option<ServerId>>,
    mut network: watch::Receiver<Connectivity>,
    heard: mpsc::UnboundedSender<Heard>,
    every: Duration,
) {
    let mut told: Option<Instant> = None;
    loop {
        if looked.changed().await.is_err() {
            return;
        }
        let Some(inbox) = looked.borrow_and_update().clone() else {
            continue;
        };
        loop {
            // Connections of the network before are worth nothing, and may not end by themselves.
            let stop = async {
                tokio::select! {
                    () = changes(&mut network) => {}
                    () = another(&mut looked, &inbox) => {}
                }
            };
            match server.watch(&inbox, stop).await {
                Ok(Some(news)) => {
                    // A look comes after what is said meanwhile, so it is not lost.
                    if let Some(told) = told {
                        tokio::time::sleep_until(told + every).await;
                    }
                    told = Some(Instant::now());
                    if heard.send(news).is_err() {
                        return;
                    }
                }
                Ok(None) => break,
                Err(error) if error.kind() == ErrorKind::Unsupported => {
                    tracing::debug!("the server does not say when something changed");
                    return;
                }
                Err(error) => {
                    tracing::debug!(%error, "listening ended; it goes on after the next look");
                    break;
                }
            }
        }
        // Only a look from now on counts.
        looked.mark_unchanged();
    }
}

/// Ready when it is another network, or none.
async fn changes(network: &mut watch::Receiver<Connectivity>) {
    if network.changed().await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// Ready when the Inbox is another folder than `inbox`, or nobody looks any more.
async fn another(looked: &mut watch::Receiver<Option<ServerId>>, inbox: &ServerId) {
    // An error is the end of who looks.
    let _ = looked.wait_for(|now| now.as_ref() != Some(inbox)).await;
}

#[cfg(test)]
#[path = "listen_tests.rs"]
mod tests;
