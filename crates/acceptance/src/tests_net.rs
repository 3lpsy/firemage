use crate::servers::{Listener, UdpEcho};
use base64::Engine;
use serde_json::json;
use signature::Signer;
use ssh_encoding::Encode;
use ssh_key::{Algorithm, PrivateKey, Signature};
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream, UdpSocket},
    os::unix::net::{UnixListener, UnixStream},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

fn loopback() -> SocketAddr {
    (Ipv4Addr::LOCALHOST, 0).into()
}

fn probe(arguments: &[String]) -> bool {
    let argv = std::iter::once(crate::cases::PROBE.into())
        .chain(arguments.iter().map(Into::into))
        .collect();
    crate::dispatch(argv) == std::process::ExitCode::SUCCESS
}

fn strings(arguments: &[&str]) -> Vec<String> {
    arguments
        .iter()
        .map(|argument| (*argument).to_owned())
        .collect()
}

#[test]
fn udp_echo_server_echoes_and_counts_packets() {
    let echo = UdpEcho::start(loopback()).unwrap();
    let client = UdpSocket::bind(loopback()).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    client.send_to(b"hello-udp", echo.address).unwrap();
    let mut reply = [0u8; 64];
    let (len, _) = client.recv_from(&mut reply).unwrap();
    assert_eq!(&reply[..len], b"hello-udp");
    assert_eq!(echo.packets(), 1);
}

#[test]
fn socks5_tcp_and_udp_probes_verify_allow_and_deny() {
    let tcp_target = Listener::echo(loopback()).unwrap();
    let udp_target = UdpEcho::start(loopback()).unwrap();
    let denied_udp = UdpEcho::start(loopback()).unwrap();
    let allowed_tcp = tcp_target.address;
    let allowed_udp = udp_target.address;
    let proxy = Listener::spawn(loopback(), move |mut stream| {
        let mut greeting = [0u8; 3];
        if stream.read_exact(&mut greeting).is_err() || greeting != [5, 1, 0] {
            return;
        }
        let _ = stream.write_all(&[5, 0]);
        let mut header = [0u8; 4];
        if stream.read_exact(&mut header).is_err() || header[3] != 1 {
            return;
        }
        let mut addr = [0u8; 6];
        if stream.read_exact(&mut addr).is_err() {
            return;
        }
        let target = SocketAddr::from((
            Ipv4Addr::new(addr[0], addr[1], addr[2], addr[3]),
            u16::from_be_bytes([addr[4], addr[5]]),
        ));
        match header[1] {
            1 => {
                if target != allowed_tcp {
                    let _ = stream.write_all(&[5, 2, 0, 1, 0, 0, 0, 0, 0, 0]);
                    return;
                }
                let Ok(mut upstream) = TcpStream::connect(target) else {
                    return;
                };
                let _ = stream.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0]);
                let mut reader = stream.try_clone().unwrap();
                let mut up_writer = upstream.try_clone().unwrap();
                let copy = std::thread::spawn(move || {
                    let _ = std::io::copy(&mut reader, &mut up_writer);
                    let _ = up_writer.shutdown(std::net::Shutdown::Write);
                });
                let _ = std::io::copy(&mut upstream, &mut stream);
                let _ = copy.join();
            }
            3 => {
                let relay = UdpSocket::bind(loopback()).unwrap();
                let port = relay.local_addr().unwrap().port().to_be_bytes();
                let _ = stream.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, port[0], port[1]]);
                relay
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut buf = [0u8; 2048];
                if let Ok((len, peer)) = relay.recv_from(&mut buf)
                    && len > 10
                    && buf[3] == 1
                {
                    let dst = SocketAddr::from((
                        Ipv4Addr::new(buf[4], buf[5], buf[6], buf[7]),
                        u16::from_be_bytes([buf[8], buf[9]]),
                    ));
                    if dst == allowed_udp {
                        let out = UdpSocket::bind(loopback()).unwrap();
                        out.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                        let _ = out.send_to(&buf[10..len], dst);
                        let mut echoed = [0u8; 2048];
                        if let Ok((elen, _)) = out.recv_from(&mut echoed) {
                            let mut packet = buf[..10].to_vec();
                            packet.extend_from_slice(&echoed[..elen]);
                            let _ = relay.send_to(&packet, peer);
                        }
                    }
                }
            }
            _ => {}
        }
    })
    .unwrap();
    let proxy_addr = proxy.address.to_string();
    let closed = firemage_test_support::reserve_address(Ipv4Addr::LOCALHOST).to_string();
    assert!(probe(&strings(&[
        "socks5-tcp",
        &proxy_addr,
        &allowed_tcp.to_string()
    ])));
    assert!(probe(&strings(&[
        "socks5-tcp",
        &proxy_addr,
        &closed,
        "--denied"
    ])));
    assert!(!probe(&strings(&["socks5-tcp", &proxy_addr, &closed])));
    assert!(probe(&strings(&[
        "socks5-udp",
        &proxy_addr,
        &allowed_udp.to_string()
    ])));
    assert!(probe(&strings(&[
        "socks5-udp",
        &proxy_addr,
        &denied_udp.address.to_string(),
        "--denied"
    ])));
    assert_eq!(udp_target.packets(), 1);
    assert_eq!(denied_udp.packets(), 0);
}

