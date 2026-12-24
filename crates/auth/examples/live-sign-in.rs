//! Signs a test account in for the live tests and keeps its refresh token in the Secret Service
//! as a live-test credential (`purpose=live-test`, `slot=work|personal`), apart from every real
//! account. The live tests (`MY_MAIL_LIVE=1 cargo test -p my-mail-auth -- --ignored`) load it from
//! there.
//!
//! ```text
//! cargo run -p my-mail-auth --example live-sign-in -- work
//! cargo run -p my-mail-auth --example live-sign-in -- personal
//! ```
//!
//! It signs in with my-mail's own registration through the real Microsoft identity platform, opens
//! the sign-in page in the browser, on Linux through the freedesktop `OpenURI` portal (no process is
//! started; if that fails, open the printed address yourself) and waits until the browser comes back, or
//! Ctrl+C. Use the test accounts only. Nothing it prints names the account or holds a token.

#![allow(clippy::print_stdout, reason = "a command-line tool talks to its user")]

use std::fmt::Write as _;
use std::process::ExitCode;

use my_mail_auth::{
    AuthConfig, AuthError, Authenticator, CredentialStore, LiveTestSlot, SignInRegistration,
    SignInRequest,
};
use my_mail_model::AccountKind;

/// The error, its codes and Microsoft's request ids; never Microsoft's description, which can
/// name the account.
fn describe(error: &AuthError) -> String {
    let mut text = format!("{:?}: {error}", error.kind());
    if let Some(details) = error.server_error() {
        for (name, value) in [
            ("trace", details.trace_id()),
            ("correlation", details.correlation_id()),
        ] {
            if let Some(value) = value {
                let _ = write!(text, ", {name} id {value}");
            }
        }
    }
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        let _ = write!(text, " (caused by: {cause})");
        source = cause.source();
    }
    text
}

/// Asks the system to open `uri` in the user's browser.
#[cfg(any(windows, target_os = "macos"))]
#[allow(clippy::unused_async, reason = "the same on every system")]
async fn open_in_browser(uri: &str) -> Result<(), my_mail_system::opener::OpenError> {
    my_mail_system::opener::open_link(uri)
}

/// Asks the `OpenURI` portal to open `uri` in the user's browser.
#[cfg(not(any(windows, target_os = "macos")))]
async fn open_in_browser(uri: &str) -> zbus::Result<()> {
    use std::collections::HashMap;

    let connection = zbus::Connection::session().await?;
    connection
        .call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.OpenURI"),
            "OpenURI",
            &("", uri, HashMap::<&str, zbus::Variant<'_>>::new()),
        )
        .await?;
    Ok(())
}

async fn run(slot: LiveTestSlot) -> Result<(), String> {
    let authenticator =
        Authenticator::new(&AuthConfig::default()).map_err(|error| describe(&error))?;
    let pending = authenticator
        .start_sign_in(SignInRequest::new(SignInRegistration::ours()))
        .await
        .map_err(|error| describe(&error))?;
    println!(
        "Sign in with the {slot} test account at:\n\n{}\n",
        pending.authorization_url()
    );
    match open_in_browser(pending.authorization_url().as_str()).await {
        Ok(()) => println!("Opened in your browser. Waiting for it to come back (Ctrl+C stops)."),
        Err(error) => println!(
            "Couldn't open the browser ({error}); open the address above yourself. Waiting (Ctrl+C stops)."
        ),
    }
    let stopper = pending.stopper();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            stopper.stop();
        }
    });
    let signed_in = pending.finish().await.map_err(|error| describe(&error))?;
    let personal = signed_in.account.kind() == AccountKind::Personal;
    match (slot, personal) {
        (LiveTestSlot::Work, true) => {
            return Err(
                "that is a personal account; the work slot needs the Microsoft 365 test account"
                    .to_owned(),
            );
        }
        (LiveTestSlot::Personal, false) => {
            return Err("that is a work or school account; the personal slot needs the Outlook.com test account".to_owned());
        }
        _ => {}
    }
    let store = CredentialStore::open()
        .await
        .map_err(|error| error.to_string())?;
    store
        .save_live_test(slot, &signed_in.account.id, &signed_in.tokens.refresh)
        .await
        .map_err(|error| error.to_string())?;
    println!(
        "Signed in. The {slot} live-test credential is in your keyring (\"my-mail live test: {slot}\")."
    );
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let slot = std::env::args()
        .nth(1)
        .and_then(|slot| slot.parse::<LiveTestSlot>().ok());
    let Some(slot) = slot else {
        println!("usage: live-sign-in work|personal");
        return ExitCode::from(2);
    };
    match run(slot).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            println!("live-sign-in failed: {error}");
            ExitCode::FAILURE
        }
    }
}
