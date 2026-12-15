//! `Session`: the QML singleton that shows the core's state to the window.
//!
//! Every property is read-only for QML and comes from Rust: the name and version are constants
//! of the core crate; the status follows the core's [`Event::Status`]; `dark`, `highContrast` and
//! `reduceMotion` are the core's resolved [`Appearance`] (the theme choice against the desktop's
//! portal settings); `compositing` says whether the window system can show see-through corners.
//! Density and text size are fixed until their settings exist. When the core asks the
//! application to quit (a termination signal), the `quitRequested` signal tells the window to
//! close.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use my_mail_core::{Appearance, Command, Event};

use super::engine_policy::ffi::platform_name;
use super::hub;
use super::session_view::{SessionView, screen};
use crate::compositing;
use crate::context;
use crate::dispatch::Delivery;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QString, app_name, READ, CONSTANT)]
        #[qproperty(QString, version, READ, CONSTANT)]
        #[qproperty(QString, status_text, READ, NOTIFY)]
        #[qproperty(bool, ready, READ, NOTIFY)]
        #[qproperty(i32, account_count, READ, NOTIFY)]
        #[qproperty(bool, has_accounts, READ, NOTIFY)]
        #[qproperty(QString, screen, READ, NOTIFY)]
        #[qproperty(bool, dark, READ, NOTIFY)]
        #[qproperty(bool, high_contrast, READ, NOTIFY)]
        #[qproperty(bool, reduce_motion, READ, NOTIFY)]
        #[qproperty(bool, compositing, READ, NOTIFY)]
        #[qproperty(bool, compact_density, READ, CONSTANT)]
        #[qproperty(f64, text_scale, READ, CONSTANT)]
        type Session = super::SessionRust;

        /// The application should close its window and quit (the core received a termination
        /// signal).
        #[qsignal]
        fn quit_requested(self: Pin<&mut Session>);

        /// The window reports that the keyboard focus moved to the item named `item` (its
        /// `objectName`, empty when it has none) of the type `kind`; logged at debug level, so
        /// a keyboard path can be followed in the log (and the end-to-end tests wait on it).
        /// Names only, never the item's text.
        #[qinvokable]
        fn focus_moved(self: &Session, item: &QString, kind: &QString);
    }

    impl cxx_qt::Threading for Session {}
    impl cxx_qt::Initialize for Session {}
}

/// The Rust side of `Session`.
// One field per QML property: the booleans are independent flags QML reads, not states.
#[allow(clippy::struct_excessive_bools)]
pub struct SessionRust {
    app_name: QString,
    version: QString,
    status_text: QString,
    ready: bool,
    account_count: i32,
    has_accounts: bool,
    screen: QString,
    dark: bool,
    high_contrast: bool,
    reduce_motion: bool,
    compositing: bool,
    compact_density: bool,
    text_scale: f64,
    view: SessionView,
    /// Follows X11 compositing while the window lives; dropping it stops its thread.
    x11: Option<compositing::CompositingWatch>,
}

impl Default for SessionRust {
    fn default() -> Self {
        let view = SessionView::default();
        Self {
            app_name: QString::from(my_mail_core::APP_NAME),
            version: QString::from(my_mail_core::VERSION),
            status_text: QString::from(view.status_text),
            ready: view.ready,
            account_count: view.account_count,
            has_accounts: view.has_accounts,
            screen: QString::from(screen(&view, false)),
            dark: false,
            high_contrast: false,
            reduce_motion: false,
            compositing: true,
            // The density and text size settings arrive with the settings screen; until then
            // comfortable rows at 100 %.
            compact_density: false,
            text_scale: 1.0,
            view,
            x11: None,
        }
    }
}

impl qobject::Session {
    fn focus_moved(&self, item: &QString, kind: &QString) {
        tracing::debug!(item = %item, kind = %kind, "focus moved");
    }
}