#[test]
fn ssh_agent_probe_verifies_host_bound_auth_git_signing_and_leak_guard() {
    let temp = std::env::temp_dir().join(format!("fm-ssh-probe-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    let creds = temp.join("credentials");
    std::fs::create_dir_all(creds.join("forge")).unwrap();
    std::fs::create_dir_all(creds.join("signing")).unwrap();
    let ssh_key = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519).unwrap();
    let git_key = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519).unwrap();
    let host_key = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519).unwrap();
    let wrong_key = PrivateKey::random(&mut rand::rngs::OsRng, Algorithm::Ed25519).unwrap();
    std::fs::write(creds.join("config"), "Include forge/config\n").unwrap();
    std::fs::write(creds.join("forge/config"), "Host forge\n").unwrap();
    std::fs::write(
        creds.join("forge/key.pub"),
        ssh_key.public_key().to_openssh().unwrap(),
    )
    .unwrap();
    std::fs::write(
        creds.join("forge/known_hosts"),
        format!(
            "[127.0.0.1]:2222 {}\n",
            host_key.public_key().to_openssh().unwrap()
        ),
    )
    .unwrap();
    std::fs::write(creds.join("signing/gitconfig"), "[gpg]\nformat = ssh\n").unwrap();
    std::fs::write(creds.join("signing/sign"), "#!/bin/sh\n").unwrap();
    std::fs::write(
        creds.join("signing/key.pub"),
        git_key.public_key().to_openssh().unwrap(),
    )
    .unwrap();
    let session_id = [0x24u8; 32];
    let encode_b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    let sign_encoded = |key: &PrivateKey, data: &[u8]| {
        let sig: Signature = key.try_sign(data).unwrap();
        let mut out = Vec::new();
        sig.encode(&mut out).unwrap();
        out
    };
    let trust_path = temp.join("trust.json");
    std::fs::write(
        &trust_path,
        json!({
            "ssh_alias": "forge",
            "git_alias": "signing",
            "remote_user": "git",
            "denied_user": "root",
            "session_id_b64": encode_b64(&session_id),
            "host_key_b64": encode_b64(&host_key.public_key().to_bytes().unwrap()),
            "host_sig_b64": encode_b64(&sign_encoded(&host_key, &session_id)),
            "wrong_host_key_b64": encode_b64(&wrong_key.public_key().to_bytes().unwrap()),
            "wrong_host_sig_b64": encode_b64(&sign_encoded(&wrong_key, &session_id)),
        })
        .to_string(),
    )
    .unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let ssh_agent = spawn_mock_agent(
        &creds.join("forge/agent.sock"),
        ssh_key.clone(),
        Some(host_key.public_key().to_bytes().unwrap()),
        stop.clone(),
    );
    let git_agent = spawn_mock_agent(
        &creds.join("signing/agent.sock"),
        git_key.clone(),
        None,
        stop.clone(),
    );
    let args = strings(&[
        "ssh-agent",
        "check",
        &creds.display().to_string(),
        &trust_path.display().to_string(),
    ]);
    assert!(probe(&args));
    // A leaked private key header inside the credential directory must fail the probe.
    std::fs::write(
        creds.join("forge/leaked"),
        "-----BEGIN OPENSSH PRIVATE KEY-----\n",
    )
    .unwrap();
    assert!(!probe(&args));
    std::fs::remove_file(creds.join("forge/leaked")).unwrap();
    stop.store(true, Ordering::SeqCst);
    let _ = ssh_agent.join();
    let _ = git_agent.join();
    let _ = std::fs::remove_file(creds.join("forge/agent.sock"));
    assert!(!probe(&args));
    let _ = std::fs::remove_dir_all(&temp);
}

