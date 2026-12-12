use crate::bundle::BASELINE;
use crate::error::{Failure, Outcome};
use crate::jsonio::{digest, digest_bytes, encoded};
use serde_json::{Map, Value, json};
use std::fs;
use std::path::Path;
use std::process::Command;

const DRIVER: &str = "firemage-mount-bench";
const SEPARATOR: &str = "\n[[package]]\n";

fn refuse(message: &str) -> Failure {
    Failure::failed(message)
}

fn parse(text: &str) -> Outcome<toml::Value> {
    toml::from_str(text).map_err(|error| Failure::failed(format!("invalid TOML: {error}")))
}

/// The driver manifest without its one approved `benchmark-faults` feature declaration.
pub fn baseline_manifest(text: &str) -> Outcome<String> {
    let mut parsed = parse(text)?;
    let features = parsed
        .as_table_mut()
        .and_then(|table| table.remove("features"));
    let approved = parse(
        "benchmark-faults = [\"firemage-mount-sync/benchmark-faults\", \"firemage-mount-fs/benchmark-faults\", \"firemage-mount-protocol/benchmark-faults\"]",
    )?;
    if features != Some(approved) {
        return Err(refuse(
            "Driver features differ from the approved fault-only declaration",
        ));
    }
    let start = text
        .find("\n[features]")
        .map(|index| index + 1)
        .filter(|_| !text.starts_with("[features]"))
        .ok_or_else(|| {
            refuse("Baseline manifest changed outside the approved feature declaration")
        })?;
    let end = text[start + 1..]
        .find("\n[")
        .map_or(text.len(), |offset| start + 1 + offset + 1);
    let variant = format!("{}{}", &text[..start], &text[end..]);
    if text.matches("\n[features]").count() != 1 || parse(&variant)? != parsed {
        return Err(refuse(
            "Baseline manifest changed outside the approved feature declaration",
        ));
    }
    Ok(variant)
}

/// A digest over every driver file, with the manifest replaced by its baseline variant when asked.
pub fn driver_digest(root: &Path, baseline: bool) -> Outcome<String> {
    let directory = root.join("crates/mount-bench");
    let mut files = Vec::new();
    collect(&directory, &directory, &mut files)?;
    files.sort();
    let mut result = Map::new();
    for name in &files {
        let path = directory.join(name);
        let value = if baseline && name == "Cargo.toml" {
            digest_bytes(baseline_manifest(&fs::read_to_string(&path)?)?.as_bytes())
        } else {
            digest(&path)?
        };
        result.insert(name.clone(), json!(value));
    }
    if !result.contains_key("Cargo.toml") {
        return Err(refuse("Missing benchmark driver manifest"));
    }
    Ok(digest_bytes(&encoded(&Value::Object(result))))
}

fn collect(root: &Path, directory: &Path, files: &mut Vec<String>) -> Outcome<()> {
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        let kind = fs::symlink_metadata(&path)?.file_type();
        if kind.is_dir() {
            collect(root, &path, files)?;
        } else if kind.is_file() {
            files.push(
                path.strip_prefix(root)
                    .map_err(|_| refuse("driver path escaped"))?
                    .to_string_lossy()
                    .into_owned(),
            );
        } else {
            return Err(refuse("Linked or special benchmark driver path"));
        }
    }
    Ok(())
}

