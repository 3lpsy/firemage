//! Case `ssh`: host-held Ed25519 SSH auth and Git signing credentials projected into a guest
//! over filtered Unix agent sockets with host-bound trust enforcement, private-key isolation,
//! live revocation closing open sessions and refusing new requests, and clean re-granting.

use super::run::{PROBE, ensure};
use base64::Engine;
use firemage_test_host::{guest, session::Session, wait};
use serde_json::{Value, json};
use signature::Signer;
use ssh_encoding::Encode;
use ssh_key::{Algorithm, PrivateKey, Signature};
use std::{net::Ipv4Addr, time::Duration};

const LONG: Duration = Duration::from_secs(120);
const SSH_PORT: u16 = 2222;

pub fn run(session: &mut Session<'_>) -> anyhow::Result<()> {
    let suffix = 160 + (std::process::id() % 20) as u8;
    let gateway = Ipv4Addr::new(198, 19, suffix, 1);
    let network = "ssh-acceptance";
    session.post(
        "/v1/networks",
        &json!({
            "name": network,
            "subnet": format!("198.19.{suffix}.0/24"),
            "gateway": gateway,
            "policy": {"mode": "firemage-only"},
        }),
    )?;
    session.track_network(network);
    let ssh_id = id(&session.cli_json(&[
        "identity",
        "import",
        "--alias",
        "acc-ssh",
        "--purpose",
        "ssh_auth",
        "--generate",
        "ed25519",
    ])?)?;
    let git_id = id(&session.cli_json(&[
        "identity",
        "import",
        "--alias",
        "acc-git",
        "--purpose",
        "git_signing",
        "--generate",
        "ed25519",
    ])?)?;
    let host_key = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519)?;
    let wrong_key = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519)?;
    let known_host = format!(
        "[127.0.0.1]:{SSH_PORT} {}\n",
        host_key.public_key().to_openssh()?
    );
    let trust_id = id(&session.post(
        "/v1/server-trust",
        &json!({
            "alias": "acc-ssh-host",
            "configuration": {
                "kind": "ssh",
                "host": "127.0.0.1",
                "port": SSH_PORT,
                "mode": "preapproved",
                "connection": {"route": {"mode": "direct"}},
            },
            "public_material_base64": base64::engine::general_purpose::STANDARD.encode(known_host),
        }),
    )?)?;
    let policy_id = id(&session.post(
        "/v1/egress/policies",
        &json!({
            "alias": "acc-ssh-tunnel",
            "policy": {
                "tunnels": [{
                    "name": "ssh",
                    "listen_port": 15022,
                    "target_host": "127.0.0.1",
                    "target_port": SSH_PORT,
                    "allowed_ips": ["127.0.0.1/32"],
                    "connection": {"route": {"mode": "direct"}},
                }],
            },
        }),
    )?)?;
    let session_id = [0x42u8; 32];
    let trust_spec = json!({
        "ssh_alias": "forge",
        "git_alias": "signing",
        "remote_user": "git",
        "denied_user": "root",
        "session_id_b64": encode_b64(&session_id),
        "host_key_b64": encode_b64(&host_key.public_key().to_bytes()?),
        "host_sig_b64": encode_b64(&sign_bytes(&host_key, &session_id)?),
        "wrong_host_key_b64": encode_b64(&wrong_key.public_key().to_bytes()?),
        "wrong_host_sig_b64": encode_b64(&sign_bytes(&wrong_key, &session_id)?),
    });
    let script = format!(
        "i=1\n\
         holder_started=0\n\
         while :; do\n\
             if {PROBE} ssh-agent check /run/firemage/credentials /firemage/input/trust.json >/dev/null 2>&1; then\n\
                 state=ok\n\
                 if [ \"$holder_started\" = 0 ]; then\n\
                     {PROBE} ssh-agent hold /run/firemage/credentials/forge/agent.sock &\n\
                     holder_started=1\n\
                 fi\n\
             else\n\
                 state=revoked\n\
             fi\n\
             echo \"SSH_PROBE:$state:$i\"\n\
             i=$((i + 1))\n\
             sleep 1\n\
         done\n"
    );
    let attachment = session.get(&format!("/v1/networks/{network}/suggestion"))?;
    let vm = session.define(&guest::merged(
        guest::definition("ssh-credentials", &script, &session.host.rootfs),
        json!({
            "kind": "persistent",
            "memory_mib": 256,
            "guest_agent": true,
            "network": attachment,
            "egress_policies": [policy_id],
            "files": [
                {"path": "run.sh", "content": script},
                {"path": "trust.json", "content": trust_spec.to_string()},
            ],
        }),
    ))?;
    let bindings = json!([
        {
            "identity_id": ssh_id,
            "alias": "forge",
            "purpose": "ssh_auth",
            "ssh": {
                "remote_users": ["git"],
                "trust_id": trust_id,
                "require_host_bound": true,
            },
        },
        {
            "identity_id": git_id,
            "alias": "signing",
            "purpose": "git_signing",
            "configure_git": true,
        },
    ]);
    grant(session, &vm, &bindings)?;
    session.action(&vm, "start")?;
    let mut seen = probe(session, &vm, "ok", 0)?;
    session.wait_console(&vm, "SSH_HOLD_OPEN", LONG)?;
    // Revoke live and verify both the already-open agent connection and new probes fail.
    grant(session, &vm, &json!([]))?;
    session.wait_console(&vm, "SSH_HOLD_CLOSED", LONG)?;
    seen = probe(session, &vm, "revoked", seen)?;
    seen = probe(session, &vm, "revoked", seen)?;
    // Re-grant and verify host-bound SSH auth and Git signing recover without restarting the VM.
    grant(session, &vm, &bindings)?;
    probe(session, &vm, "ok", seen)?;
    let events = session.get(&format!("/v1/identity-events/page?vm_id={vm}"))?;
    ensure(
        events["items"]
            .as_array()
            .is_some_and(|items| !items.is_empty()),
        || format!("expected credential activity events for {vm}: {events}"),
    )?;
    grant(session, &vm, &json!([]))
}

fn id(value: &Value) -> anyhow::Result<String> {
    value["id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| anyhow::anyhow!("no id in {value}"))
}

fn encode_b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn sign_bytes(key: &PrivateKey, message: &[u8]) -> anyhow::Result<Vec<u8>> {
    let signature: Signature = key.try_sign(message)?;
    let mut encoded = Vec::new();
    signature.encode(&mut encoded)?;
    Ok(encoded)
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
        wait::condition("SSH credential grants ready", LONG, || {
            let status = session.get(&format!("/v1/vms/{vm}/identities"))?;
            Ok(status["bindings"].as_array().is_some_and(|items| {
                items.len() == count && items.iter().all(|item| item["status"] == "ready")
            }))
        })?;
    }
    Ok(())
}

fn probe(session: &Session<'_>, vm: &str, state: &str, after: u64) -> anyhow::Result<u64> {
    let prefix = format!("SSH_PROBE:{state}:");
    wait::until(&format!("SSH probe reporting {state}"), LONG, || {
        Ok(session
            .console(vm)?
            .lines()
            .filter_map(|line| line.trim().strip_prefix(&prefix)?.parse::<u64>().ok())
            .filter(|index| *index > after)
            .max())
    })
}
