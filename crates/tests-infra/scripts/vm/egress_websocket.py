"""Real guest WebSocket upgrades through the HTTP proxy and intercepted TLS."""
import base64
import copy
import hashlib
import json
import struct
import time

from .harness import wait_for

PAYLOAD = b"firemage-websocket-ok"
KEY = "dGhlIHNhbXBsZSBub25jZQ=="


def origin(handler, authorized):
    """Accept one masked test frame, echo it, and keep the socket observable briefly."""
    if not authorized or not handler.path.startswith("/allowed/websocket"):
        handler.send_error(403)
        return
    accept = base64.b64encode(hashlib.sha1(
        (handler.headers["Sec-WebSocket-Key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()
    ).digest()).decode()
    handler.protocol_version = "HTTP/1.1"
    handler.send_response(101)
    handler.send_header("Upgrade", "websocket")
    handler.send_header("Connection", "Upgrade")
    handler.send_header("Sec-WebSocket-Accept", accept)
    handler.end_headers()
    handler.wfile.flush()
    handler.connection.settimeout(15)
    header = handler.rfile.read(2)
    assert header == bytes([0x82, 0x80 | len(PAYLOAD)]), header
    mask = handler.rfile.read(4)
    data = handler.rfile.read(len(PAYLOAD))
    assert len(mask) == 4 and len(data) == len(PAYLOAD)
    assert bytes(value ^ mask[index % 4] for index, value in enumerate(data)) == PAYLOAD
    handler.wfile.write(bytes([0x82, len(PAYLOAD)]) + PAYLOAD)
    handler.wfile.flush()
    time.sleep(8)
    try:
        handler.wfile.write(b"\x88\x02" + struct.pack("!H", 1000))
        handler.wfile.flush()
    except (BrokenPipeError, ConnectionResetError):
        pass
    handler.close_connection = True


def enabled_policy(fx):
    policy = copy.deepcopy(fx.policy)
    enabled = []
    for rule in policy["http"]["rules"]:
        rule = copy.deepcopy(rule)
        rule.update(path_prefix="/allowed/websocket", websocket={"idle_timeout_secs": 30})
        enabled.append(rule)
    policy["http"]["rules"] = enabled + policy["http"]["rules"]
    return policy


def guest_script(fx):
    mask = b"mask"
    frame = bytes([0x82, 0x80 | len(PAYLOAD)]) + mask + bytes(
        value ^ mask[index % 4] for index, value in enumerate(PAYLOAD))
    escaped = "".join(f"\\{value:03o}" for value in frame)
    commands = []
    for scheme, port in (("http", fx.plain_port), ("https", fx.tls_port)):
        target = f"{fx.target}:{port}"
        uri = f"http://{target}/allowed/websocket" if scheme == "http" else "/allowed/websocket"
        request = (f"GET {uri} HTTP/1.1\r\nHost: {target}\r\nConnection: Upgrade\r\n"
                   f"Upgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {KEY}\r\n"
                   "Authorization: guest-must-be-replaced\r\n\r\n")
        wire = "".join(f"\\{byte:03o}" for byte in request.encode()) + escaped
        client = (f"nc {fx.gateway} 3128" if scheme == "http" else
                  f"openssl s_client -quiet -no_ign_eof -proxy {fx.gateway}:3128 -connect {target} "
                  f"-verify_return_error -verify_ip {fx.target} -CAfile /firemage/input/firemage/ca.pem")
        # Binary frame prefixes are invalid UTF-8 for musl regex; match literal bytes.
        commands.append(f"""(
  {{ printf '{wire}'; sleep 12; }} | timeout 20 {client} > /firemage/output/ws-{scheme} 2>/firemage/output/ws-{scheme}-err || true
  grep -Fq '101 Switching Protocols' /firemage/output/ws-{scheme}
  grep -Fq 'firemage-websocket-ok' /firemage/output/ws-{scheme}
) & p_{scheme}=$!
[ "$(curl -sS --max-time 10 -o /dev/null -w '%{{http_code}}' \\
  -H 'Connection: Upgrade' -H 'Upgrade: websocket' -H 'Sec-WebSocket-Version: 13' \\
  -H 'Sec-WebSocket-Key: {KEY}' {scheme}://{target}/allowed)" = 403 ]
""")
    diagnostics = """set -eu
failed() {
    status=$?
    trap - EXIT
    if [ "$status" -ne 0 ]; then
        for file in /firemage/output/ws-*; do
            [ -f "$file" ] || continue
            printf '\n--- %s ---\n' "$file"
            cat "$file"
        done
    fi
    exit "$status"
}
trap failed EXIT
"""
    return diagnostics + "\n".join(commands) + """
wait "$p_http"
wait "$p_https"
printf 'websocket-egress-ok\\n' > /firemage/output/result
"""


def websocket_egress(harness, fx):
    attachment = harness.request("GET", f"/v1/networks/{fx.network}/suggestion")
    vm = harness.define("websocket-egress", guest_script(fx), kind="job",
                        network=attachment, egress=enabled_policy(fx),
                        monitoring={"network": True, "level": "metadata"})
    try:
        _exercise(harness, vm)
    except BaseException:
        _failure_evidence(harness, vm)
        raise


def _exercise(harness, vm):
    harness.action(vm, "start")
    path = f"/v1/vms/{vm}/network?kind=http&protocol=websocket"

    def opened():
        rows = harness.request("GET", path)["events"]
        live = [row for row in rows if (row.get("detail") or {}).get("websocket", {}).get("state") == "open"]
        return live if len(live) == 2 and all(row["bytes_in"] > 0 and row["bytes_out"] > 0 for row in live) else None

    live = wait_for("two active WebSocket monitoring rows", opened, timeout=45)
    harness.state(vm, "stopped", timeout=90)
    assert harness.output(vm, "exit-code") == b"0\n", harness.console(vm)
    assert harness.output(vm, "result") == b"websocket-egress-ok\n"
    identifiers = {row["id"] for row in live}
    rows = wait_for("completed WebSocket monitoring rows", lambda: finalized(harness, path, identifiers))
    accepted = [row for row in rows if row.get("status") == 101]
    assert len(accepted) == 2 and {row["id"] for row in accepted} == identifiers, rows
    assert len([row for row in rows if row["verdict"] == "denied"]) == 2, rows
    assert "guest-proxy-test-secret" not in json.dumps(rows), "injected credential reached monitoring"
    if harness.results.exists():
        (harness.results / "websocket-egress.json").write_text(json.dumps(rows, indent=2))
    harness.action(vm, "start")
    restarted = wait_for("restarted WebSocket connections", opened, timeout=45)
    harness.action(vm, "stop")
    harness.state(vm, "stopped")
    identifiers = {row["id"] for row in restarted}
    stopped = wait_for("cancelled WebSocket monitoring rows", lambda: finalized(harness, path, identifiers))
    cancelled = [row for row in stopped if row["id"] in identifiers]
    assert len(cancelled) == 2 and all(
        row["detail"]["websocket"]["termination"] == "cancelled" for row in cancelled), stopped
    assert {row["id"] for row in live}.isdisjoint(identifiers), "new run reused old sessions"
    print("PASS WebSocket egress: ws/wss, upstream auth, opt-in denial, live and final monitoring", flush=True)


def finalized(harness, path, identifiers):
    rows = harness.request("GET", path)["events"]
    selected = [row for row in rows if row["id"] in identifiers]
    return rows if len(selected) == len(identifiers) and all(
        (row.get("detail") or {}).get("websocket", {}).get("state") == "closed"
        for row in selected) else None


def _failure_evidence(harness, vm):
    evidence = {}
    for name, path in (("vm", f"/v1/vms/{vm}"), ("events", f"/v1/vms/{vm}/network?kind=http")):
        try:
            evidence[name] = harness.request("GET", path)
        except Exception as error:
            evidence[name] = str(error)
    try:
        evidence["console"] = harness.console(vm)
    except Exception as error:
        evidence["console"] = str(error)
    for name in ("exit-code", "ws-http", "ws-http-err", "ws-https", "ws-https-err"):
        try:
            evidence[name] = harness.output(vm, name).decode(errors="replace")
        except Exception as error:
            evidence[name] = str(error)
    (harness.results / "websocket-egress-failure.json").write_text(json.dumps(evidence, indent=2))
    print("WebSocket failure evidence: " + json.dumps(evidence), flush=True)
