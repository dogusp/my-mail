//! No test reaches a real server unless it is a live one: that the guard
//! (`my_mail_auth::guard`) is part of every test build, and that no test sends requests around it.
//! That the guard itself works is tested where the requests are sent (`crates/auth`,
//! `crates/graph`).

#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

/// The crates that make requests; their `test-endpoints` feature builds the guard in.
const CLIENTS: [&str; 12] = [
    "my-mail-auth",
    "my-mail-graph",
    "my-mail-gmail",
    "my-mail-google",
    "my-mail-net",
    "my-mail-imap",
    "my-mail-smtp",
    "my-mail-discover",
    "my-mail-dav",
    "my-mail-provider",
    "my-mail-pictures",
    "my-mail-trust",
];

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn metadata() -> Value {
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--format-version=1", "--no-deps", "--offline"])
        .current_dir(workspace())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

fn names(list: &Value) -> Vec<&str> {
    let list = list.as_array().unwrap();
    list.iter().map(|name| name.as_str().unwrap()).collect()
}

#[test]
fn every_crate_that_can_make_requests_tests_with_the_guard() {
    let metadata = metadata();
    let packages = metadata["packages"].as_array().unwrap();
    let mut checked = 0;
    for package in packages {
        let name = package["name"].as_str().unwrap();
        let dependencies = package["dependencies"].as_array().unwrap();
        let uses_clients = CLIENTS.contains(&name)
            || dependencies
                .iter()
                .any(|dependency| CLIENTS.contains(&dependency["name"].as_str().unwrap()));
        if !uses_clients {
            continue;
        }
        checked += 1;
        // The graph crate's feature turns on auth's; a crate's own feature of the name (the
        // app's) turns on both.
        let guarded = dependencies.iter().any(|dependency| {
            let on = dependency["name"].as_str().unwrap();
            dependency["kind"] == "dev"
                && (CLIENTS.contains(&on) || on == name)
                && names(&dependency["features"]).contains(&"test-endpoints")
        });
        assert!(
            guarded,
            "{name} has tests without the guard: add the dev-dependency feature"
        );
    }
    assert!(
        checked >= 10,
        "the clients, sync, core and the app: {checked}"
    );

    let graph = packages
        .iter()
        .find(|package| package["name"] == "my-mail-graph")
        .unwrap();
    assert_eq!(
        names(&graph["features"]["test-endpoints"]),
        ["my-mail-auth/test-endpoints"]
    );
}

fn rust_files(directory: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name != "target") {
                rust_files(&path, files);
            }
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
}

/// A file that makes a client of its own checks its addresses with the guard too, unless it holds
/// live tests, which are ignored without `MY_MAIL_LIVE=1`.
#[test]
fn no_file_sends_requests_around_the_guard() {
    let mut files = Vec::new();
    for directory in ["crates", "app"] {
        rust_files(&workspace().join(directory), &mut files);
    }
    let this = Path::new(file!()).file_name().unwrap();
    let mut clients = 0;
    for path in files {
        if path.file_name() == Some(this) {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap();
        // Named in full or brought in by a `use`.
        let builds = text.contains("reqwest") && text.contains("Client::builder()");
        if !builds && !text.contains("reqwest::Client") && !text.contains("reqwest::get") {
            continue;
        }
        clients += 1;
        let live = path.file_name().is_some_and(|name| name == "live.rs")
            && text.contains("MY_MAIL_LIVE")
            && text.contains("#[ignore");
        assert!(
            live || text.contains("guard::local_only("),
            "{} sends requests the guard does not see",
            path.display()
        );
    }
    assert!(clients >= 8, "the clients were found: {clients}");
}

/// Whether a name is looked up or a connection made outside of the tests' own code: such a file asks the guard first.
#[test]
fn no_file_looks_up_or_connects_around_the_guard() {
    let mut files = Vec::new();
    for directory in ["crates", "app"] {
        rust_files(&workspace().join(directory), &mut files);
    }
    let mut found = 0;
    for path in files {
        let shown = path.display().to_string().replace('\\', "/");
        // Tests and the fakes they start speak to ports they opened themselves.
        if !shown.contains("/src/") || shown.contains("/tests/") || shown.contains("/fake") {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap();
        let code = text.split("\nmod tests {").next().unwrap();
        for (way, guard) in [
            ("lookup_host(", "guard::local_name("),
            ("builder_tokio()", "guard::no_system_dns("),
            ("TcpStream::connect(", "guard::local_address("),
        ] {
            let ways = code.matches(way).count();
            found += ways;
            assert!(
                code.matches(guard).count() >= ways,
                "{shown}: `{way}` without `{guard}`"
            );
        }
    }
    assert!(found >= 8, "the places were found: {found}");
}

/// The crates whose tests reach servers through others build every client below them with the guard.
#[test]
fn core_and_app_build_every_client_with_the_guard() {
    let metadata = metadata();
    let packages = metadata["packages"].as_array().unwrap();
    for name in ["my-mail-core", "my-mail"] {
        let package = packages.iter().find(|package| package["name"] == name);
        let dependencies = package.unwrap()["dependencies"].as_array().unwrap();
        for client in [
            "my-mail-auth",
            "my-mail-graph",
            "my-mail-gmail",
            "my-mail-google",
            "my-mail-discover",
            "my-mail-dav",
        ] {
            assert!(
                dependencies.iter().any(|dependency| {
                    dependency["name"] == client
                        && dependency["kind"] == "dev"
                        && names(&dependency["features"]).contains(&"test-endpoints")
                }),
                "{name} builds {client} without the guard"
            );
        }
    }
}
