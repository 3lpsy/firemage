"""WebSocket policy and monitored ws/wss exchanges in the foreground direct runtime."""
import json

from .egress import Fixture
from .egress_websocket import guest_script


def direct_websocket(harness, run):
    with Fixture(harness, "direct-websocket", prefix="fmw", low=180, span=20) as fx:
        run(harness, ["network", "create", "--name", fx.network,
                      "--subnet", f"198.19.{fx.suffix}.0/24", "--gateway", fx.gateway,
                      "--policy", "firemage-only"])
        for name, value in (("egress-api-key", "guest-proxy-test-secret"),
                            ("egress-proxy-password", "proxy-test-password")):
            run(harness, ["secret", "set", name, "--stdin"], input=value)
        run(harness, ["upstream-proxy", "create", "--alias", "websocket-exit",
                      "--endpoint", f"http://127.0.0.1:{fx.upstream.server_address[1]}",
                      "--proxy-username", "proxy-user", "--password-secret", "egress-proxy-password"])
        policy = ['alias = "websocket-policy"', '[policy.http]', 'port = 3128',
                  f'upstream_ca_pem = {json.dumps(fx.policy["http"]["upstream_ca_pem"])}']
        for enabled in (True, False):
            for scheme, port in (("http", fx.plain_port), ("https", fx.tls_port)):
                path = "/allowed/websocket" if enabled else "/allowed"
                policy.extend([
                    '[[policy.http.rules]]', f'host = "{fx.target}"', f'port = {port}',
                    f'scheme = "{scheme}"', 'methods = ["GET"]', f'path_prefix = "{path}"',
                    f'allowed_ips = ["{fx.target}/32"]',
                    'connection = { route = { mode = "proxy", proxy = "websocket-exit" }, dns = "server" }',
                    'headers = { Authorization = { secret = "egress-api-key", prefix = "Bearer " } }',
                ])
                if enabled:
                    policy.append('websocket = { idle_timeout_secs = 30 }')
        document = harness.directory / "direct-websocket-policy.toml"
        document.write_text("\n".join(policy) + "\n")
        run(harness, ["egress", "create", "--file", document])
        config = harness.directory / "direct-websocket-vm.toml"
        config.write_text('version = 1\nkernel_alias = "linux"\negress_policy_aliases = ["websocket-policy"]\n'
                         '[vm]\nname = "direct-websocket"\nkind = "job"\n'
                         'security = { mode = "jailed" }\nmemory_mib = 128\n'
                         'boot_args = "console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw init=/init"\n'
                         f'rootfs = {{ kind = "local", path = {json.dumps(str(harness.rootfs))} }}\n'
                         f'network = {{ network = "{fx.network}", address = "{fx.guest}", mac = "02:fc:00:00:00:25" }}\n'
                         f'files = [{{ path = "run.sh", content = {json.dumps(guest_script(fx))} }}]\n')
        vm = json.loads(run(harness, ["vm", "import", "--file", config]).stdout)["id"]
        run(harness, ["vm", "start", vm, "--monitor", "metadata",
                      "--output", "firemage/output/result"])
        result = harness.direct_dir / "outputs" / "direct-websocket" / "1" / "firemage/output/result"
        assert result.read_text() == "websocket-egress-ok\n"
        rows = json.loads(run(harness, ["vm", "network", "events", vm,
                                       "--kind", "http", "--protocol", "websocket"]).stdout)["events"]
        accepted = [row for row in rows if row.get("status") == 101]
        assert len(accepted) == 2 and all(row["detail"]["websocket"]["state"] == "closed" for row in accepted), rows
        assert all(row["bytes_in"] > 0 and row["bytes_out"] > 0 for row in accepted), rows
        assert len([row for row in rows if row["verdict"] == "denied"]) == 2, rows
        assert "guest-proxy-test-secret" not in json.dumps(rows)
        if harness.results.exists():
            (harness.results / "direct-websocket.json").write_text(json.dumps(rows, indent=2))
        print("PASS direct WebSocket egress: explicit policy, proxy-routed ws/wss and final metadata", flush=True)
