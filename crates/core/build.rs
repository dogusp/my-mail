//! Lists the licences of everything linked into my-mail, for `my_mail_core::licences()`.
//!
//! The packages are Cargo's own answer for this build's target: what the application depends on, without
//! what only builds or tests it. The texts are the files each package ships. What is linked and is not a
//! package is in `src/licences.rs`.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::error::Error;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

/// The packages that are the application: my-mail and the two programs beside it in every package.
const APPLICATION: [&str; 3] = ["my-mail", "my-mail-pst-helper", "my-mail-seal-helper"];
/// Without it the last one is empty (`crates/seal-helper/Cargo.toml`).
const FEATURES: &str = "my-mail-seal-helper/program";

type Failure = Box<dyn Error>;

fn main() -> Result<(), Failure> {
    let here = PathBuf::from(variable("CARGO_MANIFEST_DIR")?);
    let root = here.join("../..");
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=licences");
    println!(
        "cargo::rerun-if-changed={}",
        root.join("Cargo.lock").display()
    );
    let packages = linked_packages(&root.join("Cargo.toml"))?;
    let out = PathBuf::from(variable("OUT_DIR")?);
    let mut texts: BTreeMap<String, usize> = BTreeMap::new();
    let mut list = String::from("&[\n");
    for ((name, version), package) in &packages {
        let text = text(package, &here)?;
        let next = texts.len();
        // Many ship the same text to the letter.
        let number = *texts.entry(text).or_insert(next);
        let licence = package["license"].as_str().unwrap_or_default();
        writeln!(
            list,
            "Licence {{ name: {name:?}, version: {version:?}, licence: {licence:?}, \
             text: include_str!(\"licence-{number}.txt\") }},"
        )?;
    }
    list.push_str("]\n");
    for (text, number) in &texts {
        fs::write(out.join(format!("licence-{number}.txt")), text)?;
    }
    fs::write(out.join("licences.rs"), list)?;
    released(&root.join("CHANGELOG.md"))?;
    Ok(())
}

/// The day this version was released, `YYYY-MM-DD` in the variable `RELEASED`, from its heading in the changelog; empty when
/// it has none yet.
fn released(changelog: &Path) -> Result<(), Failure> {
    println!("cargo::rerun-if-changed={}", changelog.display());
    let heading = format!("## [{}] - ", variable("CARGO_PKG_VERSION")?);
    let text = fs::read_to_string(changelog)?;
    let day = text.lines().find_map(|line| line.strip_prefix(&heading));
    println!(
        "cargo::rustc-env=RELEASED={}",
        day.unwrap_or_default().trim()
    );
    Ok(())
}

fn variable(name: &str) -> Result<String, Failure> {
    env::var(name).map_err(|error| format!("{name}: {error}").into())
}

/// The packages of others that are linked into the application, by name and version.
fn linked_packages(manifest: &Path) -> Result<BTreeMap<(String, String), Value>, Failure> {
    // Not `--offline`: a first build of the application has not fetched what only the tests need, which
    // Cargo wants to know of here. With vendored sources nothing is fetched.
    let output = Command::new(variable("CARGO")?)
        .args(["metadata", "--format-version=1", "--locked"])
        .args(["--filter-platform", &variable("TARGET")?])
        .args(["--features", FEATURES])
        .arg("--manifest-path")
        .arg(manifest)
        .output()?;
    if !output.status.success() {
        let why = String::from_utf8_lossy(&output.stderr);
        return Err(format!("cargo metadata failed: {why}").into());
    }
    let metadata: Value = serde_json::from_slice(&output.stdout)?;
    let by_id = |list: &Value| -> BTreeMap<String, Value> {
        let list = list.as_array().into_iter().flatten();
        list.filter_map(|one| Some((one["id"].as_str()?.to_owned(), one.clone())))
            .collect()
    };
    let packages = by_id(&metadata["packages"]);
    let nodes = by_id(&metadata["resolve"]["nodes"]);
    // One of this workspace has no source, and nobody else's can take its name.
    let is_ours = |package: &Value| {
        package["source"].is_null() && APPLICATION.iter().any(|name| package["name"] == *name)
    };
    let ours = packages.iter().filter(|(_, package)| is_ours(package));
    let mut next: Vec<String> = ours.map(|(id, _)| id.clone()).collect();
    if next.len() != APPLICATION.len() {
        return Err("a part of the application is not in the workspace".into());
    }

    let mut linked = BTreeSet::new();
    while let Some(id) = next.pop() {
        if !linked.insert(id.clone()) {
            continue;
        }
        let dependencies = nodes.get(&id).and_then(|node| node["deps"].as_array());
        for dependency in dependencies.into_iter().flatten() {
            let kinds = dependency["dep_kinds"].as_array();
            let is_linked = kinds
                .into_iter()
                .flatten()
                .any(|kind| kind["kind"].is_null());
            if let Some(id) = dependency["pkg"].as_str()
                && is_linked
                && packages.get(id).is_some_and(|package| !is_macro(package))
            {
                next.push(id.to_owned());
            }
        }
    }
    let named = |id: &String| {
        let package = packages.get(id)?;
        // Without a source it is one of this workspace.
        package["source"].as_str()?;
        let name = package["name"].as_str()?.to_owned();
        let version = package["version"].as_str()?.to_owned();
        Some(((name, version), package.clone()))
    };
    Ok(linked.iter().filter_map(named).collect())
}

