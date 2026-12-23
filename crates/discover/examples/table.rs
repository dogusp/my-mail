//! Makes `table/thunderbird.rs` from a checkout of Thunderbird's database. Run by
//! `table/update.sh`, which fetches the pinned commit:
//!
//! `cargo run -p my-mail-discover --features table-tool --example table -- <checkout> <commit>`

#![allow(
    clippy::print_stdout,
    reason = "a tool that writes the file to its output"
)]

use std::error::Error;
use std::fmt::Write as _;
use std::path::Path;
use std::{env, fs};

use my_mail_discover::table_tool::reduce;
use sha2::{Digest, Sha256};

/// No file of the database comes near it.
const MAX_FILES: usize = 5_000;

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = env::args_os().skip(1);
    let (Some(checkout), Some(commit)) = (arguments.next(), arguments.next()) else {
        return Err("usage: table <checkout> <commit>".into());
    };
    let commit = commit.into_string().map_err(|_| "not a commit")?;
    let mut files = Vec::new();
    for entry in fs::read_dir(Path::new(&checkout).join("ispdb"))? {
        let entry = entry?;
        // A link could lead out of the checkout.
        if entry.file_type()?.is_file() {
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| "a file name that is no text")?;
            files.push((name, fs::read(entry.path())?));
        }
        if files.len() > MAX_FILES {
            return Err("too many files".into());
        }
    }
    files.sort();
    let (contents, left_out) = reduce(&files)?;
    let digest = Sha256::digest(contents.as_bytes());
    let digest = digest.iter().fold(String::new(), |mut text, byte| {
        // Writing into a `String` cannot fail.
        let _ = write!(text, "{byte:02x}");
        text
    });
    print!(
        "\
// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy
// of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Mail providers, reduced from Thunderbird's autoconfiguration database (the \"ISPDB\", created by
// Ben Bucksch and maintained by the Thunderbird project and its contributors).
// Source: https://github.com/thunderbird/autoconfig, folder ispdb,
// commit {commit}
//
// Made by table/update.sh; never edited by hand. What was changed is in table/README.md.
// {} of its {} files have no IMAP with encryption and a password, and are left out.
//
// SHA-256 of what follows: {}

{contents}",
        left_out.len(),
        files.len(),
        digest,
    );
    Ok(())
}
