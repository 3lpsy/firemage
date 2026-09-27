# CLI

The `firemage` command drives a server over its HTTP API; the same verbs run without a server under `firemage direct`, see [Direct mode](DIRECT.md).

## Conventions

- Every argument that names a resource accepts its id or the name people know it by: a VM name, a network name, a kernel name, an asset, policy, proxy or snapshot alias. An ambiguous name is an error.
- `--run` on run-scoped verbs takes a run id, a run number, `latest` or `first`.
- Create verbs take field flags or `--file DOC.toml`. `--replace` converges on an existing name or alias instead of failing, so a script can rerun; without it, an existing name is an error.
- Output is JSON on stdout, errors on stderr, exit 1 on failure. `vm wait --exit-code`, `vm start --wait --exit-code` and direct `vm start` exit with the guest's own exit code, see [Jobs](JOBS.md).
- Mutations that destroy data take `--yes`.

## Authentication

| Setting | Option | Environment |
| --- | --- | --- |
| Server URL (HTTPS off loopback) | `--url` | `FIREMAGE_URL` |
| Private CA for the server | `--ca-cert` | `FIREMAGE_CA_CERT` |
| Unix socket transport | `--client-socket` | `FIREMAGE_CLIENT_SOCKET` |
| Login name and password from stdin | `--username`, `--password-stdin` | `FIREMAGE_USERNAME`, `FIREMAGE_PASSWORD_STDIN` |
| OIDC device login | `--oidc` | `FIREMAGE_OIDC` |
| Session token | `--authtoken` | `FIREMAGE_AUTHTOKEN` |
| API token | `--apitoken` | `FIREMAGE_APITOKEN` |
| Credential file | `--auth-token-path` | `FIREMAGE_AUTH_TOKEN_PATH` |

`login` saves the `[client]` settings and a session file next to the configuration; sessions refresh themselves near expiry, `login --refresh` rotates one, `logout` revokes it. `authtoken` prints a session token without saving anything. For unattended use, create an API token and export it:

```sh
firemage apitoken create builder --expires-at 1893456000   # printed once
export FIREMAGE_URL=https://build.example.com FIREMAGE_APITOKEN=...
firemage whoami
```

A token acts as its user everywhere, including administrator verbs and minting further tokens, though never for longer than its own life. Setting a session token and an API token at once is an error.

## Groups

`user` (administrator): `bootstrap NAME` before first start, `list`, `get`, `create NAME [--admin] [--oidc-subject]`, `update ID --name ... [--admin] [--disabled] [--password] [--oidc-subject|--clear-oidc]`, `delete`.

`apitoken`: `list`, `create NAME --expires-at UNIX`, `delete ID`.

`config`: `show`, `validate FILE --revision N`, `update FILE --revision N`; the live part of the server configuration, see [Configuration](CONFIG.md).

`kernel`: `list`, `get NAME`, `upload FILE [--name] --alias A [--replace]`, `import NAME URL --alias A [--sha256] [--replace]`, `alias NAME A`, `delete NAME`. Kernels are immutable by name; `--replace` keeps an existing one and aligns its alias. See [Kernels](KERNELS.md).

`asset`: `list`, `get`, `upload FILE --alias A [--filename] [--replace]`, `import URL --alias A --filename F [--sha256]`, `replace ID FILE`, `alias ID A`, `download ID OUT`, `delete`. See [Assets](ASSETS.md).

`network`: `list`, `get`, `create --name N --subnet CIDR --gateway IP [--policy isolated|host-only|firemage-only|unrestricted] [--host-address IP] [--replace]`, `update NAME ...`, `delete`, `suggest NAME [--vm VM]`, `traffic NAME [--since MS] [--until MS]`, `clear-events --yes`. See [Networks](NETWORKS.md).

`upstream-proxy`: `list`, `get`, `create --alias A --endpoint URL [--proxy-username U --password-secret S] [--ca-secret S] [--replace]`, `update ID ... --revision N`, `delete`.

`egress`: `list`, `get`, `create --alias A [--upstream-proxy P] [--http-port 3128] --rule "..." --tunnel "..." [--replace]`, `update ID ... --revision N`, `delete`. A rule is `[deny] METHODS SCHEME://HOST[:PORT]/PATH [Header=bearer:SECRET] [ips=CIDR,...] [timeout=SECS]`, a tunnel `NAME:LISTEN_PORT:TARGET_HOST:TARGET_PORT`; the grammar and the semantics are in [Egress](EGRESS.md).

