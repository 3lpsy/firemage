//! Case `credentials`: a Vault-sourced SSH identity in direct mode, then a host-held HTTPS client
//! identity granted to a guest: the egress proxy presents it to an mTLS origin only while the
//! grant exists, and the grant survives re-granting, a daemon restart and pause/resume.

use super::run::{PROBE, ensure};
use crate::servers::{Origin, Reply, server_config};
use base64::Engine;
use firemage_test_host::{session::Session, tls::Authority, wait};
use serde_json::{Value, json};
use std::{net::Ipv4Addr, os::unix::fs::PermissionsExt, time::Duration};

const LONG: Duration = Duration::from_secs(120);

pub fn run(session: &mut Session<'_>) -> anyhow::Result<()> {
    super::vault::vault_identity(session)?;
    let authority = Authority::new("acceptance credentials CA")?;
    let server = authority.issue(&["127.0.0.1"], false)?;
    let client = authority.issue(&["acceptance-client"], true)?;
    let tls = server_config(&server, Some(&authority.certificate_der()))?;
    let origin = Origin::start((Ipv4Addr::LOCALHOST, 0).into(), Some(tls), |_| Reply {
        status: 200,
        body: b"FIREMAGE_MTLS_OK\n".to_vec(),
    })?;
    let (key, certificate) = (
        session.directory.join("client.key"),
        session.directory.join("client.pem"),
    );
    std::fs::write(&key, &client.key_pem)?;
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600))?;
    std::fs::write(&certificate, &client.certificate_pem)?;
    let identity = session.cli_json(&[
        "identity",
        "import",
        "--alias",
        "acceptance-client",
        "--purpose",
        "https_client",
        "--file",
        &key.display().to_string(),
        "--certificate",
        &certificate.display().to_string(),
    ])?;
    let id = |value: &Value| {
        value["id"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| anyhow::anyhow!("no id in {value}"))
    };
    let identity = id(&identity)?;
    let trust = id(&session.post("/v1/server-trust", &json!({
        "alias": "acceptance-tls", "configuration": {"kind": "tls", "roots_mode": "provided_only"},
        "public_material_base64": base64::engine::general_purpose::STANDARD.encode(authority.certificate_pem()),
    }))?)?;
    let policy = id(&session.post("/v1/egress/policies", &json!({"alias": "acceptance-credentials", "policy": {
        "http": {"port": 3128, "rules": [{
            "scheme": "https", "host": "127.0.0.1", "port": origin.port(), "path_prefix": "/",
            "methods": ["GET"], "allowed_ips": ["127.0.0.1/32"], "connection": {"route": {"mode": "direct"}},
            "client_identity": {"identity_id": identity, "server_trust_id": trust},
        }]},
    }}))?)?;
    let suffix = 230 + (std::process::id() % 20) as u8;
    let gateway = Ipv4Addr::new(198, 19, suffix, 1);
    let network = "credentials-acceptance";
    session.post(
        "/v1/networks",
        &json!({"name": network, "subnet": format!("198.19.{suffix}.0/24"),
        "gateway": gateway, "policy": {"mode": "firemage-only"}}),
    )?;
    session.track_network(network);
    let attachment = session.get(&format!("/v1/networks/{network}/suggestion"))?;
    let script = format!(
        "i=1\nwhile :; do\n    if {PROBE} http GET https://127.0.0.1:{}/ --proxy http://{gateway}:3128 --insecure \
         --body FIREMAGE_MTLS_OK >/dev/null 2>&1; then state=ok; else state=refused; fi\n    \
         echo \"CREDENTIAL_PROBE:$state:$i\"\n    i=$((i + 1))\n    sleep 1\ndone\n",
        origin.port()
    );
    let vm = session.define(&firemage_test_host::guest::merged(
        firemage_test_host::guest::definition("credentials", &script, &session.host.rootfs),
        json!({"kind": "persistent", "memory_mib": 256, "guest_agent": true,
               "network": attachment, "egress_policies": [policy]}),
    ))?;
    let bindings = json!([{"identity_id": identity, "alias": "client", "purpose": "https_client"}]);
    grant(session, &vm, &bindings)?;
    session.action(&vm, "start")?;
    let mut seen = probe(session, &vm, "ok", 0)?;
    ensure(
        origin
            .requests()?
            .iter()
            .any(|request| request.client_certificates > 0),
        || "the mTLS origin saw no client certificate".into(),
    )?;
    grant(session, &vm, &json!([]))?;
    // Two refusals after revoking, so one failed request is not taken for the revocation.
    seen = probe(session, &vm, "refused", seen)?;
    seen = probe(session, &vm, "refused", seen)?;
    grant(session, &vm, &bindings)?;
    seen = probe(session, &vm, "ok", seen)?;
    session.restart_server()?;
    ready(session, &vm, 1)?;
    seen = probe(session, &vm, "ok", seen)?;
    session.action(&vm, "pause")?;
    session.action(&vm, "resume")?;
    ready(session, &vm, 1)?;
    probe(session, &vm, "ok", seen)?;
    grant(session, &vm, &json!([]))
}

fn grant(session: &Session<'_>, vm: &str, bindings: &Value) -> anyhow::Result<()> {
    let current = session.get(&format!("/v1/vms/{vm}/identities"))?;
    session.put(
        &format!("/v1/vms/{vm}/identities"),
        &json!({"revision": current["revision"], "bindings": bindings}),
    )?;
    if let Some(count) = bindings.as_array().map(Vec::len).filter(|count| *count > 0)
        && session.vm(vm)?["state"] == "running"
    {
        ready(session, vm, count)?;
    }
    Ok(())
}

fn ready(session: &Session<'_>, vm: &str, count: usize) -> anyhow::Result<()> {
    wait::condition("credential grants ready", LONG, || {
        let status = session.get(&format!("/v1/vms/{vm}/identities"))?;
        Ok(status["bindings"].as_array().is_some_and(|bindings| {
            bindings.len() == count && bindings.iter().all(|binding| binding["status"] == "ready")
        }))
    })
}

/// Waits for a probe line newer than `after` reporting `state`; returns its index.
fn probe(session: &Session<'_>, vm: &str, state: &str, after: u64) -> anyhow::Result<u64> {
    let prefix = format!("CREDENTIAL_PROBE:{state}:");
    wait::until(&format!("a guest probe reporting {state}"), LONG, || {
        Ok(session
            .console(vm)?
            .lines()
            .filter_map(|line| line.trim().strip_prefix(&prefix)?.parse::<u64>().ok())
            .filter(|index| *index > after)
            .max())
    })
}
