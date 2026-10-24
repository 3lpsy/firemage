"""Real IPv6 guest DNS, upstream selection, Unix relay and live proxy cancellation."""
import contextlib
import copy
import json
import os
from pathlib import Path
import socket
import tempfile

from .harness import wait_for
from .ipv6 import command
from .ipv6_clients import decoded
from .ipv6_proxy_hosts import Running, Unix, Upstream
from .ipv6_socks import Socks
from .network_monitor import await_rows


def assign(guest, identifier):
    guest.harness.request("PUT", f"/v1/vms/{guest.vm}/egress-policy", {"policy_id": identifier})


def update(guest, row, policy):
    return guest.harness.request("PUT", f"/v1/egress/policies/{row['id']}",
        {"revision": row["revision"], "alias": row["alias"], "policy": policy})


def create_proxy(guest, upstream, index):
    host, port = upstream.server_address[:2]
    authority = f"[{host}]:{port}" if ":" in host else f"{host}:{port}"
    proxy = {"url": f"{upstream.scheme}://{authority}", "username": "ipv6",
             "password": {"secret": "ipv6-proxy-password"}}
    if upstream.scheme == "https":
        proxy["ca_pem"] = guest.fixture.cert["ca"].read_text()
    return guest.harness.request("POST", "/v1/egress/proxies", {
        "alias": f"ipv6-upstream-{guest.vm[:8]}-{index}", "proxy": proxy})


def proxy_cases(guests):
    harness, fixture = guests[0].harness, guests[0].fixture
    harness.request("PUT", "/v1/secrets/ipv6-proxy-password", {"value": "proxy-secret"})
    previous = harness.env.get("FIREMAGE_UNIX_TUNNEL_GRANTS")
    with tempfile.TemporaryDirectory(prefix="fm-ipv6-unix-", dir="/run") as directory:
        os.chmod(directory, 0o755)
        path = Path(directory) / "relay.sock"
        owner = harness.request("GET", "/v1/me")["id"]
        harness.env["FIREMAGE_UNIX_TUNNEL_GRANTS"] = json.dumps([
            {"name": "ipv6-fixture-unix", "path": str(path), "owners": [owner], "uid": 65534, "gid": 65534, "peer_uid": 0}])
        with contextlib.ExitStack() as stack:
            unix = stack.enter_context(Running(Unix(path)))
            upstreams = [stack.enter_context(Running(Upstream(host, fixture, tls)))
                         for host in ("127.0.0.1", "::1") for tls in (False, True)]
            upstreams += [stack.enter_context(Running(Socks(host, fixture)))
                          for host in ("127.0.0.1", "::1")]
            try:
                harness.stop_server()
                harness.start_server()
                for guest in guests:
                    wait_for("IPv6 proxy fixture recovery", guest.ready)
                    exercise(guest, unix, upstreams)
            finally:
                if previous is None:
                    harness.env.pop("FIREMAGE_UNIX_TUNNEL_GRANTS", None)
                else:
                    harness.env["FIREMAGE_UNIX_TUNNEL_GRANTS"] = previous
                harness.stop_server()
                harness.start_server()
    print("PASS IPv6 egress: approved DNS candidates, crossed upstreams, Unix credentials, all-family live cancellation", flush=True)


