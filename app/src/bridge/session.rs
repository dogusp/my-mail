//! `Session`: the QML singleton that shows the core's state to the window.
//!
//! Every property is read-only for QML and comes from Rust: the name and version are constants
//! of the core crate; the status follows the core's [`Event::Status`]; `dark`, `highContrast` and
//! `reduceMotion` are the core's resolved [`Appearance`] (the theme choice against the desktop's
//! portal settings); `compositing` says whether the window system can show see-through corners.
//! `accent…`, `controlOn` and the selections are the accent's colours in the theme that is shown
//! (DESIGN §2.3). `compactDensity` and `textScale` are settings, and so
//! is `ownTitleBar`, where the desktop can draw one. When the core asks the
//! application to quit (a termination signal), the `quitRequested` signal tells the window to
//! close.

use core::pin::Pin;
use std::sync::OnceLock;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QColor, QString};
use my_mail_core::commands::{KeyPlace, Keyboard, place_key};
use my_mail_core::{Appearance, Command, ContrastTheme, Density, Event, Rgb};

use super::engine_policy::ffi::platform_name;
use super::hub;
use super::key_presses;
use super::session_view::{SessionView, screen};
use crate::compositing;
use crate::context;
use crate::decorations;
use crate::dispatch::{Delivery, Once};
use crate::system;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qcolor.h");
        /// Qt's colour type.
        type QColor = cxx_qt_lib::QColor;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QString, app_name, READ, CONSTANT)]
        #[qproperty(QString, version, READ, CONSTANT)]
        #[qproperty(QString, system, READ, CONSTANT)]
        #[qproperty(QString, status_text, READ, NOTIFY)]
        #[qproperty(bool, ready, READ, NOTIFY)]
        #[qproperty(i32, account_count, READ, NOTIFY)]
        #[qproperty(bool, has_accounts, READ, NOTIFY)]
        #[qproperty(QString, screen, READ, NOTIFY)]
        #[qproperty(bool, dark, READ, NOTIFY)]
        #[qproperty(bool, high_contrast, READ, NOTIFY)]
        #[qproperty(bool, reduce_motion, READ, NOTIFY)]
        #[qproperty(bool, compositing, READ, NOTIFY)]
        #[qproperty(bool, compact_density, READ, NOTIFY)]
        #[qproperty(bool, own_title_bar, READ, NOTIFY)]
        #[qproperty(f64, text_scale, READ, NOTIFY)]
        #[qproperty(QColor, accent, READ, NOTIFY = accent_changed)]
        #[qproperty(QColor, accent_on, READ, NOTIFY = accent_changed)]
        #[qproperty(QColor, accent_hover, READ, NOTIFY = accent_changed)]
        #[qproperty(QColor, accent_fill, READ, NOTIFY = accent_changed)]
        #[qproperty(QColor, accent_fill_hover, READ, NOTIFY = accent_changed)]
        #[qproperty(QColor, accent_fill_press, READ, NOTIFY = accent_changed)]
        #[qproperty(QColor, control_on, READ, NOTIFY = accent_changed)]
        #[qproperty(QColor, selection, READ, NOTIFY = accent_changed)]
        #[qproperty(QColor, paper_selection, READ, NOTIFY = accent_changed)]
        #[qproperty(bool, contrast_theme, READ, NOTIFY)]
        #[qproperty(QColor, contrast_window, READ, NOTIFY = contrast_theme_changed)]
        #[qproperty(QColor, contrast_window_text, READ, NOTIFY = contrast_theme_changed)]
        #[qproperty(QColor, contrast_highlight, READ, NOTIFY = contrast_theme_changed)]
        #[qproperty(QColor, contrast_highlight_text, READ, NOTIFY = contrast_theme_changed)]
        #[qproperty(QColor, contrast_hotlight, READ, NOTIFY = contrast_theme_changed)]
        #[qproperty(QColor, contrast_gray_text, READ, NOTIFY = contrast_theme_changed)]
        type Session = super::SessionRust;

        /// The accent's colours are others.
        #[qsignal]
        fn accent_changed(self: Pin<&mut Session>);

        /// The application should close its window and quit (the core received a termination
        /// signal).
        #[qsignal]
        fn quit_requested(self: Pin<&mut Session>);

        /// These keys as this system writes them: "⇧⌘M" on a Mac.
        #[qinvokable]
        fn shown_keys(self: &Session, keys: &QString) -> QString;

        /// What a pressed key does in `place` (`calendar`, `contacts` or `rules`), by the core's table; empty for none of
        /// its keys. `key` and `modifiers` are the event's.
        #[qinvokable]
        fn place_action(self: &Session, place: &QString, key: i32, modifiers: i32) -> QString;

        /// The key that is shown for what is done in that place.
        #[qinvokable]
        fn place_key(self: &Session, place: &QString, action: &QString) -> QString;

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
    system: QString,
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
    /// my-mail draws its own title bars, not the desktop.
    own_title_bar: bool,
    text_scale: f64,
    accent: QColor,
    accent_on: QColor,
    accent_hover: QColor,
    accent_fill: QColor,
    accent_fill_hover: QColor,
    accent_fill_press: QColor,
    control_on: QColor,
    selection: QColor,
    paper_selection: QColor,
    /// A contrast theme of Windows is on, and these are its colours.
    contrast_theme: bool,
    contrast_window: QColor,
    contrast_window_text: QColor,
    contrast_highlight: QColor,
    contrast_highlight_text: QColor,
    contrast_hotlight: QColor,
    contrast_gray_text: QColor,
    view: SessionView,
    /// Follows X11 compositing while the window lives; dropping it stops its thread.
    x11: Option<compositing::CompositingWatch>,
}

