//! Links the system gives the running application, from the C++ shim (`app/shims/links.h`).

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

        /// The same event as the system's. For the tests.
        #[cxx_name = "sendLink"]
        fn send_link(link: &QString);
    }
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
