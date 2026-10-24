use firemage_wire::{RawRequest, VmSpec};
use serde_json::{Value, json};

pub(crate) fn configuration() -> Value {
    json!({
        "amount_mib": 0,
        "deflate_on_oom": true,
        "stats_polling_interval_s": 0,
        "free_page_reporting": true,
        "free_page_hinting": false,
    })
}

pub(crate) fn ensure_configuration(actual: &Value, spec: &VmSpec) -> anyhow::Result<()> {
    if spec.memory_management.reclaim {
        anyhow::ensure!(
            actual == &configuration(),
            "snapshot balloon differs from managed memory reclaim configuration"
        );
    } else {
        anyhow::ensure!(
            actual.is_null(),
            "snapshot contains an unmanaged balloon device"
        );
    }
    Ok(())
}

pub(crate) fn ensure_raw_request(spec: &VmSpec, input: &RawRequest) -> anyhow::Result<()> {
    anyhow::ensure!(
        !spec.memory_management.reclaim
            || input.method == "GET"
            || !(input.path == "/balloon" || input.path.starts_with("/balloon/")),
        "memory reclaim uses a managed balloon; stop the VM and edit memory management to change it"
    );
    Ok(())
}

#[cfg(test)]
#[path = "tests/memory_reclaim_tests.rs"]
mod tests;
