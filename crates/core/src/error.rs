//! The core's errors.

use std::io;
use std::time::Duration;

use crate::accounts::AccountsError;

/// Everything that can go wrong when starting, using or stopping the [`Core`](crate::Core).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CoreError {
    /// The [`CoreConfig`](crate::CoreConfig) cannot work; the message says which field and why.
    #[error("invalid core configuration: {0}")]
    InvalidConfig(&'static str),

    /// The operating system refused what the core's runtime needs: its threads, or the file
    /// descriptors of its I/O driver.
    #[error("could not start the core's runtime")]
    Runtime(#[source] io::Error),

    /// The termination signal handlers could not be installed.
    #[error("could not listen for termination signals")]
    Signals(#[source] io::Error),

    /// The accounts could not be opened: the mail database (see
    /// [`StoreError::path`](my_mail_store::StoreError::path) and
    /// [`StoreError::suggests_moving_aside`](my_mail_store::StoreError::suggests_moving_aside)),
    /// or the HTTP client for signing in.
    #[error("could not open the accounts")]
    Accounts(#[source] AccountsError),

    /// my-mail runs already; it took over what this start was asked to open. This is not a failure:
    /// the process ends with success.
    #[error("my-mail is running already and took over")]
    HandedOver,

    /// my-mail runs already, and does not answer.
    #[error("my-mail is running already, and does not answer")]
    NotAnswering,

    /// The core has shut down and accepts no more commands.
    #[error("the core has stopped")]
    Stopped,

    /// [`Core::shutdown`](crate::Core::shutdown) was called from inside an async runtime, where
    /// it would have to block.
    #[error("the core cannot be shut down from inside an async runtime")]
    InAsyncContext,

    /// The core did not finish its pending work within the shutdown timeout; that work was
    /// abandoned.
    #[error("the core did not stop within {0:?}; pending work was abandoned")]
    ShutdownTimedOut(Duration),

    /// The core's command loop ended abnormally (it panicked), so some commands may not have
    /// been handled.
    #[error("the core's command loop failed")]
    DriverFailed,
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use super::*;

    #[test]
    fn every_error_says_what_happened() {
        let cases = [
            (
                CoreError::InvalidConfig("worker_threads must be at least 1"),
                "InvalidConfig",
                "invalid core configuration: worker_threads must be at least 1",
            ),
            (
                CoreError::Runtime(io::Error::other("no threads")),
                "Runtime",
                "could not start the core's runtime",
            ),
            (
                CoreError::Signals(io::Error::other("no handlers")),
                "Signals",
                "could not listen for termination signals",
            ),
            (
                CoreError::HandedOver,
                "HandedOver",
                "my-mail is running already and took over",
            ),
            (
                CoreError::NotAnswering,
                "NotAnswering",
                "my-mail is running already, and does not answer",
            ),
            (CoreError::Stopped, "Stopped", "the core has stopped"),
            (
                CoreError::InAsyncContext,
                "InAsyncContext",
                "the core cannot be shut down from inside an async runtime",
            ),
            (
                CoreError::ShutdownTimedOut(Duration::from_millis(1500)),
                "ShutdownTimedOut",
                "the core did not stop within 1.5s; pending work was abandoned",
            ),
            (
                CoreError::DriverFailed,
                "DriverFailed",
                "the core's command loop failed",
            ),
        ];
        for (error, variant, text) in cases {
            assert_eq!(error.to_string(), text);
            assert!(format!("{error:?}").starts_with(variant), "{error:?}");
        }
    }

    #[test]
    fn operating_system_errors_are_kept_as_the_source() {
        let runtime = CoreError::Runtime(io::Error::from_raw_os_error(24));
        let source = runtime.source().expect("the I/O error is the source");
        assert_eq!(
            source.to_string(),
            io::Error::from_raw_os_error(24).to_string()
        );

        let signals = CoreError::Signals(io::Error::other("refused"));
        assert_eq!(
            signals.source().map(ToString::to_string),
            Some("refused".to_owned())
        );

        let accounts = CoreError::Accounts(AccountsError::Store(my_mail_store::StoreError::Closed));
        assert_eq!(accounts.to_string(), "could not open the accounts");
        let source = accounts
            .source()
            .expect("the accounts' error is the source");
        assert_eq!(source.to_string(), "the mail database could not be opened");
        assert!(source.source().is_some(), "the store's error follows");
    }

    #[test]
    fn errors_without_a_cause_have_no_source() {
        for error in [
            CoreError::InvalidConfig("x"),
            CoreError::Stopped,
            CoreError::InAsyncContext,
            CoreError::ShutdownTimedOut(Duration::ZERO),
            CoreError::DriverFailed,
        ] {
            assert!(error.source().is_none(), "{error:?}");
        }
    }

    #[test]
    fn errors_cross_threads() {
        fn assert_traits<T: Send + Sync + 'static + std::error::Error>() {}
        assert_traits::<CoreError>();
    }
}