def exercise(guest, unix, upstreams):
    fixture, harness = guest.fixture, guest.harness
    guest.policy({"mode": "firemage-only"})
    policy = fixture.policy()
    for rule in policy["http"]["rules"]:
        rule["websocket"] = {"idle_timeout_secs": 120}
    policy["tunnels"].append({"name": "host-unix", "listen_port": 19092, "target_unix": "ipv6-fixture-unix"})
    gateways = [fixture.gateway6] + ([fixture.gateway4] if guest.attachment.get("address") else [])
    row = harness.request("POST", "/v1/egress/policies", {"alias": f"ipv6-extended-{guest.vm[:8]}", "policy": policy})
    held, proxies = [], []
    try:
        assign(guest, row["id"])
        row = dns(guest, row, policy)
        for index, upstream in enumerate(upstreams):
            proxied = copy.deepcopy(policy)
            proxy = create_proxy(guest, upstream, index)
            proxies.append(proxy["id"])
            route = {"mode": "proxy", "proxy": proxy["id"]}
            for rule in proxied["http"]["rules"] + proxied["tunnels"][:2]:
                rule["connection"] = {"route": route, "dns": "server"}
            if upstream.scheme == "socks5":
                proxied["tunnels"].append({"name": "socks-literal", "listen_port": 19093,
                    "target_host": fixture.origin6, "target_port": fixture.echo_port, "connection": {"route": route, "dns": "server"}})
            row = update(guest, row, proxied)
            before = len(upstream.seen)
            for gateway in gateways:
                for host in (fixture.host4, fixture.host6):
                    for tls, port in ((False, fixture.port), (True, fixture.tls_port)):
                        result = guest.call({"kind": "proxy", "gateway": gateway, "host": host, "port": port, "tls": tls})
                        assert result.get("status") == 200 and decoded(result) == b"ipv6-origin-ok", (upstream.scheme, gateway, host, tls, result)
                for port in (19090, 19091) + ((19093,) if upstream.scheme == "socks5" else ()):
                    assert decoded(guest.call({"kind": "tcp", "host": gateway, "port": port})) == b"ipv6-probe"
            assert {(host, port) for host, port in upstream.seen[before:]} == upstream.targets, upstream.seen
        row = update(guest, row, policy)
        row = partial_bind(guest, row, policy)
        unix_before = unix.closed
        for gateway in gateways:
            for host in (fixture.host4, fixture.host6):
                for tls, port in ((False, fixture.port), (True, fixture.tls_port)):
                    name = f"held-{len(held)}"
                    result = guest.call({"kind": "stream-open", "name": name, "websocket": True,
                        "gateway": gateway, "host": host, "port": port, "tls": tls})
                    assert result["ok"], result
                    held.append(name)
            for port in (19090, 19091, 19092):
                name = f"held-{len(held)}"
                result = guest.call({"kind": "stream-open", "name": name, "host": gateway, "port": port})
                assert result["ok"], result
                held.append(name)
        live = await_rows(harness, guest.vm, "IPv6 open WebSockets", lambda event:
            (event.get("detail") or {}).get("websocket", {}).get("state") == "open", kind="http", protocol="websocket")
        expected_sources = {guest.attachment["address6"]} | ({guest.attachment["address"]} if guest.attachment.get("address") else set())
        wait_for("WebSocket source families", lambda: expected_sources <= {event["src"] for event in
            harness.request("GET", f"/v1/vms/{guest.vm}/network?kind=http&protocol=websocket")["events"]})
        row = update(guest, row, {"http": {"port": 3128, "rules": []}, "tunnels": []})
        for name in held:
            result = guest.call({"kind": "stream-eof", "name": name})
            assert result.get("closed"), (name, result)
        wait_for("Unix relay origin cancellation", lambda: unix.closed >= unix_before + len(gateways), timeout=10)
        await_rows(harness, guest.vm, "IPv6 cancelled WebSocket row", lambda event:
            (event.get("detail") or {}).get("websocket", {}).get("termination") == "cancelled", kind="http", protocol="websocket")
        result = guest.call({"kind": "proxy", "gateway": fixture.gateway6, "host": fixture.host6, "port": fixture.port})
        assert result.get("status") == 403, result
        row = update(guest, row, policy)
        revoked_grant(guest, row)
    finally:
        for name in held:
            with contextlib.suppress(Exception):
                guest.call({"kind": "stream-close", "name": name})
        assign(guest, None)
        harness.request("DELETE", f"/v1/egress/policies/{row['id']}")
        for identifier in reversed(proxies):
            harness.request("DELETE", f"/v1/egress/proxies/{identifier}")
        guest.policy({"mode": "isolated"})


def dns(guest, row, original):
    fixture = guest.fixture
    policy = copy.deepcopy(original)
    addresses = [f"{fixture.host4}/32", f"{fixture.host6}/128"]
    for name in fixture.dns.server.records:
        policy["http"]["rules"].append({"connection": {"route": {"mode": "direct"}}, "scheme": "http", "host": name, "port": fixture.port,
            "methods": ["GET"], "path_prefix": "/allowed", "allowed_ips": addresses,
            "headers": {"Authorization": {"secret": "ipv6-egress-key", "prefix": "Bearer "}}})
    row = update(guest, row, policy)
    for name in fixture.dns.server.records:
        if name == "fallback.test":
            _failed_first_answer(guest, name)
            continue
        result = guest.call({"kind": "proxy", "gateway": fixture.gateway6, "host": name, "port": fixture.port})
        assert result.get("status") == 200 and decoded(result) == b"ipv6-origin-ok", (name, result)
    assert {name for name, kind in fixture.dns.server.queries if kind in (1, 28)} >= set(fixture.dns.server.records)
    deny = copy.deepcopy(original)
    deny["http"]["rules"][0]["allowed_ips"] = ["::/0"]
    row = update(guest, row, deny)
    for host in (fixture.host4, f"::ffff:{fixture.host4}"):
        result = guest.call({"kind": "proxy", "gateway": fixture.gateway6, "host": host, "port": fixture.port})
        assert result["ok"] and result.get("status", 0) >= 400, (host, result)
    return update(guest, row, original)


