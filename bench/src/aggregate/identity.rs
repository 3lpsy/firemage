use crate::error::{Failure, Outcome};
use serde_json::Value;

/// What every shard of one full matrix must share; each dispatch builds its own binaries.
const SHARED: [&str; 7] = [
    "schema",
    "source",
    "baseline",
    "workload_profile",
    "resources",
    "generator",
    "toolchain",
];

/// Refuses a shard manifest built from another commit, baseline, profile or toolchain.
pub fn ensure_same_build(reference: &Value, shard: &Value) -> Outcome<()> {
    let differs = SHARED
        .iter()
        .any(|key| reference[*key].is_null() || reference[*key] != shard[*key]);
    if differs || !shard["files"].is_object() {
        return Err(Failure::failed(
            "Shard manifest differs from the matrix's source, baseline, profile or toolchain",
        ));
    }
    Ok(())
}
