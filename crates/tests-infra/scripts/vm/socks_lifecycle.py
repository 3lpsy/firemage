"""SOCKS credential rotation, upstream loss, restart quarantine and managed restore."""
import contextlib
import subprocess

from .harness import wait_for
from .socks_upstream import close_controls


def lifecycle(harness, network, config, policy, rules, row, proxy, define):
    secret = network + "-password"
    harness.request("PUT", f"/v1/secrets/{secret}", {"value": "initial-fixture-password"})
    proxy.password = "initial-fixture-password"
    harness.request("PUT", f"/v1/egress/proxies/{row['id']}", {
        "alias": row["alias"], "revision": row["revision"], "proxy": {
            **row["proxy"], "username": "fixture", "password": {"secret": secret}}})
    harness.request("PUT", f"/v1/egress/policies/{policy['id']}", {
        "alias": policy["alias"], "revision": policy["revision"], "policy": {"socks": rules}})
    vm = define(harness, network + "-lifecycle", {**config, "lifecycle": True},
        network=harness.request("GET", f"/v1/networks/{network}/suggestion"),
        socks_listener={"port": 1080, "tcp": True, "udp": True}, egress_policies=[policy["id"]])
    snapshot = None
    try:
        harness.action(vm, "start")
        phase(harness, vm, "INITIAL")
        opened = proxy.opened
        proxy.password = "rotated-fixture-password"
        harness.request("PUT", f"/v1/secrets/{secret}", {"value": proxy.password})
        proxy.phase = "rotated"
        phase(harness, vm, "ROTATED")
        wait_for("old authenticated upstream child closed", lambda: proxy.opened > opened and proxy.closed >= opened)

        blocked_before = harness.console(vm).count("FIREMAGE_SOCKS_LIFECYCLE_BLOCKED")
        proxy.available = False
        close_controls(proxy)
        wait_for("guest observes upstream failure", lambda: harness.console(vm).count(
            "FIREMAGE_SOCKS_LIFECYCLE_BLOCKED") > blocked_before, timeout=30)
        wait_for("failed upstream controls close", lambda: proxy.opened == proxy.closed, timeout=20)
        proxy.available, proxy.phase = True, "recovered"
        phase(harness, vm, "RECOVERED")

        harness.stop_server()
        harness.start_server()
        hold = harness.request("GET", f"/v1/vms/{vm}/egress")["socks"]["udp_startup_hold_secs"]
        assert 0 < hold <= 120, f"daemon restart skipped UDP quarantine: {hold}"
        proxy.phase = "restarted"
        phase(harness, vm, "RESTARTED")
        assert "FIREMAGE_SOCKS_LIFECYCLE_CLOSED" in harness.console(vm)

        harness.action(vm, "pause")
        snapshot = harness.request("POST", f"/v1/vms/{vm}/snapshots", {"alias": "socks-lifecycle"})
        harness.action(vm, "stop")
        harness.request("POST", f"/v1/vms/{vm}/snapshots/restore", {"snapshot_id": snapshot["id"]})
        proxy.phase = "restored"
        harness.action(vm, "resume")
        phase(harness, vm, "RESTORED")
        status = harness.request("GET", f"/v1/vms/{vm}/egress")["socks"]
        assert status["active_associations"] == 1, status
        proxy.phase = "finish"
        harness.state(vm, "stopped", timeout=30)
        assert harness.output(vm, "exit-code") == b"0\n", harness.console(vm)
        assert harness.output(vm, "result") == b"socks-lifecycle-ok\n"
        wait_for("all lifecycle upstream controls closed", lambda: proxy.opened == proxy.closed, timeout=15)
        stopped = harness.request("GET", f"/v1/vms/{vm}/egress")["socks"]
        assert stopped["active_connections"] == stopped["active_associations"] == 0, stopped
        interface = "fm" + vm.replace("-", "")[:10]
        for command in (["ip", "link", "show", "dev", interface], ["nft", "list", "table", "netdev", interface]):
            result = subprocess.run(command, capture_output=True, text=True, timeout=5)
            assert result.returncode != 0, f"stopped SOCKS VM retained network grants: {result.stdout}"
        print("PASS SOCKS lifecycle: retained credential rotation, upstream failure/recovery, daemon startup quarantine, old-relay denial, managed snapshot restore, control/socket cleanup", flush=True)
    finally:
        proxy.available = True
        with contextlib.suppress(Exception):
            harness.action(vm, "stop")
        if snapshot:
            with contextlib.suppress(Exception):
                harness.request("DELETE", f"/v1/snapshots/{snapshot['id']}")


def phase(harness, vm, name):
    def reached():
        output = harness.console(vm)
        assert "Traceback" not in output, output
        return f"FIREMAGE_SOCKS_LIFECYCLE_{name}" in output
    wait_for(f"SOCKS lifecycle {name}", reached, timeout=210)
