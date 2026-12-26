//! `MailBody`: the state behind one `MailBodyView` (ARCHITECTURE §7.2). QML tells it what the engine
//! does and shows what it says; what a page is and what it may load is [`mail_page`]'s, how it comes
//! and goes [`mail_body`]'s.

use std::pin::Pin;
use std::sync::Arc;

use cxx_qt::{CxxQtType as _, Threading as _};
use cxx_qt_lib::{QColor, QString, QUrl};
use my_mail_sanitize::{Colour, PageColours};

use super::hub;
use super::mail_body::{Body, Failure, Loaded, Stage};
use super::mail_engine;
use super::mail_marks;
use super::mail_page::{Deliver, Missing};

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;

        include!("cxx-qt-lib/qcolor.h");
        /// Qt's colour type.
        type QColor = cxx_qt_lib::QColor;

        include!("cxx-qt-lib/qurl.h");
        /// Qt's address type.
        type QUrl = cxx_qt_lib::QUrl;

        include!(<QtCore/QObject>);
        /// Qt's base object. `cxx-qt` has a `QObject` of its own in the bridge.
        #[cxx_name = "QObject"]
        type EngineObject = cxx_qt::QObject;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        /// `state` is "empty", "loading", "shown" or "failed"; `address` is what the engine is to
        /// load; `reason` says why there is nothing, and `can_retry` whether trying again can help.
        /// `starved`: pictures are left out because other messages of the conversation have the room.
        #[qobject]
        #[qml_element]
        #[qproperty(QString, state, READ, NOTIFY)]
        #[qproperty(QString, address, READ, NOTIFY)]
        #[qproperty(QString, reason, READ, NOTIFY)]
        #[qproperty(bool, can_retry, READ, NOTIFY)]
        #[qproperty(bool, starved, READ, NOTIFY)]
        type MailBody = super::MailBodyRust;

        /// Shows the page the core calls `page`, in these colours; nothing when it is empty.
        #[qinvokable]
        fn show(
            self: Pin<&mut MailBody>,
            page: &QString,
            background: &QColor,
            text: &QColor,
            link: &QColor,
            quote: &QColor,
            dark: bool,
        );

        /// Loads the page again after a failure.
        #[qinvokable]
        fn retry(self: Pin<&mut MailBody>);

        /// Loads a page that lacks pictures again, for the room there is now. What has to be fetched once
        /// more is only when the reader `asked`.
        #[qinvokable]
        fn feed(self: Pin<&mut MailBody>, asked: bool);

        /// The profile the view must have, with the engine started; null, and `state` "failed",
        /// when there is no safe one.
        #[qinvokable]
        fn start_engine(self: Pin<&mut MailBody>) -> *mut EngineObject;

        /// Locks the engine's view down, before it loads anything. When that fails, `state` is
        /// "failed" and the view must not be used.
        ///
        /// # Safety
        ///
        /// QML calls it, with a living object or nothing.
        #[qinvokable]
        unsafe fn lock(self: Pin<&mut MailBody>, view: *mut EngineObject) -> bool;

        /// Whether the engine may go to `url`.
        #[qinvokable]
        fn may_open(self: &MailBody, url: &QString) -> bool;

        /// The engine has left the page before for this one.
        #[qinvokable]
        fn arrived(self: Pin<&mut MailBody>);

        /// The engine has drawn since [`arrived`](Self::arrived).
        #[qinvokable]
        fn drawn(self: Pin<&mut MailBody>);

        /// The engine is done loading `url`.
        #[qinvokable]
        fn loaded(self: Pin<&mut MailBody>, url: &QString, succeeded: bool);

        /// The process that shows the page ended.
        #[qinvokable]
        fn crashed(self: Pin<&mut MailBody>);

        /// The address to report for a link at `url`; empty for none. It is encoded, in ASCII: Qt's
        /// text for an address has look-alike letters where the message has `xn--`.
        #[qinvokable]
        fn link(self: &MailBody, url: &QUrl) -> QString;

        /// The script that answers with the text of the page, for `Search.marksOf`. This and
        /// [`show_marks_script`](Self::show_marks_script) are for the isolated world only.
        #[qinvokable]
        fn read_text_script(self: &MailBody) -> QString;

        /// The script that marks `marks` in the text read last: bands in `band` behind the words, which
        /// are written in `text`. Empty ones take the marks away.
        #[qinvokable]
        fn show_marks_script(
            self: &MailBody,
            marks: &QString,
            band: &QColor,
            text: &QColor,
        ) -> QString;

        /// Looks whether the engine has drawn the page at the size it has; its view answers with
        /// `looked`.
        ///
        /// # Safety
        ///
        /// As [`lock`](Self::lock).
        #[qinvokable]
        unsafe fn look(self: &MailBody, view: *mut EngineObject);

        /// Scrolls the page in the engine's view by this many pixels.
        ///
        /// # Safety
        ///
        /// As [`lock`](Self::lock).
        #[qinvokable]
        unsafe fn scroll(self: &MailBody, view: *mut EngineObject, x: f64, y: f64);
    }

    impl cxx_qt::Threading for MailBody {}
}

