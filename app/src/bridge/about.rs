//! `About`: the QML singleton of Settings → About (ARCHITECTURE §9.13). Its words are written in
//! `about_view.rs`, those of "Copy details" by the core.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use my_mail_core::{
    AppCommand, AppEvent, AppPage, Command, Event, NewVersion, Package, TimeZone, Timestamp,
    VERSION, licences, months_since, released,
};

use super::about_view::{made_with, page_failed, source, version};
use super::desktop::ffi::{copy_to_clipboard, qt_version};
use super::desktop::parent_window;
use super::engine_policy::ffi::platform_name;
use super::hub;
use super::new_version_view::{Face, NewVersionView};
use super::sign_in::send;
use super::when::Calendar;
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
        #[qproperty(QString, version_text, READ, CONSTANT)]
        #[qproperty(QString, source_text, READ, CONSTANT)]
        #[qproperty(QString, made_with_text, READ, CONSTANT)]
        #[qproperty(QString, news_sign, READ, NOTIFY = news_changed)]
        #[qproperty(QString, news_title, READ, NOTIFY = news_changed)]
        #[qproperty(QString, news_text, READ, NOTIFY = news_changed)]
        #[qproperty(QString, ask_text, READ, NOTIFY = news_changed)]
        #[qproperty(bool, urgent, READ, NOTIFY = news_changed)]
        #[qproperty(QString, page_text, READ, NOTIFY = news_changed)]
        type About = super::AboutRust;

        /// The row about new versions changed.
        #[qsignal]
        fn news_changed(self: Pin<&mut About>);

        /// What came of asking for a new version is to be said aloud.
        #[qsignal]
        fn announcement(self: Pin<&mut About>, text: QString);

        /// Has GitHub asked whether there is a newer version. Nothing else does.
        #[qinvokable]
        fn ask(self: Pin<&mut About>);

        /// The user does not want to know any more.
        #[qinvokable]
        fn cancel(self: Pin<&mut About>);

        /// Shows the newest version's page in the browser.
        #[qinvokable]
        fn open_newest(self: &About);

        /// The page is shown.
        #[qinvokable]
        fn enter(self: Pin<&mut About>);

        /// The page is left.
        #[qinvokable]
        fn leave(self: Pin<&mut About>);

        /// Puts what a report needs on the clipboard.
        #[qinvokable]
        fn copy_details(self: &About);

        /// Shows the source code in the browser.
        #[qinvokable]
        fn open_source(self: &About);

        /// Shows the form for a report in the browser.
        #[qinvokable]
        fn open_report(self: &About);
    }

    impl cxx_qt::Threading for About {}
    impl cxx_qt::Initialize for About {}
}

/// The Rust side of `About`.
#[allow(clippy::struct_field_names)] // the names of the properties
pub struct AboutRust {
    version_text: QString,
    source_text: QString,
    made_with_text: QString,
    news_sign: QString,
    news_title: QString,
    news_text: QString,
    ask_text: QString,
    urgent: bool,
    page_text: QString,
    news: NewVersionView,
    package: Option<Package>,
}

impl Default for AboutRust {
    fn default() -> Self {
        let package = Package::of_this_copy();
        Self {
            version_text: QString::from(&version(package)),
            source_text: QString::from(source()),
            made_with_text: QString::from(&made_with(licences())),
            news_sign: QString::default(),
            news_title: QString::default(),
            news_text: QString::default(),
            ask_text: QString::default(),
            urgent: false,
            page_text: QString::default(),
            news: NewVersionView::default(),
            package,
        }
    }
}

impl cxx_qt::Initialize for qobject::About {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        let Some(context) = context::get() else {
            tracing::error!("About created without an application context: nothing can be copied");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            let queued = match event {
                Event::App(AppEvent::Details(text)) => {
                    let text = text.clone();
                    thread.queue(move |_| copy_to_clipboard(&QString::from(&text)))
                }
                Event::App(AppEvent::NewVersion(answer)) => {
                    let answer = answer.clone();
                    thread.queue(move |about| about.answered(answer))
                }
                Event::App(AppEvent::PageFailed(page)) => {
                    let page = *page;
                    thread.queue(move |_| hub::tell(page_failed(page)))
                }
                _ => return Delivery::Delivered,
            };
            match queued {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
    }
}

fn open(page: AppPage) {
    let window = parent_window();
    send(Command::App(AppCommand::OpenPage { page, window }));
}

impl qobject::About {
    fn copy_details(&self) {
        let window_system = match platform_name().to_string().as_str() {
            "wayland" => "Wayland".to_owned(),
            "xcb" => "X11".to_owned(),
            other => other.to_owned(),
        };
        send(Command::App(AppCommand::QueryDetails {
            qt: qt_version().to_string(),
            window_system,
        }));
    }

    fn ask(mut self: Pin<&mut Self>) {
        if self.as_mut().rust_mut().news.ask() {
            send(Command::App(AppCommand::AskForNewVersion));
        }
        self.show(true);
    }

    fn cancel(mut self: Pin<&mut Self>) {
        if self.as_mut().rust_mut().news.cancel() {
            send(Command::App(AppCommand::StopAsking));
        }
        self.show(false);
    }

    fn open_newest(&self) {
        open(AppPage::Newest);
    }

    fn enter(self: Pin<&mut Self>) {
        self.show(false);
    }

    fn leave(mut self: Pin<&mut Self>) {
        if self.as_mut().rust_mut().news.leave() {
            send(Command::App(AppCommand::StopAsking));
        }
    }

    fn answered(mut self: Pin<&mut Self>, answer: NewVersion) {
        if self.as_mut().rust_mut().news.answered(answer) {
            self.show(true);
        }
    }

    /// Writes the row, and says it aloud.
    fn show(mut self: Pin<&mut Self>, aloud: bool) {
        let now = Timestamp::now();
        let released = released();
        let months = released.map(|day| months_since(day, now, &TimeZone::system()));
        let calendar = Calendar::system(now);
        let date = |day| calendar.plain(day);
        let face = self
            .news
            .face(VERSION, released, months, self.package, date);
        let words = format!("{}. {}", face.title, face.text);
        let Face {
            sign,
            title,
            text,
            ask,
            urgent,
            page,
        } = face;
        let mut rust = self.as_mut().rust_mut();
        rust.news_sign = QString::from(sign.name());
        rust.news_title = QString::from(&title);
        rust.news_text = QString::from(&text);
        rust.ask_text = QString::from(ask);
        rust.urgent = urgent;
        rust.page_text = QString::from(page);
        self.as_mut().news_changed();
        if aloud {
            self.announcement(QString::from(&words));
        }
    }

    fn open_source(&self) {
        open(AppPage::Source);
    }

    fn open_report(&self) {
        open(AppPage::Report);
    }
}
