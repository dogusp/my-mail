//! What a crash leaves for the next start, from the C++ shim (`app/shims/crash.h`).

#[cxx_qt::bridge]
pub mod ffi {
    #[namespace = "mymail"]
    unsafe extern "C++" {
        include!("my-mail/shims/crash.h");

        /// From now on a crash writes its signal and the time to the file `path`. Call it once;
        /// false when that is not possible. The path is what `OsStr::as_encoded_bytes` gives: the
        /// system's own bytes, and UTF-8 on Windows.
        #[cxx_name = "noteCrashesIn"]
        fn note_crashes_in(path: &[u8]) -> bool;
    }
}
