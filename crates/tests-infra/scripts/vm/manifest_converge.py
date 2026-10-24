"""Manifest apply converges a running jailed guest: unchanged, live, pending, then saved."""
import contextlib


def document(rootfs, cpu_percent=None, environment=None):
    vm = {
        "name": "manifest-converge", "kind": "persistent", "memory_mib": 128, "rootfs": rootfs,
        "boot_args": "console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw",
        "workload": {"command": ["/bin/sh", "-c", "sleep 3600"]},
    }
    if cpu_percent is not None:
        vm["security"] = {"cpu_percent": cpu_percent}
    if environment is not None:
        vm["environment"] = environment
    return {
        "version": 1, "secrets": ["oci-password", "oci-ca"],
        "kernels": [{"name": "kernel", "alias": "kernel"}],
        "vms": [{"config": {"version": 1, "kernel_alias": "kernel", "vm": vm}}],
    }


def apply(harness, doc):
    applied = harness.request("POST", "/v1/manifests/apply", {"document": doc, "start": []}, timeout=450)
    return applied["vms"][0]


def verify(harness, rootfs):
    created = apply(harness, document(rootfs))
    assert created["action"] == "created", created
    vm = created["id"]
    harness.vms.append(vm)
    try:
        assert harness.action(vm, "start", timeout=450)["state"] == "running"
        assert apply(harness, document(rootfs))["action"] == "unchanged"
        harness.action(vm, "pause")
        assert apply(harness, document(rootfs))["action"] == "unchanged"
        harness.action(vm, "resume")
        live = apply(harness, document(rootfs, cpu_percent=50))
        assert live["action"] == "updated" and live["fields"] == ["security.cpu_percent"], live
        assert live.get("live") is True, live
        before = harness.request("GET", f"/v1/vms/{vm}")["spec"]
        environment = {"CONVERGED": "after-restart"}
        pending = apply(harness, document(rootfs, cpu_percent=50, environment=environment))
        assert pending["action"] == "pending" and "environment" in pending["fields"], pending
        assert "Requires restart" in pending["reason"], pending
        current = harness.request("GET", f"/v1/vms/{vm}")
        assert current["spec"] == before and current["state"] == "running", current
        harness.action(vm, "stop")
        harness.state(vm, "stopped")
        saved = apply(harness, document(rootfs, cpu_percent=50, environment=environment))
        assert saved["action"] == "updated" and "live" not in saved, saved
        assert "CONVERGED" in harness.request("GET", f"/v1/vms/{vm}")["spec"]["environment"]
        print("PASS manifest apply on a running guest: unchanged while running and paused, live CPU "
              "limit, restart-only change pending without saving, applied after stop", flush=True)
    finally:
        with contextlib.suppress(Exception):
            harness.action(vm, "stop")