/// The Rust side of `MailBody`: the properties as QML last read them, and the state.
pub struct MailBodyRust {
    state: QString,
    address: QString,
    reason: QString,
    can_retry: bool,
    starved: bool,
    body: Body,
    /// What the reading pane was told of the page's pictures.
    told: Option<(String, Missing)>,
}

impl Default for MailBodyRust {
    fn default() -> Self {
        let body = Body::default();
        Self {
            state: QString::from(body.stage().name()),
            address: QString::from(&body.address()),
            reason: QString::default(),
            can_retry: false,
            starved: false,
            body,
            told: None,
        }
    }
}

impl qobject::MailBody {
    fn show(
        mut self: Pin<&mut Self>,
        page: &QString,
        background: &QColor,
        text: &QColor,
        link: &QColor,
        quote: &QColor,
        dark: bool,
    ) {
        let colours = PageColours {
            background: colour(background),
            text: colour(text),
            link: colour(link),
            quote: colour(quote),
            dark,
        };
        let deliver = self.deliver();
        if self
            .as_mut()
            .rust_mut()
            .body
            .show(&page.to_string(), colours, deliver)
        {
            self.publish();
        }
    }

    fn retry(mut self: Pin<&mut Self>) {
        let deliver = self.deliver();
        if self.as_mut().rust_mut().body.retry(deliver) {
            self.publish();
        }
    }

    fn feed(mut self: Pin<&mut Self>, asked: bool) {
        let deliver = self.deliver();
        if self.as_mut().rust_mut().body.feed(asked, deliver) {
            self.publish();
        }
    }

    /// Takes a remote picture to Qt's thread and to the engine. A view that is gone has no page that
    /// waits for one, so a picture that finds none is dropped.
    fn deliver(&self) -> Deliver {
        let thread = self.qt_thread();
        Arc::new(move |request, result| {
            let queued = thread.queue(move |body| {
                mail_engine::deliver(request, &result);
                // It may have found no room.
                body.publish();
            });
            if queued.is_err() {
                tracing::debug!("a picture came for a view that is gone");
            }
        })
    }

    fn start_engine(self: Pin<&mut Self>) -> *mut qobject::EngineObject {
        match mail_engine::profile() {
            Ok(profile) => profile,
            Err(problem) => {
                tracing::error!(?problem, "HTML messages cannot be shown");
                self.change(|body| body.fail(Failure::Engine(problem)));
                std::ptr::null_mut()
            }
        }
    }

    unsafe fn lock(self: Pin<&mut Self>, view: *mut qobject::EngineObject) -> bool {
        // SAFETY: the caller's.
        let locked = unsafe { mail_engine::ffi::lock_mail_view(view) };
        if !locked {
            let problem = mail_engine::EngineProblem::Profile;
            tracing::error!("the message view cannot be locked down");
            self.change(|body| body.fail(Failure::Engine(problem)));
        }
        locked
    }

