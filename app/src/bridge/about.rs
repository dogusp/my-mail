//! `About`: the QML singleton of Settings → About (ARCHITECTURE §9.13). Its words are written in
//! `about_view.rs`, those of "Copy details" by the core.

use core::pin::Pin;
use std::path::Path;

use cxx_qt::Threading;
use cxx_qt_lib::QString;
use my_mail_core::{AppCommand, AppEvent, AppPage, Command, Event, licences};

use super::about_view::{made_with, page_failed, source, version};
use super::desktop::ffi::{copy_to_clipboard, qt_version};
use super::desktop::parent_window;
use super::engine_policy::ffi::platform_name;
use super::hub;
use super::sign_in::send;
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
        type About = super::AboutRust;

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
}

impl Default for AboutRust {
    fn default() -> Self {
        // Where the core looks for it, too.
        let flatpak = Path::new("/.flatpak-info").exists();
        Self {
            version_text: QString::from(&version(flatpak)),
            source_text: QString::from(source()),
            made_with_text: QString::from(&made_with(licences())),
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

    fn open_source(&self) {
        open(AppPage::Source);
    }

    fn open_report(&self) {
        open(AppPage::Report);
    }
}
