//! Guest-side OpenSSH agent checks for host-bound SSH auth, Git signing and live revoke.

use super::{
    dispatch::text,
    ssh_wire::{
        auth_payload, connect, exchange, read_byte, read_string, read_u32, session_bind,
        sign_request, sshsig_payload,
    },
};
use base64::Engine;
use signature::Verifier;
use ssh_encoding::Decode;
use ssh_key::{PublicKey, Signature};
use std::{io::Write, os::unix::net::UnixStream, path::Path, time::Duration};

pub fn run(arguments: &[String]) -> Result<String, String> {
    match arguments {
        [sub, dir, trust] if sub == "check" => check(Path::new(dir), Path::new(trust)),
        [sub, socket] if sub == "hold" => hold(Path::new(socket)),
        _ => Err("usage: fm-probe ssh-agent check DIR TRUST_JSON | hold SOCKET".into()),
    }
}

fn check(root: &Path, trust_file: &Path) -> Result<String, String> {
    ensure_no_private_keys(root)?;
    let spec: serde_json::Value =
        serde_json::from_slice(&std::fs::read(trust_file).map_err(text)?).map_err(text)?;
    let field = |name: &str| {
        spec[name]
            .as_str()
            .ok_or_else(|| format!("missing {name} in trust file"))
    };
    let decode = |name: &str| {
        base64::engine::general_purpose::STANDARD
            .decode(field(name)?)
            .map_err(text)
    };
    let (ssh_alias, git_alias) = (field("ssh_alias")?, field("git_alias")?);
    let (remote_user, denied_user) = (field("remote_user")?, field("denied_user")?);
    let (host_key, session_id, host_sig) = (
        decode("host_key_b64")?,
        decode("session_id_b64")?,
        decode("host_sig_b64")?,
    );
    let (wrong_key, wrong_sig) = (decode("wrong_host_key_b64")?, decode("wrong_host_sig_b64")?);
    for relative in [
        "config".to_owned(),
        format!("{ssh_alias}/config"),
        format!("{ssh_alias}/key.pub"),
        format!("{ssh_alias}/known_hosts"),
        format!("{git_alias}/gitconfig"),
        format!("{git_alias}/sign"),
        format!("{git_alias}/key.pub"),
    ] {
        if !root.join(&relative).is_file() {
            return Err(format!("missing projected credential file {relative}"));
        }
    }
    check_ssh_auth(
        &root.join(ssh_alias),
        remote_user,
        denied_user,
        &host_key,
        &session_id,
        &host_sig,
        &wrong_key,
        &wrong_sig,
    )?;
    check_git_signing(&root.join(git_alias))?;
    Ok("ssh auth + git signing verified".into())
}

// Holds an open agent connection until revocation closes or refuses it.
fn hold(socket: &Path) -> Result<String, String> {
    let mut stream = connect(socket)?;
    let reply = exchange(&mut stream, &[11])?;
    if reply.first() != Some(&12) {
        return Err(format!("initial list failed: {reply:?}"));
    }
    println!("SSH_HOLD_OPEN");
    let _ = std::io::stdout().flush();
    for _ in 0..480 {
        std::thread::sleep(Duration::from_millis(250));
        match exchange(&mut stream, &[11]) {
            Ok(reply) if reply.first() == Some(&12) => continue,
            _ => {
                println!("SSH_HOLD_CLOSED");
                let _ = std::io::stdout().flush();
                return Ok("agent connection closed on revocation".into());
            }
        }
    }
    Err("agent connection stayed open after timeout".into())
}

#[allow(clippy::too_many_arguments)]
fn check_ssh_auth(
    dir: &Path,
    remote_user: &str,
    denied_user: &str,
    host_key: &[u8],
    session_id: &[u8],
    host_sig: &[u8],
    wrong_key: &[u8],
    wrong_sig: &[u8],
) -> Result<(), String> {
    let public = read_public(&dir.join("key.pub"))?;
    let key_bytes = public.to_bytes().map_err(text)?;
    let socket = dir.join("agent.sock");
    let mut probe = connect(&socket)?;
    ensure_listed(&mut probe, &key_bytes)?;
    let unbound = auth_payload(session_id, remote_user, &key_bytes, None);
    if exchange(&mut probe, &sign_request(&key_bytes, &unbound))? != [5] {
        return Err("unbound ssh auth sign was not refused".into());
    }
    if exchange(&mut probe, &session_bind(wrong_key, session_id, wrong_sig))? != [5] {
        return Err("untrusted host session-bind was not refused".into());
    }
    let mut bound = connect(&socket)?;
    if exchange(&mut bound, &session_bind(host_key, session_id, host_sig))? != [6] {
        return Err("trusted host session-bind failed".into());
    }
    let denied = auth_payload(session_id, denied_user, &key_bytes, Some(host_key));
    if exchange(&mut bound, &sign_request(&key_bytes, &denied))? != [5] {
        return Err("disallowed remote user was not refused".into());
    }
    let allowed = auth_payload(session_id, remote_user, &key_bytes, Some(host_key));
    let response = exchange(&mut bound, &sign_request(&key_bytes, &allowed))?;
    verify_signature(&public, &allowed, &response)
}

fn check_git_signing(dir: &Path) -> Result<(), String> {
    let public = read_public(&dir.join("key.pub"))?;
    let key_bytes = public.to_bytes().map_err(text)?;
    let mut stream = connect(&dir.join("agent.sock"))?;
    ensure_listed(&mut stream, &key_bytes)?;
    let wrong_ns = sshsig_payload("file", &[7u8; 64]);
    if exchange(&mut stream, &sign_request(&key_bytes, &wrong_ns))? != [5] {
        return Err("non-git SSHSIG namespace was not refused".into());
    }
    let git_data = sshsig_payload("git", &[9u8; 64]);
    let response = exchange(&mut stream, &sign_request(&key_bytes, &git_data))?;
    verify_signature(&public, &git_data, &response)
}

fn ensure_no_private_keys(root: &Path) -> Result<(), String> {
    for entry in std::fs::read_dir(root).map_err(text)? {
        let path = entry.map_err(text)?.path();
        if path.is_dir() {
            ensure_no_private_keys(&path)?;
        } else if path.is_file() {
            let bytes = std::fs::read(&path).map_err(text)?;
            if String::from_utf8_lossy(&bytes).contains("PRIVATE KEY") {
                return Err(format!("private key leaked to {}", path.display()));
            }
        }
    }
    Ok(())
}

fn read_public(path: &Path) -> Result<PublicKey, String> {
    let line = std::fs::read_to_string(path).map_err(text)?;
    PublicKey::from_openssh(line.trim()).map_err(text)
}

fn ensure_listed(stream: &mut UnixStream, expected: &[u8]) -> Result<(), String> {
    let reply = exchange(stream, &[11])?;
    let mut cursor = reply.as_slice();
    if read_byte(&mut cursor)? != 12 || read_u32(&mut cursor)? != 1 {
        return Err(format!("unexpected agent identity list {reply:?}"));
    }
    if read_string(&mut cursor)? != expected {
        return Err("agent returned a different public key".into());
    }
    let _ = read_string(&mut cursor)?;
    Ok(())
}

fn verify_signature(public: &PublicKey, data: &[u8], response: &[u8]) -> Result<(), String> {
    let mut cursor = response;
    if read_byte(&mut cursor)? != 14 {
        return Err(format!("sign request refused: {response:?}"));
    }
    let mut blob = read_string(&mut cursor)?;
    let signature = Signature::decode(&mut blob).map_err(text)?;
    public.key_data().verify(data, &signature).map_err(text)
}