`secret`: `list`, `set NAME [--stdin|--env VAR]`, `delete NAME`. A write-only vault; values never come back out, see [Egress](EGRESS.md) for how they are injected.

`snapshot`: `list`, `get`, `upload FILE --alias A [--trusted]`, `download ID OUT`, `trust ID`, `delete ID`. See [Snapshots](SNAPSHOTS.md).

`activity`: recent management actions. `host`: host summary; `host ca [OUT]` downloads the egress interception CA.

`manifest`: `init [-f FILE]`, `add [-f FILE] kernel --name N --alias A (--path FILE | --download URL --sha256 H)`, `add asset --alias A (--path FILE | --download URL --sha256 H --filename F)`, `add network|upstream-proxy|egress FILE [--inline]`, `add secret NAME --env VAR`, `add vm FILE [--inline] [--output P] [--optional-output P] [overrides]`, `remove SECTION KEY`, `validate FILE` and `export -d DIR -o OUT` work offline; `apply MANIFEST [--no-run] [--from NAME] [--quiet] [--output-dir DIR] [--timeout SECS]` (administrator) uploads file-backed inputs, pushes secrets, posts the document and follows each VM, exiting with the guest's code and copying declared outputs. See [Manifests](MANIFESTS.md).

## VMs

`vm create` defines a VM from portable flags and imports it with names resolved from your catalog:

```sh
firemage vm create --name rust-build --kind job \
  --image docker.io/library/rust:1 --size-mib 8192 --vcpus 4 --memory 8192 \
  --kernel linux-6.1 --network build-net --address 10.77.1.2 --mac 02:fc:00:00:01:02 \
  --egress-policy registry-only --attach source:/opt/source.tar.gz --monitor metadata \
  --command '["/bin/sh", "/opt/build.sh"]' --userdata prepare.sh --replace
```

`--file SPEC.toml` instead takes a raw spec (`--input HOST:GUEST` adds inline boot files); `--start`, `--wait`, `--timeout` and `--exit-code` boot and follow it in one step. `vm import --file DOC [--name] [--replace]` and `vm export ID` move portable documents; `vm update ID SPEC.toml` replaces a stopped definition; `duplicate ID NAME` copies one.

| Verb | Purpose |
| --- | --- |
| `list`, `get`, `delete [--delete-snapshots]` | Inventory |
| `start ID [--monitor off|metadata|pcap] [--userdata FILE] [--command JSON] [--env K=V] [--secret-env K=SECRET] [--vcpus] [--memory] [--metadata FILE] [--wait [--timeout S] [--exit-code]]` | Boot; Jobs take per-run overrides |
| `stop`, `pause`, `resume`, `shutdown`, `refresh` | Lifecycle |
| `wait ID [--timeout S] [--exit-code]` | Block until stopped |
| `logs ID [--stream serial|firecracker] [--run] [--follow]` | Console and VMM logs |
| `launch-plan ID`, `prepare`, `launch`, `metadata FILE`, `api METHOD PATH [--file BODY.toml]` | Low-level control |
| `run list|get|delete` | Job run history, see [Jobs](JOBS.md) |
| `file ls|cp|download ... [--run]` | Read files from a stopped disk or a finished run |
| `attachment list|add ID ASSET /path|remove ID /path` | Files handed to the guest, see [Assets](ASSETS.md) |
| `egress assign ID POLICY|clear|status` | Policy binding and effective routes |
| `snapshot save ID ALIAS|restore ID SNAPSHOT|export|import` | Per-VM snapshots, see [Snapshots](SNAPSHOTS.md) |
| `network events|summary|export -o F|pcap -o F|clear --yes ... [--run]` | Recorded traffic, see [Monitoring](MONITORING.md) |

A finished build, for example, is read back with `vm file cp rust-build target/release/app ./app --run latest` and `vm logs rust-build --run latest`.

Persistent VMs, workloads, userdata and the web shell are described in [VMs](VMS.md), [Jobs](JOBS.md), [Userdata](USERDATA.md) and [Guest agent](GUEST_AGENT.md).
