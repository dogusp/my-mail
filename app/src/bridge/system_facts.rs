//! How the system looks and whether there is a network, from the C++ shim (`app/shims/system_facts.h`).

use crate::system_facts::{no_system_network, tell_system_look, tell_system_network};

#[cxx_qt::bridge]
pub mod ffi {
    /// Whether the system is light or dark.
    enum SystemScheme {
        /// It does not say.
        Unknown,
        Light,
        Dark,
    }

    /// How far the network reaches.
    enum SystemReach {
        /// The system does not say.
        Unknown,
        Nowhere,
        /// Not further than the computers around, as far as the system can see.
        Nearby,
        Internet,
    }

    extern "Rust" {
        /// `accent` is `0xAARRGGBB`.
        #[cxx_name = "tellSystemLook"]
        fn tell_system_look(
            scheme: SystemScheme,
            high_contrast: bool,
            reduced_motion: bool,
            accent: u32,
        );

        #[cxx_name = "tellSystemNetwork"]
        fn tell_system_network(reach: SystemReach, captive: bool, metered: bool);

        #[cxx_name = "noSystemNetwork"]
        fn no_system_network();
    }

    #[namespace = "mymail"]
    unsafe extern "C++" {
        include!("my-mail/shims/system_facts.h");

        /// Tells the look now, the network once the event loop runs, and both at every change. Call it
        /// once, when the application object exists.
        #[cxx_name = "followSystem"]
        fn follow_system();

        /// How many milliseconds apart two clicks are still a double one, as the system has it.
        #[cxx_name = "doubleClickInterval"]
        fn double_click_interval() -> i32;

        /// Another accent colour in the application's palette, as when the user chooses one in the system. For
        /// the tests.
        #[cxx_name = "changeAccent"]
        fn change_accent(accent: u32);
    }
}
