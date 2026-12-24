//! Links the system gives the running application, from the C++ shim (`app/shims/links.h`).

use std::time::Duration;

use cxx_qt_lib::{QGuiApplication, QString};
use my_mail_core::{AppCommand, Command};

use crate::context;

#[cxx_qt::bridge]
pub mod ffi {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
    }

    extern "Rust" {
        #[cxx_name = "linkArrived"]
        fn link_arrived(link: &QString);
    }

    #[namespace = "mymail"]
    unsafe extern "C++" {
        include!("my-mail/shims/links.h");

        /// From now on every link that arrives goes to the core. Call it once, when the application object
        /// exists.
        #[cxx_name = "hearLinks"]
        fn hear_links();

        /// Runs the event loop until a link arrives, for at most so many milliseconds; empty without one.
        #[cxx_name = "waitForLink"]
        fn wait_for_link(longest: i32) -> QString;

        /// The same event as the system's. For the tests.
        #[cxx_name = "sendLink"]
        fn send_link(link: &QString);

        /// The same, when the event loop runs. For the tests.
        #[cxx_name = "postLink"]
        fn post_link(link: &QString);
    }
}

/// How long a start that is about to hand over waits for its link. The system gives it as soon as the event loop runs;
/// a start without one shows the running my-mail's window that much later.
const LINK_LAST: Duration = Duration::from_secs(1);

/// The link this start was made with, where the system tells it as an event. For a start that hands over and ends: it
/// makes a Qt application of its own, without a window. `before` is called when there is one.
pub(crate) fn link_of_this_start(before: impl FnOnce()) -> Option<String> {
    let app = QGuiApplication::new();
    before();
    let longest = i32::try_from(LINK_LAST.as_millis()).unwrap_or(i32::MAX);
    let link = ffi::wait_for_link(longest);
    drop(app);
    (link != QString::default()).then(|| link.to_string())
}

fn link_arrived(link: &ffi::QString) {
    if let Some(context) = context::get() {
        let link = link.to_string();
        // The core is gone only when my-mail ends.
        let _ = context
            .commands
            .send(Command::App(AppCommand::LinkArrived { link }));
    }
}