def _failed_first_answer(guest, name):
    fixture = guest.fixture
    candidates = socket.getaddrinfo(name, fixture.port, type=socket.SOCK_STREAM)
    first = candidates[0][4][0]
    assert {item[4][0] for item in candidates} == {fixture.host4, fixture.host6}, candidates
    table = "fm6fallback" + guest.vm.replace("-", "")[:10]
    family = "ip6" if ":" in first else "ip"
    command("nft", "-f", "-", input=(f"add table inet {table}\n"
        f"add chain inet {table} output {{ type filter hook output priority 0; policy accept; }}\n"
        f"add rule inet {table} output {family} daddr {first} tcp dport {fixture.port} counter reject with tcp reset\n"))
    try:
        result = guest.call({"kind": "proxy", "gateway": fixture.gateway6, "host": name, "port": fixture.port})
        assert result.get("status") == 200 and decoded(result) == b"ipv6-origin-ok", result
        rules = json.loads(command("nft", "-j", "list", "table", "inet", table).stdout)["nftables"]
        rejected = sum(expr["counter"]["packets"] for row in rules
                       for expr in row.get("rule", {}).get("expr", []) if "counter" in expr)
        assert rejected > 0, "DNS fallback did not attempt the rejected first approved answer"
    finally:
        command("nft", "delete", "table", "inet", table)


def partial_bind(guest, row, original):
    if not guest.attachment.get("address"):
        return row
    with socket.socket(socket.AF_INET6, socket.SOCK_STREAM) as conflict:
        conflict.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 1)
        conflict.bind((guest.fixture.gateway6, 0))
        conflict.listen()
        port = conflict.getsockname()[1]
        policy = copy.deepcopy(original)
        policy["tunnels"].append({"connection": {"route": {"mode": "direct"}}, "name": "bind-conflict", "listen_port": port,
            "target_host": guest.fixture.host6, "target_port": guest.fixture.echo_port,
            "allowed_ips": [f"{guest.fixture.host6}/128"]})
        try:
            update(guest, row, policy)
        except AssertionError as error:
            assert "HTTP 400:" in str(error), error
        else:
            raise AssertionError("dual-stack egress update accepted an occupied IPv6 listener")
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as probe:
            probe.bind((guest.fixture.gateway4, port))
        assert guest.harness.request("GET", f"/v1/egress/policies/{row['id']}")["revision"] == row["revision"]
        for gateway in (guest.fixture.gateway4, guest.fixture.gateway6):
            assert decoded(guest.call({"kind": "tcp", "host": gateway, "port": 19091})) == b"ipv6-probe"
    return row


def revoked_grant(guest, row):
    harness = guest.harness
    grant = harness.env["FIREMAGE_UNIX_TUNNEL_GRANTS"]
    before = guest.call({"kind": "identity"})["token"]
    opened = guest.call({"kind": "stream-open", "name": "grant-revoke", "host": guest.fixture.gateway6, "port": 19092})
    assert opened["ok"], opened
    try:
        harness.env["FIREMAGE_UNIX_TUNNEL_GRANTS"] = "[]"
        harness.stop_server()
        harness.start_server()
        status = harness.request("GET", f"/v1/vms/{guest.vm}/egress")
        assert not status["active"], status
        assert any(tunnel.get("socket_status") == "unavailable" for tunnel in status["tunnels"]), status
        pending = harness.data / "egress-pending" / guest.vm
        assert pending.exists(), "revoked Unix grant did not quarantine IPv6 networking"
        with socket.socket(socket.AF_INET6, socket.SOCK_STREAM) as observer:
            observer.settimeout(1)
            try:
                observer.connect((guest.attachment["address6"], 10080))
            except OSError:
                pass
            else:
                raise AssertionError("quarantined IPv6 guest remained reachable")
    finally:
        harness.env["FIREMAGE_UNIX_TUNNEL_GRANTS"] = grant
        harness.stop_server()
        harness.start_server()
    assign(guest, row["id"])
    wait_for("authorized Unix IPv6 recovery", guest.ready)
    assert not pending.exists()
    assert guest.call({"kind": "identity"})["token"] == before, "Unix grant recovery rebooted guest"
    assert guest.call({"kind": "stream-eof", "name": "grant-revoke"}).get("closed")
    assert guest.call({"kind": "stream-close", "name": "grant-revoke"})["ok"]
    assert decoded(guest.call({"kind": "tcp", "host": guest.fixture.gateway6, "port": 19092})) == b"ipv6-probe"
