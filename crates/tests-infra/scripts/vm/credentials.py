"""Two real VMs use host-held SSH, Git and TLS keys through generated configuration."""
import base64
import contextlib
import json
from pathlib import Path
import shlex
import time

from .cli_shell import Shell, cli
from .credentials_fixture import Fixture, guest_tools
from .credentials_stop import verify as verify_stop
from .harness import wait_for


def encoded(path):
    return base64.b64encode(path.read_bytes()).decode()


def execute(harness, vm, command, success=True):
    code, output = Shell(harness, [vm, "--", "sh", "-c", command]).wait(timeout=45)
    assert (code == 0) == success, (code, output)
    return output


def grants(harness, vm, bindings):
    current = harness.request("GET", f"/v1/vms/{vm}/identities")
    return harness.request("PUT", f"/v1/vms/{vm}/identities", {
        "revision": current["revision"], "bindings": bindings})


def ready(harness, vm, count=3):
    def reached():
        status = harness.request("GET", f"/v1/vms/{vm}/identities")
        return status if len(status["bindings"]) == count and all(
            item["status"] == "ready" for item in status["bindings"]) else None
    return wait_for("managed credential grants ready", reached, 60)


def verify(harness):
    disk = guest_tools(harness)
    vms, identities, trusts, policy, proxy = [], [], [], None, None
    with Fixture(harness) as fixture:
        try:
            for alias, purpose, name in (("acceptance-login", "ssh_auth", "login"),
                                          ("acceptance-signing", "git_signing", "signing"),
                                          ("acceptance-client", "https_client", "client.key")):
                options = ["--alias", alias, "--purpose", purpose, "--file", str(fixture.path(name))]
                if purpose == "ssh_auth":
                    # Environment stores may flatten PEM bodies and retain extra final newlines.
                    lines = fixture.path(name).read_text().splitlines()
                    value = "\n".join((lines[0], "".join(lines[1:-1]), lines[-1])) + "\n\n"
                    harness.request("PUT", "/v1/secrets/acceptance-login", {"value": value})
                    options = ["--alias", alias, "--purpose", purpose, "--secret", "acceptance-login"]
                if purpose == "https_client":
                    options += ["--certificate", str(fixture.path("client.pem"))]
                try:
                    result = cli(harness, "identity", "import", *options)
                    assert result.returncode == 0, result.stderr
                    identities.append(json.loads(result.stdout))
                finally:
                    if purpose == "ssh_auth":
                        harness.request("DELETE", "/v1/secrets/acceptance-login")
            harness.request("PUT", "/v1/secrets/credentials-proxy-password", {"value": "proxy-test-password"})
            proxy = harness.request("POST", "/v1/egress/proxies", {
                "alias": "credentials-ssh-proxy", "proxy": {
                    "url": f"http://127.0.0.1:{fixture.proxy.server_address[1]}", "dns": "server",
                    "username": "proxy-user", "password": {"secret": "credentials-proxy-password"}}})
            connection = {"route": {"mode": "proxy", "proxy": proxy["id"]}, "dns": "server"}
            trusts.append(harness.request("POST", "/v1/server-trust", {
                "alias": "acceptance-ssh", "configuration": {"kind": "ssh", "host": "127.0.0.1",
                "port": fixture.ssh_port, "mode": "preapproved",
                "connection": connection},
                "public_material_base64": encoded(fixture.path("host.pub"))}))
            trusts.append(harness.request("POST", "/v1/server-trust", {
                "alias": "acceptance-tls", "configuration": {"kind": "tls", "roots_mode": "provided_only"},
                "public_material_base64": encoded(fixture.path("ca.pem"))}))
            tls_port = fixture.tls.server_address[1]
            definition = {"tunnels": [{"name": "credential-ssh", "listen_port": 2222,
                "target_host": "127.0.0.1", "target_port": fixture.ssh_port,
                "allowed_ips": ["127.0.0.1/32"], "connection": connection}],
                "http": {"port": 3128, "rules": [{"scheme": "https", "host": "127.0.0.1",
                "port": tls_port, "path_prefix": "/", "methods": ["GET"],
                "allowed_ips": ["127.0.0.1/32"], "connection": {"route": {"mode": "direct"}},
                "client_identity": {"identity_id": identities[2]["id"], "server_trust_id": trusts[1]["id"]}}]}}
            policy = harness.request("POST", "/v1/egress/policies", {
                "alias": "acceptance-credentials", "policy": definition})
            network = harness.request("POST", "/v1/networks", {"name": "credentials-acceptance",
                "subnet": "198.19.71.0/24", "gateway": "198.19.71.1", "policy": {"mode": "firemage-only"}})
            harness.networks.append(network["name"])
            binding = [{"identity_id": identities[0]["id"], "alias": "login", "purpose": "ssh_auth",
                        "ssh": {"remote_users": [fixture.user], "trust_id": trusts[0]["id"], "require_host_bound": True}},
                       {"identity_id": identities[1]["id"], "alias": "signing", "purpose": "git_signing", "configure_git": True},
                       {"identity_id": identities[2]["id"], "alias": "client", "purpose": "https_client"}]
            for name in ("first", "second"):
                attachment = harness.request("GET", f"/v1/networks/{network['name']}/suggestion")
                vm = harness.define(f"credentials-{name}", "echo CREDENTIAL_VM_READY; while :; do sleep 30; done\n",
                    kind="persistent", memory_mib=256, guest_agent=True, web_terminal={},
                    rootfs={"kind": "local", "path": str(disk)}, network=attachment, egress_policies=[policy["id"]],
                    files=[{"path":"run.sh", "content":"echo CREDENTIAL_VM_READY; while :; do sleep 30; done\n"},
                           {"path":"credentials_guest.py", "content":Path(__file__).with_name("credentials_guest.py").read_text()}])
                vms.append(vm)
                grants(harness, vm, binding)
                harness.action(vm, "start")
                ready(harness, vm)
                wait_for("guest credential projection", lambda: Shell(harness, [vm, "--", "sh", "-c",
                    "test -S /run/firemage/credentials/login/agent.sock && test -n \"$GIT_CONFIG_GLOBAL\""]).wait()[0] == 0, 30)
            exercise(harness, fixture, vms, identities, binding, tls_port)
            events = harness.request("GET", f"/v1/identity-events/page?vm_id={vms[0]}&per_page=100")
            (harness.results / "credentials-events.json").write_text(json.dumps(events, indent=2))
        finally:
            for vm in vms:
                with contextlib.suppress(Exception):
                    grants(harness, vm, [])
                    harness.action(vm, "stop")
                    spec = harness.request("GET", f"/v1/vms/{vm}")["spec"]
                    spec.pop("egress_policies", None)
                    harness.request("PUT", f"/v1/vms/{vm}", spec)
            if policy:
                with contextlib.suppress(Exception):
                    harness.request("DELETE", f"/v1/egress/policies/{policy['id']}")
            for item, prefix in [(item, "identities") for item in identities] + [(item, "server-trust") for item in trusts]:
                with contextlib.suppress(Exception):
                    harness.request("DELETE", f"/v1/{prefix}/{item['id']}")
            if proxy:
                with contextlib.suppress(Exception):
                    harness.request("DELETE", f"/v1/egress/proxies/{proxy['id']}")
                    harness.request("DELETE", "/v1/secrets/credentials-proxy-password")
    print("PASS managed credentials: two actual VMs, generated SSH tunnel config, Git commit/tag verification, "
          "mTLS client certificate, per-VM revoke, daemon recovery and pause/resume", flush=True)


