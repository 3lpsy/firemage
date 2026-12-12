//! Vault identity in direct mode: an SSH key sourced from a Vault KV v2 field over HTTPS is
//! imported by the confined credential worker, rotated explicitly, and kept when Vault refuses.

use super::run::ensure;
use crate::servers::{Origin, Reply, server_config};
use firemage_test_host::{process, session::Session, tls};
use serde_json::{Value, json};
use std::{
    net::Ipv4Addr,
    path::Path,
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};

const TOKEN: &str = "acceptance-bootstrap";

#[derive(Default)]
struct Kv {
    key: String,
    is_denied: bool,
    reads: usize,
}

pub fn vault_identity(session: &Session<'_>) -> anyhow::Result<()> {
    let root = session.directory.join("vault-direct");
    std::fs::create_dir(&root)?;
    let data = root.join("data");
    // Root runs this direct instance, so the worker drops to nobody, which has a passwd entry.
    let settings = [
        ("FIREMAGE_CREDENTIAL_WORKERS", "uid = 65534\ngid = 65534\n"),
        ("FIREMAGE_OUTBOUND_PRIVATE_HOSTS", "127.0.0.1"),
    ];
    let direct = |arguments: &[&str], input: Option<&[u8]>| {
        session.direct(&data, &settings, arguments, input)
    };
    let ok = |arguments: &[&str], input: Option<&[u8]>| -> anyhow::Result<Value> {
        let output = direct(arguments, input)?;
        process::ensure_success(&format!("firemage direct {}", arguments.join(" ")), &output)?;
        // Commands that print nothing yield Null; anything printed must be JSON.
        if output.stdout.iter().all(u8::is_ascii_whitespace) {
            return Ok(Value::Null);
        }
        Ok(serde_json::from_slice(&output.stdout)?)
    };
    ok(&["init"], None)?;
    for name in ["first", "second"] {
        let mut keygen = Command::new("ssh-keygen");
        keygen
            .args(["-q", "-t", "ed25519", "-N", "", "-f"])
            .arg(root.join(name));
        process::checked(&mut keygen, Duration::from_secs(30))?;
    }
    let state = Arc::new(Mutex::new(Kv {
        key: std::fs::read_to_string(root.join("first"))?,
        ..Kv::default()
    }));
    let served = state.clone();
    let certificate = tls::self_signed(&["127.0.0.1"])?;
    let vault = Origin::start(
        (Ipv4Addr::LOCALHOST, 0).into(),
        Some(server_config(&certificate, None)?),
        move |request| {
            if request.path != "/v1/secret/data/identity"
                || request.header("X-Vault-Token") != Some(TOKEN)
            {
                return Reply {
                    status: 400,
                    body: b"{\"errors\":[\"unexpected request\"]}".to_vec(),
                };
            }
            let Ok(mut kv) = served.lock() else {
                return Reply {
                    status: 500,
                    body: b"fixture state unavailable".to_vec(),
                };
            };
            kv.reads += 1;
            let (status, document) = if kv.is_denied {
                (403, json!({"errors": ["denied"]}))
            } else {
                (
                    200,
                    json!({"data": {"data": {"private": kv.key}, "metadata": {"version": 1}}}),
                )
            };
            Reply {
                status,
                body: document.to_string().into_bytes(),
            }
        },
    )?;
    let state = || {
        state
            .lock()
            .map_err(|_| anyhow::anyhow!("Vault fixture state is poisoned"))
    };
    ok(
        &["secret", "set", "bootstrap", "--stdin"],
        Some(TOKEN.as_bytes()),
    )?;
    ok(
        &["secret", "set", "vault-ca", "--stdin", "--no-newline-trim"],
        Some(certificate.certificate_pem.as_bytes()),
    )?;
    let provider = root.join("provider.toml");
    std::fs::write(
        &provider,
        format!(
            "name = \"vault\"\n[source]\nkind = \"vault-kv\"\naddress = \"https://127.0.0.1:{}\"\n\
         token_secret = \"bootstrap\"\nca_secret = \"vault-ca\"\ncache_ttl_seconds = 60\n\
         [source.connection.route]\nmode = \"direct\"\n",
            vault.port()
        ),
    )?;
    ok(
        &["credential-provider", "create", "--file", &path(&provider)],
        None,
    )?;
    let source = root.join("source.json");
    std::fs::write(&source, json!({"provider": "vault", "engine": "v2", "mount": "secret", "path": "identity", "field": "private"}).to_string())?;
    ok(&["secret", "source", "ssh-key", &path(&source)], None)?;
    ensure(state()?.reads == 0, || {
        "saving a Vault source contacted Vault".into()
    })?;
    let import = [
        "identity",
        "import",
        "--alias",
        "imported",
        "--purpose",
        "ssh_auth",
        "--secret",
        "ssh-key",
    ];
    let first = ok(&import, None)?;
    let reads = state()?.reads;
    ensure(reads == 1, || format!("import read Vault {reads} times"))?;
    let public = root.join("imported.pub");
    ok(
        &[
            "identity",
            "public",
            "imported",
            "--role",
            "public-key",
            "--output",
            &path(&public),
        ],
        None,
    )?;
    let fields = |file: &Path| {
        std::fs::read_to_string(file).map(|text| {
            text.split_whitespace()
                .take(2)
                .collect::<Vec<_>>()
                .join(" ")
        })
    };
    ensure(fields(&public)? == fields(&root.join("first.pub"))?, || {
        "the imported public key differs from Vault's".into()
    })?;
    state()?.key = std::fs::read_to_string(root.join("second"))?;
    ok(&["secret", "refresh", "ssh-key"], None)?;
    let fingerprint = |identity: &Value| -> anyhow::Result<String> {
        let value = identity["active"]["fingerprint"]
            .as_str()
            .map(str::to_owned);
        value.ok_or_else(|| anyhow::anyhow!("no active fingerprint in {identity}"))
    };
    ensure(
        fingerprint(&ok(&["identity", "get", "imported"], None)?)? == fingerprint(&first)?,
        || "a refresh rotated the identity".into(),
    )?;
    let rotate = [
        "identity",
        "rotate",
        "imported",
        "--alias",
        "imported",
        "--purpose",
        "ssh_auth",
        "--secret",
        "ssh-key",
    ];
    let rotated = ok(&rotate, None)?;
    let reads = state()?.reads;
    ensure(
        reads == 2
            && fingerprint(&rotated)? != fingerprint(&first)?
            && rotated["active"]["revision"] == 2,
        || format!("rotation: {rotated}, {reads} reads"),
    )?;
    state()?.is_denied = true;
    let refused = direct(&rotate, None)?;
    ensure(!refused.status.success(), || {
        "a denied Vault read rotated the identity".into()
    })?;
    let retained = ok(&["identity", "get", "imported"], None)?;
    let kv = state()?;
    let key = &kv.key;
    let reads = kv.reads;
    let leaked = String::from_utf8_lossy(&refused.stdout).contains(key.as_str())
        || String::from_utf8_lossy(&refused.stderr).contains(key.as_str());
    ensure(
        fingerprint(&retained)? == fingerprint(&rotated)?
            && retained["active"]["revision"] == 2
            && !leaked
            && reads == 3,
        || format!("after the denied rotation: {retained}, leaked {leaked}, {reads} reads"),
    )
}

fn path(path: &Path) -> String {
    path.display().to_string()
}
