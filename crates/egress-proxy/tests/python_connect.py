"""Run the actual guest proxy probe against a production EgressManager on loopback."""
import ast
import base64
import http.client
import json
from pathlib import Path
import ssl
import sys
from types import SimpleNamespace

fixture, proxy_port, ca, cases = sys.argv[1:]
proxy_port = int(proxy_port)
cases = json.loads(cases)


def context(**_kwargs):
    value = ssl.create_default_context(cafile=ca)
    value.verify_flags |= ssl.VERIFY_X509_STRICT
    return value


def connection(kind):
    def create(host, port, **kwargs):
        assert port == 3128
        return kind(host, proxy_port, source_address=("127.0.0.2", 0), **kwargs)
    return create


# Substitute only fixture paths/ports and guest source binding; execute its request construction unchanged.
tree = ast.parse(Path(fixture).read_text())
probe = next(node for node in tree.body if isinstance(node, ast.FunctionDef) and node.name == "proxy")
scope = {"base64": base64, "ssl": SimpleNamespace(create_default_context=context),
         "http": SimpleNamespace(client=SimpleNamespace(
             HTTPConnection=connection(http.client.HTTPConnection),
             HTTPSConnection=connection(http.client.HTTPSConnection)))}
exec(compile(ast.Module(body=[probe], type_ignores=[]), fixture, "exec"), scope)
for case in cases:
    action = {"gateway": "127.0.0.1", **case}
    result = scope["proxy"](action)
    assert result["status"] == 200 and base64.b64decode(result["data"]) == b"ipv6-origin-ok", (case, result)
    denied = scope["proxy"]({**action, "path": "/denied"})
    assert denied["status"] == 403, (case, denied)
    print(f"PASS guest proxy: {case}", flush=True)

target = next(case for case in cases if case["host"] == "::1" and case["tls"])
for headers in ({"Host": f"::1:{target['port']}"}, {"Host": f"127.0.0.1:{target['port']}"},
                {"Host": f"[::1]:{target['port']}", "host": f"[::1]:{target['port']}"}):
    channel = http.client.HTTPSConnection("127.0.0.1", proxy_port, timeout=5, context=context(),
                                          source_address=("127.0.0.2", 0))
    try:
        channel.set_tunnel(target["host"], target["port"], headers=headers)
        try:
            channel.request("GET", "/allowed")
        except OSError as error:
            assert "Tunnel connection failed: 403" in str(error), error
        else:
            raise AssertionError(f"malformed CONNECT Host accepted: {headers}")
    finally:
        channel.close()
print("PASS malformed, mismatched and duplicate CONNECT Host remain denied", flush=True)
