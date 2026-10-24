"""A live shared mount renews one binding without restarting either VM."""
import json
import secrets

from progress import case
from .harness import wait_for
from .ipv6_management import response


def owner_scoped(harness, vm, mount):
    username = "mount-diagnostics-" + secrets.token_hex(4)
    password = secrets.token_urlsafe(32)
    member = harness.request("POST", "/v1/users", {
        "username": username, "password": password, "admin": False})
    try:
        token = harness.request("POST", "/v1/auth/login", {
            "username": username, "password": password})["token"]
        harness.request("PUT", f"/v1/mounts/{mount}/grants", {
            "user_id": member["id"], "write": False})
        for suffix in (f"{mount}/diagnostics", "diagnostics"):
            code, _, body = response(harness, f"/v1/vms/{vm}/mounts/{suffix}", token=token)
            assert code == 404, ("mount grant exposed another owner's VM diagnostics", code, body)
    finally:
        harness.request("DELETE", f"/v1/mounts/{mount}/grants/{member['id']}")
        harness.request("DELETE", f"/v1/users/{member['id']}")


@case("Retry one shared mount binding")
def verify(harness, rootfs, create, owned, command, status, row, define, vms):
    source = owned(harness, "background-retry", {"input": b"before-retry\n"})
    mount = create("background-retry", {"kind": "local", "path": str(source)})
    target = define(harness, rootfs, "background-retry-target", mount)
    vms.append(target)
    peer = define(harness, rootfs, "background-retry-peer", mount)
    vms.append(peer)
    for vm in (target, peer):
        assert harness.action(vm, "start")["state"] == "running"
        wait_for("shared mount initially ready", lambda vm=vm:
                 row(status(harness, vm), mount)["initial"] == "complete")
    before = {vm: status(harness, vm) for vm in (target, peer)}
    generations = {vm: row(before[vm], mount)["binding_generation"] for vm in (target, peer)}
    retry_path = f"/v1/vms/{target}/mounts/{mount}/retry"
    request = {"run_token": before[target]["run_token"], "binding_generation": generations[target]}
    code, _, body = response(harness, retry_path, token=harness.token, method="POST", body=request)
    assert code == 202, (code, body)
    operation = json.loads(body)
    assert operation["binding_generation"] == generations[target] + 1, operation
    assert operation["run_token"] == before[target]["run_token"], operation

    def unchanged_peer():
        view = status(harness, peer)
        assert view["run_token"] == before[peer]["run_token"], view
        assert row(view, mount)["binding_generation"] == generations[peer], view
        return view

    code, output = command(harness, peer, "printf 'peer-after-retry\\n' > /workspace/reply", timeout=15)
    assert code == 0, (code, output)

    def recovered():
        unchanged_peer()
        view = status(harness, target)
        assert view["run_token"] == before[target]["run_token"], view
        attachment = row(view, mount)
        return (attachment["binding_generation"] == operation["binding_generation"]
                and attachment["initial"] == "complete" and attachment["error"] is None
                and (source / "reply").is_file()
                and (source / "reply").read_bytes() == b"peer-after-retry\n")

    wait_for("target binding renews and peer changes reach source", recovered, 120)
    for vm in (target, peer):
        def converged(vm=vm):
            unchanged_peer()
            code, output = command(harness, vm,
                'test "$(cat /workspace/input)" = before-retry && '
                'test "$(cat /workspace/reply)" = peer-after-retry', timeout=15)
            return code == 0
        wait_for("shared mount file convergence after retry", converged, 60)
    code, _, body = response(harness, retry_path, token=harness.token, method="POST", body=request)
    assert code == 409, ("stale generation was accepted", code, body)

    def diagnostic_ready():
        value = harness.request("GET", f"/v1/vms/{target}/mounts/{mount}/diagnostics")
        assert value["mount_id"] == mount, value
        return value if value["current"]["observed_at_ms"] and value["current"]["activity"] else None
    wait_for("owner can read measured mount diagnostics", diagnostic_ready, 30)
    owner_scoped(harness, target, mount)
    for vm in (target, peer):
        assert harness.request("GET", f"/v1/vms/{vm}")["state"] == "running"
        harness.action(vm, "stop")
