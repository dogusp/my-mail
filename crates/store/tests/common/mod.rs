//! Helpers shared by the store's integration tests.

// Each test file uses some of the helpers; they may unwrap, a failure is a failing test.
#![allow(dead_code, unreachable_pub, clippy::unwrap_used)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use my_mail_model::{AppRegistration, DisplayName, IdentityKey, NewAccount, ObjectId};

/// A made-up organisation's directory.
pub const TENANT: &str = "11111111-2222-4333-8444-555555555555";

/// A new work account whose object id ends in `number`.
pub fn new_account(number: u16) -> NewAccount {
    let mut bytes = [0x33; 16];
    bytes[14..].copy_from_slice(&number.to_be_bytes());
    NewAccount {
        identity: IdentityKey {
            tenant_id: TENANT.parse().unwrap(),
            object_id: ObjectId::from_bytes(bytes).unwrap(),
        },
        address: format!("user{number}@example.com").parse().unwrap(),
        display_name: DisplayName::new(&format!("User {number}")),
        registration: AppRegistration::MyMail,
    }
}

/// The permission bits of `path`.
pub fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

/// Sets the permission bits of `path`.
pub fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// Whether this process ignores file permissions (root, or a capability that overrides them), in
/// which case the read-only tests cannot make anything read-only.
pub fn permissions_are_ignored(scratch: &Path) -> bool {
    let probe = scratch.join("permission-probe");
    fs::create_dir(&probe).unwrap();
    set_mode(&probe, 0o500);
    let ignored = fs::write(probe.join("file"), b"").is_ok();
    set_mode(&probe, 0o700);
    fs::remove_dir_all(&probe).unwrap();
    if ignored {
        eprintln!(
            "this process ignores file permissions (root?); the read-only case cannot be made"
        );
    }
    ignored
}