    fn may_open(&self, url: &QString) -> bool {
        self.rust().body.may_open(&url.to_string())
    }

    fn arrived(self: Pin<&mut Self>) {
        self.change(Body::arrived);
    }

    fn drawn(self: Pin<&mut Self>) {
        self.change(Body::drawn);
    }

    fn loaded(self: Pin<&mut Self>, url: &QString, succeeded: bool) {
        let how = if succeeded {
            Loaded::Succeeded
        } else {
            Loaded::Failed
        };
        let url = url.to_string();
        self.change(|body| body.loaded(&url, how));
    }

    fn crashed(self: Pin<&mut Self>) {
        tracing::warn!("the process showing a message ended");
        self.change(|body| body.fail(Failure::Crashed));
    }

    fn link(&self, url: &QUrl) -> QString {
        let encoded = url.to_encoded();
        std::str::from_utf8(encoded.as_slice())
            .ok()
            .and_then(Body::link)
            .map_or_else(QString::default, QString::from)
    }

    fn read_text_script(&self) -> QString {
        QString::from(&mail_marks::read_script())
    }

    fn show_marks_script(&self, marks: &QString, band: &QColor, text: &QColor) -> QString {
        let script = mail_marks::show_script(
            &marks.to_string(),
            colour(band),
            channel(band.alpha()),
            colour(text),
        );
        QString::from(&script)
    }

    unsafe fn look(&self, view: *mut qobject::EngineObject) {
        // SAFETY: the caller's.
        unsafe { mail_engine::ffi::look_at_mail_view(view) };
    }

    unsafe fn scroll(&self, view: *mut qobject::EngineObject, x: f64, y: f64) {
        // SAFETY: the caller's.
        unsafe { mail_engine::ffi::scroll_mail_view(view, x, y) };
    }

    fn change(mut self: Pin<&mut Self>, change: impl FnOnce(&mut Body)) {
        change(&mut self.as_mut().rust_mut().body);
        self.publish();
    }

    /// Tells QML what changed. The state comes last: who follows it finds the rest in place.
    fn publish(mut self: Pin<&mut Self>) {
        let (state, address, reason, can_retry) = {
            let body = &self.rust().body;
            let (reason, can_retry) = match body.stage() {
                Stage::Failed(failure) => (failure.reason(), failure.can_retry()),
                _ => ("", false),
            };
            (
                QString::from(body.stage().name()),
                QString::from(&body.address()),
                QString::from(reason),
                can_retry,
            )
        };
        if self.reason != reason {
            self.as_mut().rust_mut().reason = reason;
            self.as_mut().reason_changed();
        }
        if self.can_retry != can_retry {
            self.as_mut().rust_mut().can_retry = can_retry;
            self.as_mut().can_retry_changed();
        }
        let starved = self.rust().body.is_starved();
        if self.starved != starved {
            self.as_mut().rust_mut().starved = starved;
            self.as_mut().starved_changed();
        }
        let missing = self.rust().body.missing();
        let missing = missing.map(|(page, missing)| (page.to_owned(), missing));
        if let Some((page, missing)) = missing
            && self.told.as_ref() != Some(&(page.clone(), missing))
        {
            self.as_mut().rust_mut().told = Some((page.clone(), missing));
            hub::pictures_missing(page, missing);
        }
        let state_changed = self.state != state;
        self.as_mut().rust_mut().state = state;
        if self.address != address {
            self.as_mut().rust_mut().address = address;
            self.as_mut().address_changed();
        }
        if state_changed {
            self.as_mut().state_changed();
        }
    }
}

/// `colour` without its opacity: a page has a solid background.
fn channel(value: i32) -> u8 {
    u8::try_from(value).unwrap_or_default()
}

fn colour(colour: &QColor) -> Colour {
    Colour {
        red: channel(colour.red()),
        green: channel(colour.green()),
        blue: channel(colour.blue()),
    }
}
