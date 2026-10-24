"""Verified legacy migration before and after the adoption tag is written."""
from pathlib import Path
import json
import subprocess

from .harness import wait_for
from .ipv6 import command
from .policy_routing import rows
from .security import socket_process


def record_firewall(harness, tap, tagged, stage):
    path = harness.results / "routing-transitions.json"
    report = json.loads(path.read_text()) if path.exists() else {}
    proof = {"tagged": tagged, "stage": stage, "tables": {}}
    for family, name in (("netdev", tap), ("inet", tap + "services"),
                         ("inet", tap + "icmp"), ("netdev", tap + "pending")):
        try:
            result = subprocess.run(["nft", "--stateless", "--numeric", "--numeric-priority",
                                     "list", "table", family, name],
                                    capture_output=True, text=True, timeout=30)
            proof["tables"][f"{family} {name}"] = {"exit": result.returncode,
                "stdout": result.stdout[:65536], "stderr": result.stderr[:4096],
                "truncated": len(result.stdout) > 65536 or len(result.stderr) > 4096}
        except (OSError, subprocess.SubprocessError) as error:
            proof["tables"][f"{family} {name}"] = {"error": str(error)[:4096]}
    report.setdefault("legacy_firewall", []).append(proof)
    path.write_text(json.dumps(report, indent=2))


def verify(guest, routing, probe):
    harness = guest.harness
    tap = "fm" + guest.vm.replace("-", "")[:10]
    socket = harness.data / "jailer" / "firecracker" / guest.vm / "root" / "api.sock"
    pid = socket_process(socket)
    token = guest.call({"kind": "identity"})["token"]
    for tagged in (False, True):
        record_firewall(harness, tap, tagged, "before-service-removal")
        for identifier in list(guest.maps):
            guest.remove(identifier)
        record_firewall(harness, tap, tagged, "after-service-removal")
        harness.stop_server()
        try:
            record_firewall(harness, tap, tagged, "after-server-stop")
            original = Path("/sys/class/net", tap, "ifalias").read_text().strip().split("|")
            assert original[0] == "fmtap1" and original[1] == guest.vm and original[5] == "a", original
            table_comment = "|".join(["fmvm1", *original[1:5]])
            script = []
            for family, name in (("netdev", tap), ("inet", tap + "services"), ("inet", tap + "icmp")):
                text = command("nft", "--stateless", "--numeric", "--numeric-priority", "list", "table", family, name).stdout
                assert f'comment "{table_comment}"' in text, text
                script.append(f"delete table {family} {name}\n")
                script.append(text if tagged else text.replace(f'comment "{table_comment}"', ""))
            script.append(f'add table netdev {tap}pending {{ comment "{table_comment}"; }}\n'
                          f'add chain netdev {tap}pending ingress {{ type filter hook ingress device "{tap}" priority -501; policy drop; }}\n')
            subprocess.run(["nft", "-f", "-"], input="".join(script), text=True,
                           capture_output=True, check=True, timeout=30)
            for family, key, gateway, prefix, scope, metric in (
                    ("-4", "address", guest.fixture.gateway4, 32, "link", 0),
                    ("-6", "address6", guest.fixture.gateway6, 128, "global", 1024)):
                address = guest.attachment.get(key)
                if not address:
                    continue
                command("ip", family, "route", "del", f"{address}/{prefix}", "table", original[3],
                        "proto", "242", "metric", str(metric), "scope", scope, "dev", tap, "src", gateway)
                command("ip", family, "route", "add", f"{address}/{prefix}", "table", "254",
                        "proto", "3", "metric", str(metric), "scope", scope, "dev", tap)
            original[5] = "l"
            command("ip", "link", "set", "dev", tap, "alias", "|".join(original) if tagged else "")
            record_firewall(harness, tap, tagged, "before-legacy-recovery")
        finally:
            harness.start_server()
        current = harness.state(guest.vm, "running", timeout=30)
        assert current.get("error") is None, current
        assert socket_process(socket) == pid, "legacy adoption replaced the VMM"
        guest.control = guest.add("tcp", 10080, "ipv6" if guest.attachment.get("address6") else "ipv4")
        wait_for("adopted legacy guest control", guest.ready)
        assert guest.call({"kind": "identity"})["token"] == token, "legacy adoption rebooted guest"
        routing.assert_guest(guest)
        probe(guest)
        for family, key in (("-4", "address"), ("-6", "address6")):
            if address := guest.attachment.get(key):
                assert not any(row.get("dst", "").split("/")[0] == address for row in rows(family, "route", "show", "table", "254")), "legacy guest route survived adoption"
    print("PASS legacy routing: real socket/NIC proof, gated pre-tag and interrupted tagged migration, preserved VMM/workload, exact old-route cleanup", flush=True)
