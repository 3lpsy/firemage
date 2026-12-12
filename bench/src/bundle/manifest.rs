use crate::error::{Failure, Outcome};
use crate::jsonio::{digest, encoded, read_bounded};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

pub const SCHEMA: u64 = 1;
/// The fixed pre-optimization engine every candidate is paired against.
pub const BASELINE: &str = "fcfe0ea2e98a5ceb0c125c0c8eded1f57056ba1d";
/// Every bundle carries the harness and the three probes; the guests shard adds the host and guest helper.
pub const ENGINE_BINARIES: [&str; 4] = [
    "firemage-bench",
    "firemage-mount-bench",
    "firemage-mount-bench-baseline",
    "firemage-mount-bench-faults",
];
pub const GUEST_BINARIES: [&str; 2] = ["firemage", "firemage-guest"];

/// The bundle files a manifest names, in order.
pub fn inventory(manifest: &Value) -> Vec<String> {
    manifest["files"]
        .as_object()
        .map(|files| files.keys().cloned().collect())
        .unwrap_or_default()
}
const MAX_BINARY: u64 = 512 * 1024 * 1024;
const MAX_BUNDLE: u64 = 2 * 1024 * 1024 * 1024;
pub const RESOURCES: (u64, u64) = (4, 8192);

/// Describes a built bundle: the fixed baseline, the candidate source, resources and every file's bytes.
/// `toolchain` names the compiler and build image, so a report says what produced its binaries.
pub fn write_manifest(bundle: &Path, source: &str, toolchain: (&str, &str)) -> Outcome<Value> {
    let toolchain = json!({"rustc": toolchain.0, "image": toolchain.1});
    if !is_toolchain(&toolchain) {
        return Err(Failure::failed(
            "toolchain names must be 1 to 512 characters",
        ));
    }
    if source.len() != 40
        || !source
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return Err(Failure::failed(
            "source must be a full lowercase commit SHA",
        ));
    }
    let guests = GUEST_BINARIES
        .iter()
        .filter(|name| bundle.join(name).exists())
        .count();
    if guests == 1 {
        return Err(Failure::failed(
            "a guest bundle needs both the host and the guest helper",
        ));
    }
    let mut files = Map::new();
    for name in ENGINE_BINARIES.iter().chain(if guests == 2 {
        &GUEST_BINARIES[..]
    } else {
        &[]
    }) {
        let path = bundle.join(name);
        let metadata = fs::symlink_metadata(&path)?;
        if !metadata.is_file() {
            return Err(Failure::failed(format!(
                "bundle file is not a regular file: {name}"
            )));
        }
        files.insert(
            (*name).into(),
            json!({"size": metadata.len(), "sha256": digest(&path)?}),
        );
    }
    let manifest = json!({"schema": SCHEMA, "baseline": BASELINE, "source": source, "workload_profile": "full-v1",
        "generator": crate::corpus::GENERATOR, "resources": {"cpu_count": RESOURCES.0, "memory_mb": RESOURCES.1}, "toolchain": toolchain, "files": files});
    fs::write(
        bundle.join("benchmark.json"),
        [encoded(&manifest), b"\n".to_vec()].concat(),
    )?;
    Ok(manifest)
}

/// Verifies the manifest and every listed file: exact inventory, bounded sizes, digests and execute bits.
pub fn bundle_manifest(bundle: &Path) -> Outcome<Value> {
    let bundle = fs::canonicalize(bundle)?;
    let path = bundle.join("benchmark.json");
    if !fs::symlink_metadata(&path)?.is_file() {
        return Err(Failure::failed("invalid benchmark manifest"));
    }
    let manifest: Value = serde_json::from_slice(&read_bounded(&path, 256 * 1024)?)?;
    if manifest["schema"].as_u64() != Some(SCHEMA)
        || manifest["baseline"] != BASELINE
        || !is_toolchain(&manifest["toolchain"])
    {
        return Err(Failure::failed(
            "unsupported benchmark manifest schema or baseline",
        ));
    }
    let files = manifest["files"]
        .as_object()
        .ok_or_else(|| Failure::failed("benchmark manifest lacks files"))?;
    let engine: BTreeSet<&str> = ENGINE_BINARIES.into_iter().collect();
    let full: BTreeSet<&str> = ENGINE_BINARIES.into_iter().chain(GUEST_BINARIES).collect();
    let names: BTreeSet<&str> = files.keys().map(String::as_str).collect();
    if names != engine && names != full {
        return Err(Failure::failed(
            "benchmark inventory differs from the explicit file allowlist",
        ));
    }
    let mut total = 0u64;
    for (name, record) in files {
        let size = record["size"]
            .as_u64()
            .filter(|size| *size <= MAX_BINARY)
            .ok_or_else(|| {
                Failure::failed(format!("benchmark artifact exceeds its size bound: {name}"))
            })?;
        total += size;
        if total > MAX_BUNDLE {
            return Err(Failure::failed("benchmark bundle exceeds 2 GiB"));
        }
        let file = bundle.join(name);
        let metadata = fs::symlink_metadata(&file)?;
        if !metadata.is_file()
            || metadata.len() != size
            || record["sha256"].as_str() != Some(digest(&file)?.as_str())
        {
            return Err(Failure::failed(format!(
                "benchmark artifact checksum mismatch: {name}"
            )));
        }
        if metadata.permissions().mode() & 0o111 == 0 {
            return Err(Failure::failed(format!(
                "benchmark binary is not executable: {name}"
            )));
        }
    }
    Ok(manifest)
}

fn is_toolchain(value: &Value) -> bool {
    let bounded = |key: &str| {
        value[key]
            .as_str()
            .is_some_and(|text| (1..=512).contains(&text.chars().count()))
    };
    value
        .as_object()
        .is_some_and(|object| crate::jsonio::is_keyed_by(object, &["rustc", "image"]))
        && bounded("rustc")
        && bounded("image")
}
