"""Guest-free acceptance for discovered host socket identities (usbmuxd without peer_uid)."""
import json
import os
from pathlib import Path
import tempfile

from .harness import wait_for
from .hardware_usbmux import Fixture as Usb


def verify(harness):
    previous = harness.env.get("FIREMAGE_HARDWARE")
    # Outside the jailer range and not the connector or worker uid, so discovery reaches the listener check.
    stranger = harness.uid_base + harness.uid_count
    with tempfile.TemporaryDirectory(prefix="fm-hw-identity-", dir="/var/lib") as temporary:
        directory = Path(temporary)
        directory.chmod(0o755)
        usb = Usb(directory, harness.uid_base)
        try:
            harness.stop_server()
            harness.env["FIREMAGE_HARDWARE"] = json.dumps({
                "uid": harness.uid_base, "gid": harness.uid_base, "usbmuxd": {"socket": str(usb.path)}})
            harness.start_server()
            host = _host(harness, "present", lambda host: host.get("peer_uid") == 0)
            assert host["peer_uid_source"] == "discovered" and "error" not in host, host

            # A root listener behind a socket another account owns must be refused with both uids.
            harness.stop_server()
            usb.close()
            usb = Usb(directory, harness.uid_base)
            os.chown(usb.path, stranger, -1)
            harness.start_server()
            expected = f"socket owner uid {stranger} differs from listener uid 0"
            host = _host(harness, "unavailable", lambda host: expected in host.get("error", ""))
            assert "peer_uid" not in host, host

            # Replacing the socket (new inode) is discovered again while the server runs.
            usb.close()
            usb = Usb(directory, harness.uid_base)
            host = _host(harness, "present", lambda host: host.get("peer_uid") == 0 and "error" not in host)
            assert host["socket"] == str(usb.path), host
        finally:
            harness.stop_server()
            if previous is None:
                harness.env.pop("FIREMAGE_HARDWARE", None)
            else:
                harness.env["FIREMAGE_HARDWARE"] = previous
            usb.close()
            harness.start_server()
    print("PASS Hardware socket identity: discovered peer, owner/listener mismatch, replaced socket", flush=True)


def _host(harness, state, accept):
    last = None

    def ready():
        nonlocal last
        capabilities = harness.request("GET", "/v1/hardware")["capabilities"]
        last = next(row for row in capabilities if row["method"] == "usbmuxd")
        return last.get("host") if last["state"] == state and accept(last.get("host") or {}) else None
    try:
        return wait_for(f"usbmuxd {state} with the expected host identity", ready, 30)
    except AssertionError as error:
        raise AssertionError(f"{error}; last usbmuxd capability: {json.dumps(last)}") from error
