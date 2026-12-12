//! Case `hardware`: upload and boot `firemage-hardware-kernel` with managed virtio-balloon
//! memory reclaim, verify VHCI and kernel build flags in the guest, verify raw balloon refusal,
//! and verify the hardware broker policy and capability API.

use super::run::ensure;
use firemage_test_host::{guest, host::IdRange, session::Session, wait};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

const LONG: Duration = Duration::from_secs(120);
const HW_KERNEL_NAME: &str = "firemage-hardware-kernel";
const HW_KERNEL_ALIAS: &str = "hardware";
const UNENROLLED_DEVICE: &str = "00000000-0000-4000-8000-000000000099";

const GUEST_SCRIPT: &str = r#"set -eux
UNAME=$(uname -r)
NPORTS=$(cat /sys/devices/platform/vhci_hcd.0/nports)
test -f /sys/devices/platform/vhci_hcd.0/status
test -f /sys/devices/platform/vhci_hcd.0/status.1
test -d /sys/devices/platform/vhci_hcd.1
test -f /sys/devices/platform/vhci_hcd.0/attach
test -f /sys/devices/platform/vhci_hcd.0/detach
CFG=$(zcat /proc/config.gz)
for flag in 'CONFIG_USBIP_VHCI_HCD=y' 'CONFIG_VIRTIO_BALLOON=y' 'CONFIG_PAGE_REPORTING=y' \
  'CONFIG_BT_HCIBTUSB=y' 'CONFIG_USB_STORAGE=y' '# CONFIG_USB_UAS is not set'; do
  printf '%s\n' "$CFG" | grep -qx "$flag"
done
BALLOON=$(ls /sys/bus/virtio/drivers/virtio_balloon | grep '^virtio' | head -n 1)
test -n "$BALLOON"
mkdir -p /tmp/reclaim
mount -t tmpfs -o size=64m tmpfs /tmp/reclaim
dd if=/dev/zero of=/tmp/reclaim/buf bs=1M count=32 2>/dev/null
rm -f /tmp/reclaim/buf
umount /tmp/reclaim
printf 'uname=%s\nvhci_nports=%s\nballoon_dev=%s\nreclaim_io=ok\n' "$UNAME" "$NPORTS" "$BALLOON" \
  > /firemage/output/hw-report.txt
sync
echo FIREMAGE_HW_KERNEL_OK
sleep 300
"#;

pub fn run(session: &mut Session<'_>, hardware_kernel: &Path) -> anyhow::Result<()> {
    let expected_size = std::fs::metadata(hardware_kernel)?.len();
    ensure(expected_size > 0, || "empty hardware kernel".into())?;
    upload_hardware_kernel(session, hardware_kernel, expected_size)?;
    verify_disabled_broker(session)?;

    let definition = guest::merged(
        guest::definition("hardware-guest", GUEST_SCRIPT, &session.host.rootfs),
        json!({
            "kind": "persistent",
            "memory_mib": 256,
            "guest_agent": true,
            "kernel": {"kind": "kernel", "name": HW_KERNEL_NAME},
            "memory_management": {"reclaim": true},
        }),
    );
    let vm = session.define(&definition)?;
    ensure(session.action(&vm, "start")?["state"] == "running", || {
        "hardware VM start".into()
    })?;
    session.wait_console(&vm, "FIREMAGE_HW_KERNEL_OK", LONG)?;

    verify_managed_balloon(session, &vm)?;
    verify_vm_hardware_policy(session, &vm)?;
    verify_raw_usb_capability_probe(session, &vm)?;

    ensure(session.action(&vm, "stop")?["state"] == "stopped", || {
        "hardware VM stop".into()
    })?;
    session.wait_state(&vm, "stopped", LONG)?;
    validate_hw_report(&String::from_utf8(session.output(&vm, "hw-report.txt")?)?)?;
    session.delete(&format!("/v1/vms/{vm}"))?;
    session.delete(&format!("/v1/kernels/{HW_KERNEL_NAME}"))?;
    let kernels = session.get("/v1/kernels")?;
    ensure(
        kernels
            .as_array()
            .is_some_and(|l| l.iter().all(|r| r["name"] != HW_KERNEL_NAME)),
        || format!("hardware kernel survived delete: {kernels}"),
    )
}

fn upload_hardware_kernel(session: &Session<'_>, path: &Path, size: u64) -> anyhow::Result<()> {
    let path = path.to_string_lossy();
    let up = session.cli_json(&[
        "kernel",
        "upload",
        &path,
        "--name",
        HW_KERNEL_NAME,
        "--alias",
        HW_KERNEL_ALIAS,
    ])?;
    ensure(
        up["name"] == HW_KERNEL_NAME && up["alias"] == HW_KERNEL_ALIAS && up["size_bytes"] == size,
        || format!("unexpected uploaded hardware kernel: {up}"),
    )?;
    let listed = session.get("/v1/kernels")?;
    ensure(
        listed
            .as_array()
            .is_some_and(|l| l.iter().any(|r| r["name"] == HW_KERNEL_NAME)),
        || format!("uploaded hardware kernel absent from catalog: {listed}"),
    )
}

