//! The one call to the keychain that `security-framework` lacks, and all of this crate's `unsafe` on macOS.
//!
//! `SecKeychainGetStatus`
//! (<https://developer.apple.com/documentation/security/seckeychaingetstatus(_:_:)>).

#![allow(unsafe_code)]

use std::ffi::c_void;
use std::ptr;

/// `errSecSuccess`.
const SUCCESS: i32 = 0;
/// `kSecUnlockStateStatus`: the keychain can be read.
const UNLOCKED: u32 = 1;

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    /// `keychain` is a `SecKeychainRef`; null is the default one.
    fn SecKeychainGetStatus(keychain: *mut c_void, status: *mut u32) -> i32;
}

/// Whether the user's default keychain, the login keychain, is unlocked. This asks nothing. `false` also when nobody can say.
pub(super) fn is_default_keychain_open() -> bool {
    let mut status = 0;
    // SAFETY: null is allowed and means the default keychain, and `status` is a `u32` of ours that outlives the call.
    let answer = unsafe { SecKeychainGetStatus(ptr::null_mut(), &raw mut status) };
    answer == SUCCESS && status & UNLOCKED != 0
}