impl Default for SessionRust {
    fn default() -> Self {
        let view = SessionView::default();
        let accent = Appearance::default().accent;
        Self {
            app_name: QString::from(my_mail_core::APP_NAME),
            version: QString::from(my_mail_core::VERSION),
            system: QString::from(system::name()),
            status_text: QString::from(view.status_text),
            ready: view.ready,
            account_count: view.account_count,
            has_accounts: view.has_accounts,
            screen: QString::from(screen(&view, false)),
            dark: false,
            high_contrast: false,
            reduce_motion: false,
            compositing: true,
            compact_density: hub::settings().density == Density::Compact,
            own_title_bar: own_title_bar(),
            text_scale: text_scale(),
            accent: colour(accent.accent),
            accent_on: colour(accent.accent_on),
            accent_hover: colour(accent.accent_hover),
            accent_fill: colour(accent.accent_fill),
            accent_fill_hover: colour(accent.accent_fill_hover),
            accent_fill_press: colour(accent.accent_fill_press),
            control_on: colour(accent.control_on),
            selection: colour(accent.selection),
            paper_selection: colour(accent.paper_selection),
            contrast_theme: false,
            contrast_window: QColor::default(),
            contrast_window_text: QColor::default(),
            contrast_highlight: QColor::default(),
            contrast_highlight_text: QColor::default(),
            contrast_hotlight: QColor::default(),
            contrast_gray_text: QColor::default(),
            view,
            x11: None,
        }
    }
}

fn colour(Rgb(red, green, blue): Rgb) -> QColor {
    QColor::from_rgb(red.into(), green.into(), blue.into())
}

/// Whether the desktop can draw title bars here; it is asked once.
pub(crate) fn desktop_draws_title_bars() -> bool {
    static OFFERED: OnceLock<bool> = OnceLock::new();
    *OFFERED.get_or_init(|| decorations::offered(&platform_name().to_string()))
}

/// The setting "Use the desktop's title bar" counts only where the desktop can draw one.
pub(crate) fn own_title_bar() -> bool {
    !(hub::settings().desktop_title_bar && desktop_draws_title_bars())
}

/// The text size setting as a factor.
fn text_scale() -> f64 {
    f64::from(hub::settings().text_size) / 100.0
}

impl qobject::Session {
    fn shown_keys(&self, keys: &QString) -> QString {
        if system::is_mac() {
            QString::from(&my_mail_core::commands::signs(&keys.to_string()))
        } else {
            keys.clone()
        }
    }

