//! What a crash leaves for the next start, from the C++ shim (`app/shims/crash.cpp`).

#[cxx_qt::bridge]
pub mod ffi {
    #[namespace = "mymail"]
    unsafe extern "C++" {
        include!("my-mail/shims/crash.h");

        /// From now on a crash writes its signal and the time to the file `path`. Call it once;
        /// false when that is not possible.
        #[cxx_name = "noteCrashesIn"]
        fn note_crashes_in(path: &[u8]) -> bool;
    }
}
