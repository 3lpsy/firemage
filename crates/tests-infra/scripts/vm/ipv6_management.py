"""Authenticated management, shell, files and remote mounts over IPv6 HTTPS."""
import contextlib
import json
import secrets
import subprocess
import urllib.error
import urllib.request

from .cli_shell import Shell, cli_env
from .guest_files import verify as guest_files
from .harness import wait_for
from .mount_remote import verify as remote_mount
from .websocket import WebSocket


WRITE_PAYLOAD = (
    "stty -echo && mkdir -p /firemage/output && "
    "printf '\\000IPv6\\377file\\n' > /firemage/output/payload.bin && sync && "
    "printf 'management-%s\\n' ready; printf 'management-%s\\n' done\n"
)


def response(harness, path, *, token=None, method="GET", body=None, headers=None, base=None):
    values = {"Content-Type": "application/json", **(headers or {})}
    if token is not None:
        values["Authorization"] = f"Bearer {token}"
    request = urllib.request.Request((base or harness.base) + path, method=method,
        data=None if body is None else json.dumps(body).encode(), headers=values)
    try:
        with harness.opener.open(request, timeout=15) as result:
            return result.status, result.headers, result.read()
    except urllib.error.HTTPError as error:
        return error.code, error.headers, error.read()


def authentication(harness, vm):
    assert response(harness, "/v1/me")[0] == 401
    assert response(harness, "/v1/me", token="invalid-ipv6-test-token")[0] == 401
    password = secrets.token_urlsafe(32)
    member = harness.request("POST", "/v1/users", {
        "username": "ipv6-member", "password": password, "admin": False})
    try:
        status, headers, body = response(harness, "/v1/browser/login", method="POST",
            body={"username": "ipv6-member", "password": password},
            headers={"Origin": harness.base})
        assert status == 200, (status, body)
        session = json.loads(body)
        assert session["user"]["id"] == member["id"]
        cookie = headers["Set-Cookie"]
        assert "Secure" in cookie and "HttpOnly" in cookie and "SameSite=Strict" in cookie, "unsafe IPv6 session cookie"
        browser = {"Cookie": cookie.split(";", 1)[0], "Origin": harness.base}
        assert response(harness, "/v1/me", headers=browser)[0] == 200
        assert response(harness, f"/v1/vms/{vm}", headers=browser)[0] == 404
        assert response(harness, f"/v1/vms/{vm}/shell/sessions", method="POST",
            headers=browser)[0] == 403, "browser mutation skipped CSRF"
        assert response(harness, "/v1/browser/logout", method="POST", body={},
            headers={**browser, "Origin": "https://untrusted.example.test",
                     "X-CSRF-Token": session["csrf_token"]})[0] == 403
        assert response(harness, "/v1/browser/logout", method="POST", body={},
            headers={**browser, "X-CSRF-Token": session["csrf_token"]})[0] == 200
    finally:
        harness.request("DELETE", f"/v1/users/{member['id']}")


def shell(harness, vm, report):
    def connect():
        with contextlib.suppress(AssertionError, OSError):
            return WebSocket(harness, vm)
        return None

    channel = wait_for("IPv6 browser shell", connect, timeout=30)
    try:
        channel.input(WRITE_PAYLOAD)
        report["browser_write"] = channel.until("management-done")
        assert "management-ready" in report["browser_write"], report["browser_write"]
        channel.send({"type": "resize", "rows": 37, "cols": 91})
        channel.input("stty size; printf 'resize-%s\\n' done\n")
        assert "37 91" in channel.until("resize-done")
    finally:
        channel.close()
    code, output = Shell(harness, [vm, "--", "sh", "-c", "printf 'CLI_IPV6_OK\\n'; exit 7"]).wait()
    assert code == 7 and "CLI_IPV6_OK" in output, (code, output)
    assert harness.request("GET", f"/v1/vms/{vm}")["state"] == "running"


def listeners(harness):
    try:
        result = response(harness, "/health", base=f"https://127.0.0.1:{harness.port}")
    except urllib.error.URLError:
        result = None
    assert result is None, "concrete IPv6 management listener also accepted IPv4"
    harness.stop_server()
    harness.listen = "::"
    try:
        harness.start_server()
        for host in ("[::1]", "127.0.0.1"):
            base = f"https://{host}:{harness.port}"
            status, _, body = response(harness, "/v1/me", token=harness.token, base=base)
            assert status == 200 and json.loads(body)["username"] == "operator", (status, body)
    finally:
        harness.stop_server()
        harness.listen = "::1"
        harness.start_server()


def verify(harness, fixture):
    assert harness.base.startswith("https://[::1]:"), harness.base
    report = {"transport": "IPv6 HTTPS", "complete": False}
    fixture.network("ipv6-management")
    attachment = harness.request("GET", "/v1/networks/ipv6-management/suggestion")
    script = "printf 'IPV6_MANAGEMENT_READY\\n'\nwhile :; do sleep 1; done\n"
    vm = harness.define("ipv6-management", script, kind="persistent", web_terminal={},
        mount_init="managed-v1", network=attachment)
    try:
        authentication(harness, vm)
        who = subprocess.run([harness.binary, "whoami"], env=cli_env(harness),
            check=True, capture_output=True, text=True, timeout=20)
        assert json.loads(who.stdout)["username"] == "operator"
        report["authentication"] = True
        harness.action(vm, "start")
        wait_for("IPv6 management workload", lambda: "IPV6_MANAGEMENT_READY" in harness.console(vm))
        shell(harness, vm, report)
        report["browser_and_cli_shell"] = True
        harness.action(vm, "stop")
        harness.state(vm, "stopped")
        payload = b"\x00IPv6\xfffile\n"
        guest_files(harness, vm, payload)
        assert harness.output(vm, "payload.bin") == payload
        report["binary_file_download"] = True
        listeners(harness)
        report["concrete_and_dual_listener"] = True
        remote_mount(harness, {"kind": "local", "path": str(harness.rootfs)},
            mount_init="managed-v1", network=harness.request("GET", "/v1/networks/ipv6-management/suggestion"),
            boot_args="console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw init=/init")
        report["remote_mount_reconnect"] = True
        report["complete"] = True
    finally:
        with contextlib.suppress(Exception):
            harness.action(vm, "stop")
        (harness.results / "ipv6-management.json").write_text(json.dumps(report, indent=2))
    print("PASS IPv6 management: HTTPS auth/CSRF, browser and CLI shells, binary download, "
          "dual listener and remote-mount reconnect", flush=True)