fn git(root: &Path, args: &[&str]) -> Outcome<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()?;
    if !output.status.success() {
        return Err(Failure::failed(format!("git {} failed", args.join(" "))));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn driver_blocks(lock: &str) -> Outcome<(String, Vec<String>, Vec<String>)> {
    let mut blocks = lock.split(SEPARATOR).map(str::to_owned);
    let head = blocks.next().unwrap_or_default();
    let (mut drivers, mut others) = (Vec::new(), Vec::new());
    for block in blocks {
        let name = parse(&format!("[[package]]\n{block}"))?["package"][0]["name"]
            .as_str()
            .map(str::to_owned);
        if name.as_deref() == Some(DRIVER) {
            drivers.push(block)
        } else {
            others.push(block)
        }
    }
    Ok((head, drivers, others))
}

/// Overlays the candidate's driver onto the pristine baseline worktree, changing nothing else.
pub fn prepare(source: &Path, baseline: &Path) -> Outcome<()> {
    if git(baseline, &["rev-parse", "HEAD"])?.trim() != BASELINE {
        return Err(refuse("Wrong benchmark baseline revision"));
    }
    if !git(
        baseline,
        &["status", "--porcelain", "--untracked-files=all"],
    )?
    .is_empty()
    {
        return Err(refuse(
            "Benchmark baseline worktree must be pristine before the driver overlay",
        ));
    }
    for root in [source, baseline] {
        if !fs::symlink_metadata(root.join("Cargo.lock"))?.is_file()
            || fs::symlink_metadata(root.join("crates"))?.is_symlink()
            || fs::symlink_metadata(root.join("crates/mount-bench"))
                .is_ok_and(|meta| !meta.is_dir())
        {
            return Err(refuse("Linked benchmark overlay path"));
        }
    }
    let source_digest = driver_digest(source, false)?;
    let variant = baseline_manifest(&fs::read_to_string(
        source.join("crates/mount-bench/Cargo.toml"),
    )?)?;
    let (_, drivers, _) = driver_blocks(&fs::read_to_string(source.join("Cargo.lock"))?)?;
    let [driver] = drivers.as_slice() else {
        return Err(refuse(
            "Current lockfile must contain exactly one benchmark driver package",
        ));
    };
    let locked = parse(&format!("[[package]]\n{driver}"))?["package"][0]["version"].clone();
    if parse(&variant)?["package"].get("version") != Some(&locked) {
        return Err(refuse(
            "Benchmark driver must use a standalone version matching its lock package",
        ));
    }
    let lock_path = baseline.join("Cargo.lock");
    let before = fs::read_to_string(&lock_path)?;
    let (head, old, retained) = driver_blocks(&before)?;
    if old.len() > 1 {
        return Err(refuse("Baseline has duplicate benchmark driver packages"));
    }
    let updated = [vec![head], retained, vec![format!("{}\n", driver.trim())]]
        .concat()
        .join(SEPARATOR);
    let without_driver = |text: &str| -> Outcome<toml::Value> {
        let mut value = parse(text)?;
        if let Some(packages) = value.get_mut("package").and_then(toml::Value::as_array_mut) {
            packages.retain(|package| package["name"].as_str() != Some(DRIVER));
        }
        Ok(value)
    };
    if without_driver(&updated)? != without_driver(&before)? {
        return Err(refuse("Baseline engine dependency lock changed"));
    }
    let target = baseline.join("crates/mount-bench");
    if target.exists() {
        fs::remove_dir_all(&target)?;
    }
    copy_tree(&source.join("crates/mount-bench"), &target)?;
    if driver_digest(baseline, false)? != source_digest {
        return Err(refuse("Benchmark driver copy differs"));
    }
    fs::write(target.join("Cargo.toml"), &variant)?;
    if driver_digest(source, true)? != driver_digest(baseline, false)? {
        return Err(refuse(
            "Baseline driver differs outside the approved manifest variant",
        ));
    }
    fs::write(&lock_path, updated)?;
    git(
        baseline,
        &[
            "diff",
            "--exit-code",
            "--",
            ".",
            ":!Cargo.lock",
            ":!crates/mount-bench",
        ],
    )
    .map(|_| ())
}

fn copy_tree(source: &Path, destination: &Path) -> Outcome<()> {
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let path = entry.path();
        let target = destination.join(entry.file_name());
        if fs::symlink_metadata(&path)?.is_dir() {
            copy_tree(&path, &target)?
        } else {
            fs::copy(&path, &target).map(|_| ())?
        }
    }
    Ok(())
}