fn spawn_mock_agent(
    socket: &Path,
    key: PrivateKey,
    trusted_host: Option<Vec<u8>>,
    stop: Arc<AtomicBool>,
) -> std::thread::JoinHandle<()> {
    let listener = UnixListener::bind(socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    std::thread::spawn(move || {
        while !stop.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let key = key.clone();
                    let trusted_host = trusted_host.clone();
                    std::thread::spawn(move || serve_mock_agent(stream, key, trusted_host));
                }
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    })
}

fn serve_mock_agent(mut stream: UnixStream, key: PrivateKey, trusted_host: Option<Vec<u8>>) {
    let _ = stream.set_nonblocking(false);
    let key_bytes = key.public_key().to_bytes().unwrap();
    let mut bound = false;
    loop {
        let mut header = [0u8; 4];
        if stream.read_exact(&mut header).is_err() {
            return;
        }
        let len = u32::from_be_bytes(header) as usize;
        let mut msg = vec![0u8; len];
        if stream.read_exact(&mut msg).is_err() {
            return;
        }
        let reply = match msg[0] {
            11 => {
                let mut out = vec![12];
                out.extend_from_slice(&1u32.to_be_bytes());
                push_str(&mut out, &key_bytes);
                push_str(&mut out, b"mock");
                out
            }
            27 => {
                let mut cur = &msg[1..];
                let _ext = pop_str(&mut cur);
                let host = pop_str(&mut cur);
                if trusted_host.as_deref() == Some(host) {
                    bound = true;
                    vec![6]
                } else {
                    vec![5]
                }
            }
            13 => {
                let mut cur = &msg[1..];
                let _k = pop_str(&mut cur);
                let data = pop_str(&mut cur);
                let allow = match &trusted_host {
                    Some(_) => {
                        bound
                            && data
                                .windows(35)
                                .any(|w| w == b"publickey-hostbound-v00@openssh.com")
                            && data.windows(3).any(|w| w == b"git")
                    }
                    None => data.starts_with(b"SSHSIG\x00\x00\x00\x03git"),
                };
                if allow {
                    let sig: Signature = key.try_sign(data).unwrap();
                    let mut encoded = Vec::new();
                    sig.encode(&mut encoded).unwrap();
                    let mut out = vec![14];
                    push_str(&mut out, &encoded);
                    out
                } else {
                    vec![5]
                }
            }
            _ => vec![5],
        };
        let _ = stream.write_all(&(reply.len() as u32).to_be_bytes());
        let _ = stream.write_all(&reply);
    }
}

fn push_str(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(bytes);
}

fn pop_str<'a>(cur: &mut &'a [u8]) -> &'a [u8] {
    let len = u32::from_be_bytes([cur[0], cur[1], cur[2], cur[3]]) as usize;
    let (head, rest) = cur[4..].split_at(len);
    *cur = rest;
    head
}

#[test]
fn cases_and_execution_order_include_services_and_ssh() {
    assert!(crate::cases::CASES.contains(&"services"));
    assert!(crate::cases::CASES.contains(&"ssh"));
    let cases = strings(crate::cases::CASES);
    let ordered: Vec<&str> = crate::root::execution_order(&cases)
        .into_iter()
        .map(|index| cases[index].as_str())
        .collect();
    assert_eq!(
        ordered,
        [
            "network",
            "oci",
            "kernel-tests",
            "snapshots",
            "credentials",
            "mounts",
            "ssh",
            "services",
            "hardware",
            "shell",
            "lifecycle",
            "cli",
            "firecracker",
        ]
    );
}