    fn place_action(&self, place: &QString, key: i32, modifiers: i32) -> QString {
        let action = key_presses::action(&place.to_string(), key, modifiers, Keyboard::OWN);
        QString::from(action)
    }

    fn place_key(&self, place: &QString, action: &QString) -> QString {
        let key = KeyPlace::named(&place.to_string())
            .map_or("", |place| place_key(place, &action.to_string()));
        QString::from(key)
    }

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
        tracing::debug!(compact = self.compact_density, "density shown");

        let Some(context) = context::get() else {
            tracing::error!("Session created without an application context; it stays empty");
            return;
        };

        // Attach first, then read the current appearance: whatever changes in between arrives
        // as an event after this reading, so the last value shown is always the latest.
        let sink = Box::new(move |event: &Event| {
            let event = event.clone();
            match thread.queue(move |session| session.apply(&event)) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        });
        // With a request to quit that came before this was there.
        context.dispatcher.attach_for(Once::Quit, sink);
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

    /// Its colours first: whoever hears that it is on or off reads them then.
    fn show_contrast_theme(mut self: Pin<&mut Self>, theme: Option<ContrastTheme>) {
        let colours = theme.map(|theme| {
            [
                theme.window,
                theme.window_text,
                theme.highlight,
                theme.highlight_text,
                theme.hotlight,
                theme.gray_text,
            ]
            .map(colour)
        });
        let shown = &*self;
        let same = match &colours {
            None => !shown.contrast_theme,
            Some(colours) => {
                shown.contrast_theme
                    && [
                        &shown.contrast_window,
                        &shown.contrast_window_text,
                        &shown.contrast_highlight,
                        &shown.contrast_highlight_text,
                        &shown.contrast_hotlight,
                        &shown.contrast_gray_text,
                    ] == colours.each_ref()
            }
        };
        if same {
            return;
        }
        let mut rust = self.as_mut().rust_mut();
        rust.contrast_theme = colours.is_some();
        if let Some(colours) = colours {
            [
                rust.contrast_window,
                rust.contrast_window_text,
                rust.contrast_highlight,
                rust.contrast_highlight_text,
                rust.contrast_hotlight,
                rust.contrast_gray_text,
            ] = colours;
        }
        self.contrast_theme_changed();
    }

    /// Shows the core's resolved appearance; Theme follows these properties.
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
        self.as_mut().show_contrast_theme(appearance.contrast_theme);
        let accent = appearance.accent;
        let colours = [
            accent.accent,
            accent.accent_on,
            accent.accent_hover,
            accent.accent_fill,
            accent.accent_fill_hover,
            accent.accent_fill_press,
            accent.control_on,
            accent.selection,
            accent.paper_selection,
        ]
        .map(colour);
        let shown = &*self;
        if [
            &shown.accent,
            &shown.accent_on,
            &shown.accent_hover,
            &shown.accent_fill,
            &shown.accent_fill_hover,
            &shown.accent_fill_press,
            &shown.control_on,
            &shown.selection,
            &shown.paper_selection,
        ] != colours.each_ref()
        {
            let mut rust = self.as_mut().rust_mut();
            [
                rust.accent,
                rust.accent_on,
                rust.accent_hover,
                rust.accent_fill,
                rust.accent_fill_hover,
                rust.accent_fill_press,
                rust.control_on,
                rust.selection,
                rust.paper_selection,
            ] = colours;
            self.accent_changed();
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

    /// Shows the density and the text size; `Theme` follows them.
    pub(crate) fn refresh_settings(mut self: Pin<&mut Self>) {
        let compact = hub::settings().density == Density::Compact;
        if self.compact_density != compact {
            tracing::debug!(compact, "density shown");
            self.as_mut().rust_mut().compact_density = compact;
            self.as_mut().compact_density_changed();
        }
        let own = own_title_bar();
        if self.own_title_bar != own {
            self.as_mut().rust_mut().own_title_bar = own;
            self.as_mut().own_title_bar_changed();
        }
        let scale = text_scale();
        if (self.text_scale - scale).abs() > f64::EPSILON {
            self.as_mut().rust_mut().text_scale = scale;
            self.text_scale_changed();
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