impl cxx_qt::Initialize for qobject::Session {
    fn initialize(mut self: Pin<&mut Self>) {
        let platform = platform_name().to_string();
        let thread = self.qt_thread();
        match compositing::for_platform(&platform) {
            compositing::Compositing::Always => self.as_mut().show_compositing(true),
            compositing::Compositing::FollowX11 => {
                // Square and opaque until the X server has answered, on the watcher's thread.
                self.as_mut().show_compositing(false);
                let x11_thread = thread.clone();
                match compositing::CompositingWatch::start(None, None, move |now| {
                    x11_thread
                        .queue(move |session| session.show_compositing(now))
                        .is_ok()
                }) {
                    Ok(watch) => self.as_mut().rust_mut().x11 = Some(watch),
                    Err(error) => {
                        tracing::warn!(%error, "could not start following X11 compositing");
                    }
                }
            }
        }

        hub::attach_session(thread.clone());

        let Some(context) = context::get() else {
            tracing::error!("Session created without an application context; it stays empty");
            return;
        };

        // Attach first, then read the current appearance: whatever changes in between arrives
        // as an event after this reading, so the last value shown is always the latest.
        context.dispatcher.attach(Box::new(move |event: &Event| {
            let event = event.clone();
            match thread.queue(move |session| session.apply(&event)) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        self.as_mut().show_appearance(context.appearance.current());

        // Ask for the current status and list rather than assuming them: the answers come back
        // as events, and the screen is decided once both have come.
        for query in [Command::QueryStatus, Command::QueryAccounts] {
            if let Err(error) = context.commands.send(query) {
                tracing::warn!(%error, "could not ask the core for its status");
            }
        }
    }
}

impl qobject::Session {
    /// Applies one event from the core. Runs on Qt's thread.
    fn apply(self: Pin<&mut Self>, event: &Event) {
        match event {
            Event::Status(status) => {
                let next = self.view.with_status(status);
                self.show(next);
            }
            Event::Accounts(list) => {
                let next = self.view.with_accounts(list.len());
                self.show(next);
            }
            Event::QuitRequested(reason) => {
                tracing::info!(
                    signal = reason.signal_name(),
                    "closing the window on the core's request"
                );
                self.quit_requested();
            }
            Event::Appearance(appearance) => self.show_appearance(*appearance),
            other => tracing::debug!(kind = other.kind(), "event not shown by Session"),
        }
    }

    /// Shows the core's resolved appearance; Theme follows these three properties.
    fn show_appearance(mut self: Pin<&mut Self>, appearance: Appearance) {
        tracing::debug!(
            dark = appearance.dark,
            high_contrast = appearance.high_contrast,
            reduce_motion = appearance.reduce_motion,
            "theme applied"
        );
        if self.dark != appearance.dark {
            self.as_mut().rust_mut().dark = appearance.dark;
            self.as_mut().dark_changed();
        }
        if self.high_contrast != appearance.high_contrast {
            self.as_mut().rust_mut().high_contrast = appearance.high_contrast;
            self.as_mut().high_contrast_changed();
        }
        if self.reduce_motion != appearance.reduce_motion {
            self.as_mut().rust_mut().reduce_motion = appearance.reduce_motion;
            self.as_mut().reduce_motion_changed();
        }
    }

    /// Shows whether the window system composites (see-through rounded corners).
    fn show_compositing(mut self: Pin<&mut Self>, compositing: bool) {
        tracing::debug!(compositing, "compositing applied");
        if self.compositing != compositing {
            self.as_mut().rust_mut().compositing = compositing;
            self.as_mut().compositing_changed();
        }
    }

    /// Recomputes what the window shows: the core's status, and whether a removed account's
    /// toast still shows (the accounts stay on screen until it has gone, DESIGN §3.10).
    pub(crate) fn refresh_screen(mut self: Pin<&mut Self>) {
        let next = screen(&self.view, hub::read(hub::Shared::holds_accounts));
        hub::change(|shared| {
            shared.shown(next == "accounts");
            false
        });
        if self.screen.to_string() != next {
            tracing::debug!(screen = next, "screen shown");
            self.as_mut().rust_mut().screen = QString::from(next);
            self.as_mut().screen_changed();
        }
    }

    /// Copies `next` into the properties and notifies only those that changed.
    fn show(mut self: Pin<&mut Self>, next: SessionView) {
        let changes = self.view.changes_to(&next);
        if !changes.any() {
            // The list's first arrival changes no property when it is empty, but it decides the
            // screen.
            if next.accounts_known != self.view.accounts_known {
                self.as_mut().rust_mut().view = next;
                self.refresh_screen();
            }
            return;
        }
        tracing::debug!(
            status = next.status_text,
            accounts = next.account_count,
            "status shown"
        );
        {
            let mut rust = self.as_mut().rust_mut();
            rust.status_text = QString::from(next.status_text);
            rust.ready = next.ready;
            rust.account_count = next.account_count;
            rust.has_accounts = next.has_accounts;
            rust.view = next;
        }
        if changes.status_text {
            self.as_mut().status_text_changed();
        }
        if changes.ready {
            self.as_mut().ready_changed();
        }
        if changes.account_count {
            self.as_mut().account_count_changed();
        }
        if changes.has_accounts {
            self.as_mut().has_accounts_changed();
        }
        self.refresh_screen();
    }
}
