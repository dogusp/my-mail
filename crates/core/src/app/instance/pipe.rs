//! Windows: the running my-mail has a named pipe ([`Door`]). Another start says there what it was started with, and lets
//! the running one come to the front.

use std::io::ErrorKind;
use std::time::Duration;

use my_mail_system::door::{Door, let_come_forward};
use tokio::net::windows::named_pipe::NamedPipeServer;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::super::Input;
use super::{Arrived, Claimed, words};
use crate::accounts::Bus;

/// How long the running my-mail has to answer, and a caller to speak.
const PATIENCE: Duration = Duration::from_secs(5);

/// How long one that is just starting or ending is waited for.
const PAUSE: Duration = Duration::from_millis(100);

/// How often the pipe is tried when the other one goes away meanwhile, or somebody is before us.
const TRIES: u32 = 20;

/// The hold on the pipe.
pub(crate) struct Instance {
    listening: JoinHandle<()>,
}

impl Instance {
    /// Lets the pipe go, so that a start from now on is a new one.
    pub(in crate::app) async fn release(self) {
        self.listening.abort();
        // The pipe is gone when the task is.
        let _ = self.listening.await;
    }
}

/// Becomes the running my-mail, or gives `started_with` to the one that is. `bus` only keeps one apart from another.
pub(crate) async fn claim(
    bus: &Bus,
    inputs: &mpsc::UnboundedSender<Input>,
    started_with: &Arrived,
) -> Claimed {
    let apart = match bus {
        Bus::Session => "",
        Bus::Address(apart) => apart,
    };
    let door = match Door::new(apart) {
        Ok(door) => door,
        Err(error) => {
            tracing::warn!(kind = ?error.kind(), "a second start is not noticed");
            return Claimed::NoBus;
        }
    };
    for _ in 0..TRIES {
        match door.open(true) {
            Ok(pipe) => {
                let listening = tokio::spawn(listen(door, pipe, inputs.clone()));
                return Claimed::Ours(Instance { listening });
            }
            // Somebody has it.
            Err(error) if error.kind() == ErrorKind::PermissionDenied => {}
            Err(error) => {
                tracing::warn!(kind = ?error.kind(), "a second start is not noticed");
                return Claimed::NoBus;
            }
        }
        match door.knock() {
            Ok(mut pipe) => {
                let_come_forward(&pipe);
                match tokio::time::timeout(PATIENCE, words::say(&mut pipe, started_with)).await {
                    Ok(Ok(())) => return Claimed::HandedOver,
                    // It went away meanwhile.
                    Ok(Err(error)) => {
                        tracing::debug!(kind = ?error.kind(), "the running my-mail did not take over");
                    }
                    Err(_) => return Claimed::NotAnswering,
                }
            }
            Err(error) if error.kind() == ErrorKind::PermissionDenied => {
                tracing::warn!("somebody else has my-mail's name; a second start is not noticed");
                return Claimed::NoBus;
            }
            // It went away, or serves another start.
            Err(error) => tracing::debug!(kind = ?error.kind(), "the running my-mail is not free"),
        }
        tokio::time::sleep(PAUSE).await;
    }
    Claimed::NotAnswering
}

/// Hears one start after another.
async fn listen(door: Door, mut pipe: NamedPipeServer, inputs: mpsc::UnboundedSender<Input>) {
    loop {
        let came = pipe.connect().await;
        // The next one's before this one is served, so that the name is never free in between.
        let next = match door.open(false) {
            Ok(next) => next,
            Err(error) => {
                tracing::warn!(kind = ?error.kind(), "from now on a second start is not noticed");
                return;
            }
        };
        let mut serving = std::mem::replace(&mut pipe, next);
        if came.is_err() {
            continue;
        }
        let served = tokio::time::timeout(PATIENCE, async {
            let arrived = words::hear(&mut serving).await?;
            let _ = inputs.send(Input::Arrived(arrived));
            words::heard(&mut serving).await
        });
        if !matches!(served.await, Ok(Ok(()))) {
            tracing::debug!("a start of my-mail did not say what it wants");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_second_hands_over_and_a_later_one_is_new() {
        let apart = Bus::Address(format!("-test-{}", std::process::id()));
        let (inputs, mut heard) = mpsc::unbounded_channel();
        let nothing = Arrived::default();
        let Claimed::Ours(first) = claim(&apart, &inputs, &nothing).await else {
            panic!("somebody has it");
        };
        for link in [None, Some("mailto:ann@example.com".to_owned())] {
            let started_with = Arrived {
                link,
                activation: None,
            };
            let second = claim(&apart, &inputs, &started_with).await;
            assert!(matches!(second, Claimed::HandedOver));
            let Some(Input::Arrived(arrived)) = heard.recv().await else {
                panic!("nothing was heard");
            };
            assert!(arrived == started_with);
        }
        first.release().await;
        let third = claim(&apart, &inputs, &nothing).await;
        assert!(matches!(third, Claimed::Ours(_)));
    }
}