fn verify_disabled_broker(session: &Session<'_>) -> anyhow::Result<()> {
    let inv = session.get("/v1/hardware")?;
    ensure(
        inv["devices"] == json!([]) && inv["observations"] == json!([]),
        || format!("unexpected default hardware inventory: {inv}"),
    )?;
    for method in ["raw-usb", "usbmuxd", "bluetooth"] {
        let disabled = inv["capabilities"]
            .as_array()
            .and_then(|caps| caps.iter().find(|r| r["method"] == method))
            .is_some_and(|r| r["state"] == "disabled");
        ensure(disabled, || format!("expected {method} disabled in {inv}"))?;
    }
    let cli = session.cli_json(&["hardware", "list"])?;
    ensure(
        cli["capabilities"].as_array().is_some_and(|c| c.len() == 3),
        || format!("CLI hardware list mismatch: {cli}"),
    )?;
    ensure(
        session.post("/v1/hardware/discovery", &json!({})).is_err(),
        || "Bluetooth discovery succeeded while disabled".into(),
    )
}

fn verify_managed_balloon(session: &Session<'_>, vm: &str) -> anyhow::Result<()> {
    let raw = session.post(
        &format!("/v1/vms/{vm}/firecracker"),
        &json!({"method": "GET", "path": "/balloon"}),
    )?;
    ensure(raw["status"] == 200, || format!("GET /balloon: {raw}"))?;
    validate_balloon_config(&raw["body"])?;
    let mutate = session.post(
        &format!("/v1/vms/{vm}/firecracker"),
        &json!({"method": "PATCH", "path": "/balloon", "body": {"amount_mib": 16}}),
    );
    ensure(mutate.is_err(), || "raw PATCH /balloon must fail".into())
}

fn verify_vm_hardware_policy(session: &Session<'_>, vm: &str) -> anyhow::Result<()> {
    let status = session.get(&format!("/v1/vms/{vm}/hardware"))?;
    ensure(
        status["desired"]["grants"] == json!([])
            && status["desired"]["recording"] == false
            && status["devices"] == json!([])
            && status["raw_usb"]["method"] == "raw-usb"
            && status["raw_usb"]["state"] == "disabled",
        || format!("unexpected default VM hardware status: {status}"),
    )?;
    let bogus = json!({
        "revision": status["revision"],
        "desired": {
            "grants": [{"id": UNENROLLED_DEVICE, "device": UNENROLLED_DEVICE, "access": "raw-usb"}],
            "recording": false,
        }
    });
    ensure(
        session
            .put(&format!("/v1/vms/{vm}/hardware"), &bogus)
            .is_err(),
        || "unenrolled device grant must be refused".into(),
    )?;
    let env_out = session.cli(&["vm", "hardware", "env", vm])?;
    firemage_test_host::process::ensure_success("firemage vm hardware env", &env_out)?;
    let env_text = String::from_utf8_lossy(&env_out.stdout);
    ensure(env_text.trim().is_empty(), || {
        format!("unexpected hardware env: {env_text}")
    })?;
    let cli_status = session.cli_json(&["hardware", "status", "--vm", vm])?;
    ensure(cli_status["vm_id"] == vm, || {
        format!("hardware status vm_id mismatch: {cli_status}")
    })
}

fn verify_raw_usb_capability_probe(session: &mut Session<'_>, vm: &str) -> anyhow::Result<()> {
    let uid = hardware_worker_uid(session.slot.ids);
    session.set_env(
        "FIREMAGE_HARDWARE",
        json!({"uid": uid, "gid": uid, "raw_usb": {"enabled": true}}).to_string(),
    );
    session.restart_server()?;
    session.wait_state(vm, "running", Duration::from_secs(30))?;
    if Path::new("/sys/bus/usb/devices").is_dir() && Path::new("/dev/bus/usb").is_dir() {
        wait::condition(
            "guest raw USB capability probe",
            Duration::from_secs(20),
            || Ok(session.get(&format!("/v1/vms/{vm}/hardware"))?["raw_usb"]["state"] == "present"),
        )
    } else {
        let status = session.get(&format!("/v1/vms/{vm}/hardware"))?;
        let ok = status["raw_usb"]["state"] == "unavailable"
            && status["raw_usb"]["reason"]
                .as_str()
                .is_some_and(|r| !r.is_empty());
        ensure(ok, || format!("expected unavailable raw USB: {status}"))
    }
}

/// Picks a non-root UID outside the session's reserved jailer/worker range for `FIREMAGE_HARDWARE`.
pub(crate) fn hardware_worker_uid(ids: IdRange) -> u32 {
    if (ids.base..ids.base.saturating_add(ids.count)).contains(&65534) {
        1
    } else {
        65534
    }
}

/// Verifies Firecracker's managed memory-reclaim balloon configuration matches Firemage's contract.
pub(crate) fn validate_balloon_config(body: &Value) -> anyhow::Result<()> {
    let ok = body["amount_mib"] == 0
        && body["deflate_on_oom"] == true
        && body["free_page_reporting"] == true
        && body["free_page_hinting"] == false
        && body["stats_polling_interval_s"] == 0;
    ensure(ok, || format!("unexpected managed balloon config: {body}"))
}

/// Verifies the guest-written hardware kernel and balloon report lines.
pub(crate) fn validate_hw_report(report: &str) -> anyhow::Result<()> {
    let field = |k: &str| {
        report
            .lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")).map(str::trim))
    };
    let uname = field("uname").unwrap_or_default();
    ensure(uname.ends_with("-firemage-hardware"), || {
        format!("bad uname={uname:?}")
    })?;
    let nports = field("vhci_nports").and_then(|v| v.parse::<u32>().ok());
    ensure(
        nports.is_some_and(|n| n >= 16 && n.is_multiple_of(2)),
        || format!("bad vhci_nports:\n{report}"),
    )?;
    let has_balloon = field("balloon_dev").is_some_and(|d| d.starts_with("virtio"));
    ensure(has_balloon, || format!("no balloon:\n{report}"))?;
    ensure(field("reclaim_io") == Some("ok"), || {
        format!("bad reclaim_io:\n{report}")
    })
}
