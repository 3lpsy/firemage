//! VM definitions for the shared root filesystem, in the API's JSON shape.

use serde_json::{Value, json};
use std::path::Path;

/// `init=/init` selects the image's init contract instead of a managed one.
pub const BOOT_ARGS: &str = "console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw init=/init";

/// A guest that runs `script` from its seed disk (`/firemage/input/run.sh`) and writes
/// `/firemage/output/exit-code` when it returns.
pub fn definition(name: &str, script: &str, rootfs: &Path) -> Value {
    json!({
        "name": name,
        "kernel": {"kind": "kernel", "name": "kernel"},
        "rootfs": {"kind": "local", "path": rootfs},
        "boot_args": BOOT_ARGS,
        "memory_mib": 128,
        "files": [{"path": "run.sh", "content": script}],
    })
}

/// `base` with every top-level field of `extra` replacing its own.
pub fn merged(mut base: Value, extra: Value) -> Value {
    if let (Some(base), Value::Object(extra)) = (base.as_object_mut(), extra) {
        base.extend(extra);
    }
    base
}