/// Whether a package runs in the compiler and not in the application.
fn is_macro(package: &Value) -> bool {
    let targets = package["targets"].as_array().into_iter().flatten();
    let kinds = targets.flat_map(|target| target["kind"].as_array().into_iter().flatten());
    kinds.into_iter().any(|kind| kind == "proc-macro")
}

/// The licence text of a package: the files it ships, or the one of `licences/` for its repository.
fn text(package: &Value, here: &Path) -> Result<String, Failure> {
    let name = package["name"].as_str().unwrap_or_default();
    let manifest = Path::new(package["manifest_path"].as_str().unwrap_or_default());
    let directory = manifest.parent().ok_or("a package without a directory")?;
    let mut files = licence_files(directory)?;
    if let Some(file) = package["license_file"].as_str() {
        files.insert(directory.join(file));
    }
    let licence = package["license"].as_str().unwrap_or_default();
    // Where MIT alone may be chosen, it is, and the others need not be read.
    if !licence.contains("AND") && licence.split([' ', '/']).any(|one| one == "MIT") {
        let is_mit = |file: &PathBuf| {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            name.to_ascii_uppercase().contains("MIT")
        };
        if let Some(mit) = files.iter().find(|file| is_mit(file)).cloned() {
            files = BTreeSet::from([mit]);
        }
    }
    if files.is_empty() && name.starts_with("cxx-qt") {
        files.insert(here.join("licences/cxx-qt.txt"));
    }
    if files.is_empty() && package["repository"] == "https://github.com/madsmtm/objc2" {
        files.insert(here.join("licences/objc2.txt"));
    }
    if files.is_empty() {
        return Err(format!(
            "{name} ships no licence text: put it into crates/core/licences and name it in build.rs"
        )
        .into());
    }
    let mut texts = Vec::new();
    for file in files {
        let text = fs::read(&file).map_err(|error| format!("{}: {error}", file.display()))?;
        texts.push(String::from_utf8_lossy(&text).trim_end().to_owned());
    }
    if licence.contains("MPL-2.0") || licence.contains("LGPL") {
        // They ask for saying where the source is.
        let repository = package["repository"]
            .as_str()
            .unwrap_or("https://crates.io");
        texts.insert(0, format!("The source code of {name} is at {repository}."));
    }
    Ok(texts.join("\n\n\n"))
}

/// The files of `directory`, and of a folder of licences in it, that are about its licence.
fn licence_files(directory: &Path) -> Result<BTreeSet<PathBuf>, Failure> {
    const NAMES: &[&str] = &[
        "LICENSE",
        "LICENCE",
        "COPYING",
        "COPYRIGHT",
        "NOTICE",
        "UNLICENSE",
    ];
    let mut found = BTreeSet::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_ascii_uppercase();
        if !NAMES.iter().any(|known| name.starts_with(known)) {
            continue;
        }
        if entry.file_type()?.is_dir() {
            for inner in fs::read_dir(entry.path())? {
                let inner = inner?;
                if inner.file_type()?.is_file() {
                    found.insert(inner.path());
                }
            }
        } else {
            found.insert(entry.path());
        }
    }
    Ok(found)
}