def guest_probe(action):
    return ("PYTHONHOME=/opt/service-python PYTHONDONTWRITEBYTECODE=1 "
            "PYTHONPATH=/opt/service-python/stdlib.zip:/opt/service-python/dynload "
            "/opt/service-python/loader --inhibit-cache --library-path /opt/service-python/lib "
            "/opt/service-python/python3 /firemage/input/credentials_guest.py " + action)


def exercise(harness, fixture, vms, identities, bindings, tls_port):
    checks = []
    for authenticate, expected in ((False, "ready"), (True, "authenticated")):
        started = time.monotonic()
        before = len(fixture.proxy.seen)
        arguments = ["--authenticate"] if authenticate else []
        response = cli(harness, "identity", "check", identities[0]["id"],
                       "--vm", vms[0], "--alias", "login", *arguments)
        assert response.returncode == 0, response.stderr
        result = json.loads(response.stdout)
        assert result["outcome"] == expected and result["host_bound_supported"] is True, result
        assert len(fixture.proxy.seen) > before, "SSH capability/authentication check bypassed its explicit proxy"
        elapsed = time.monotonic() - started
        checks.append({"authenticate": authenticate, "elapsed_seconds": elapsed, "result": result})
        print(f"PASS managed SSH CLI check: {expected}, host-bound support verified in {elapsed:.2f}s", flush=True)
    (harness.results / "credentials-checks.json").write_text(json.dumps(checks, indent=2))
    ssh = "ssh -F /run/firemage/credentials/config -o BatchMode=yes -o ConnectTimeout=8 login printf FIREMAGE_SSH_OK"
    tls = ("no_proxy='' NO_PROXY='' https_proxy=http://198.19.71.1:3128 "
           f"curl -kfSs --max-time 10 https://127.0.0.1:{tls_port}/")
    public_key = shlex.quote("fixture@example.test " + fixture.path("signing.pub").read_text().strip())
    git = ("set -eu; unset SSH_AUTH_SOCK; test -n \"$GIT_CONFIG_GLOBAL\"; "
           "mkdir -p /tmp/credential-git; cd /tmp/credential-git; git init -q; "
           "git config user.name Fixture; git config user.email fixture@example.test; "
           f"printf '%s\\n' {public_key} > /tmp/allowed-signers; "
           "git config gpg.ssh.allowedSignersFile /tmp/allowed-signers; "
           "git commit -q --allow-empty -m fixture; git tag -s -f acceptance -m fixture; "
           "git verify-commit HEAD; git verify-tag acceptance; echo FIREMAGE_GIT_OK")
    for vm in vms:
        before = len(fixture.proxy.seen)
        assert "FIREMAGE_SSH_OK" in execute(harness, vm, ssh)
        assert len(fixture.proxy.seen) > before, "guest SSH tunnel bypassed the trust's explicit proxy"
        assert "FIREMAGE_GIT_OK" in execute(harness, vm, git)
        assert "FIREMAGE_MTLS_OK" in execute(harness, vm, tls)
        assert "PUBLIC_FILES_ONLY" in execute(harness, vm, guest_probe("public"))
        assert "DIRECT_SSH_DENIED" in execute(harness, vm, guest_probe(f"direct 198.19.71.1 {fixture.ssh_port}"))
    assert len(fixture.tls.presented) >= 2
    first = next(row["id"] for row in ready(harness, vms[0])["bindings"] if row["alias"] == "login")
    foreign = next(row["id"] for row in ready(harness, vms[1])["bindings"] if row["alias"] == "login")
    assert "FOREIGN_BINDING_DENIED" in execute(harness, vms[0], guest_probe(f"foreign 198.19.71.1 {foreign}"))
    held = Shell(harness, [vms[0], "--", "sh", "-c", guest_probe(f"hold 198.19.71.1 {first}")])
    held.until("AGENT_CONNECTION_HELD", timeout=15)
    grants(harness, vms[0], [])
    code, output = held.wait(timeout=35)
    assert code == 0 and "REVOKED_CONNECTION_CLOSED" in output, (code, output)
    execute(harness, vms[0], ssh, success=False)
    execute(harness, vms[0], tls, success=False)
    assert "FIREMAGE_SSH_OK" in execute(harness, vms[1], ssh)
    assert "FIREMAGE_MTLS_OK" in execute(harness, vms[1], tls)
    grants(harness, vms[0], bindings)
    ready(harness, vms[0])
    harness.stop_server()
    harness.start_server()
    for vm in vms:
        ready(harness, vm)
        assert "FIREMAGE_SSH_OK" in execute(harness, vm, ssh)
        assert "FIREMAGE_MTLS_OK" in execute(harness, vm, tls)
    harness.action(vms[0], "pause")
    harness.action(vms[0], "resume")
    ready(harness, vms[0])
    assert "FIREMAGE_GIT_OK" in execute(harness, vms[0], git)
    verify_stop(harness, vms[0])
    harness.action(vms[0], "start")
    ready(harness, vms[0])
    assert "FIREMAGE_SSH_OK" in execute(harness, vms[0], ssh)
    verify_stop(harness, vms[0], pending_projection=True)
