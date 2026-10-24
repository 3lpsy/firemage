"""Garage source broker, guest startup barrier and bidirectional S3 synchronization."""
import contextlib
import json

from .harness import wait_for


def verify(harness, rootfs):
    garage = harness.garage
    vm = mount = provider = None
    try:
        garage.start()
        garage.request("PUT", "shared/input", b"initial\n")
        garage.request("PUT", "outside/sentinel", b"untouched\n")
        harness.request("PUT", "/v1/secrets/mount-garage-access", {"value": garage.access})
        harness.request("PUT", "/v1/secrets/mount-garage-secret", {"value": garage.secret})
        provider = harness.request("POST", "/v1/credential-providers", {
            "name": "mount-garage", "source": {"kind": "stored-aws",
                "access_key_secret": "mount-garage-access", "secret_key_secret": "mount-garage-secret"}})
        mount = harness.request("POST", "/v1/mounts", {
            "name": "garage-guest", "source": {"kind": "s3", "backend": "garage",
                "connection": {"route": {"mode": "direct"}},
                "endpoint": garage.endpoint, "region": "garage", "bucket": "files",
                "prefix": "shared", "credential_provider": provider["id"]},
            "limits": {"max_entries": 1000, "max_file_bytes": 1048576,
                       "max_total_bytes": 8388608}})
        public = json.dumps([provider, mount])
        assert garage.access not in public and garage.secret not in public, "credential values leaked into catalog"
        script = '''set -eu
[ "$(cat /workspace/input)" = initial ]
printf 'guest-created\\n' > /workspace/created
while :; do
    if ! cmp -s /workspace/input /workspace/reply; then
        cp /workspace/input /workspace/reply
    fi
    sleep 1
done
'''
        vm = harness.define("garage-mount", script, rootfs=rootfs, kind="persistent",
            boot_args="console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw",
            userdata='test "$(cat /workspace/input)" = initial\n',
            mounts=[{"mount_id": mount["id"], "guest_path": "/workspace", "startup": "blocking"}])
        assert harness.action(vm, "start", timeout=450)["state"] == "running"
        wait_for("Garage guest-created object", lambda: garage.request("GET", "shared/created") == b"guest-created\n")
        wait_for("Garage initial roundtrip", lambda: garage.request("GET", "shared/reply") == b"initial\n")
        garage.request("PUT", "shared/input", b"external-update\n")
        wait_for("Garage external edit reaches guest", lambda: garage.request("GET", "shared/reply") == b"external-update\n")
        assert garage.request("GET", "outside/sentinel") == b"untouched\n"
        harness.action(vm, "stop")
        wait_for("Garage idle worker cleanup", lambda: harness.request("GET", f"/v1/mounts/{mount['id']}/status") is None)
        harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": []})
        harness.request("DELETE", f"/v1/mounts/{mount['id']}")
        mount = None
        assert garage.request("GET", "shared/input") == b"external-update\n"
        assert garage.request("GET", "shared/created") == b"guest-created\n"
        assert garage.request("GET", "shared/reply") == b"external-update\n"
        assert garage.request("GET", "outside/sentinel") == b"untouched\n"
        print("PASS Garage mounts: secret-backed broker, startup barrier, guest writes, external edits, scoped access and source preservation", flush=True)
    finally:
        if vm:
            with contextlib.suppress(Exception):
                harness.action(vm, "stop")
                harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": []})
        if mount:
            with contextlib.suppress(Exception):
                harness.request("DELETE", f"/v1/mounts/{mount['id']}")
        if provider:
            with contextlib.suppress(Exception):
                harness.request("DELETE", f"/v1/credential-providers/{provider['id']}")
        for name in ("mount-garage-access", "mount-garage-secret"):
            with contextlib.suppress(Exception):
                harness.request("DELETE", "/v1/secrets/" + name)
        garage.close()
