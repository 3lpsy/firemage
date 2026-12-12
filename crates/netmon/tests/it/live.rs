//! Real-socket proof on a veth pair across two netns; needs root (CAP_NET_RAW + CAP_NET_ADMIN) and `ip`.
use firemage_netmon::{Bounded, Session, SessionConfig};
use firemage_wire_network::NetworkEventKind;
use std::{fs::File, net::UdpSocket, os::fd::AsRawFd, process::Command, sync::Arc, time::Duration};

const HOST_SIDE: &str = "fmlive0";
const GUEST_SIDE: &str = "fmlive1";

fn ip(args: &[&str]) {
    let status = Command::new("ip").args(args).status().expect("ip");
    assert!(status.success(), "ip {args:?}");
}

#[allow(unsafe_code)]
fn enter_netns(ns: &str) {
    let file = File::open(format!("/var/run/netns/{ns}")).expect("open netns");
    let rc = unsafe { libc::setns(file.as_raw_fd(), libc::CLONE_NEWNET) };
    assert_eq!(rc, 0, "setns({ns}): {}", std::io::Error::last_os_error());
}

struct Veth {
    ns: String,
}
impl Drop for Veth {
    fn drop(&mut self) {
        let _ = Command::new("ip").args(["link", "del", HOST_SIDE]).status();
        let _ = Command::new("ip").args(["netns", "del", &self.ns]).status();
    }
}

#[test]
#[ignore = "requires CAP_NET_RAW and a veth pair"]
fn veth_traffic_becomes_flow_rows() {
    let ns = format!("fmlive-{}", std::process::id());
    let _ = Command::new("ip").args(["link", "del", HOST_SIDE]).status();
    let _ = Command::new("ip").args(["netns", "del", &ns]).status();
    let _veth = Veth { ns: ns.clone() };

    ip(&["netns", "add", &ns]);
    ip(&[
        "link", "add", HOST_SIDE, "type", "veth", "peer", "name", GUEST_SIDE,
    ]);
    ip(&["link", "set", GUEST_SIDE, "netns", &ns]);
    ip(&["addr", "add", "10.99.0.1/24", "dev", HOST_SIDE]);
    ip(&["link", "set", HOST_SIDE, "up"]);
    ip(&[
        "netns",
        "exec",
        &ns,
        "ip",
        "addr",
        "add",
        "10.99.0.2/24",
        "dev",
        GUEST_SIDE,
    ]);
    ip(&["netns", "exec", &ns, "ip", "link", "set", GUEST_SIDE, "up"]);

    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    let session = Session::start(
        SessionConfig {
            interface: HOST_SIDE.into(),
            guests: vec!["10.99.0.2".parse().unwrap()],
            nflog_group: None,
            pcap: None,
            listeners: Vec::new(),
        },
        Arc::new(Bounded::new(tx)),
    )
    .expect("start");

    let host = UdpSocket::bind("10.99.0.1:5001").unwrap();
    host.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let guest_ns = ns.clone();
    let guest_thread = std::thread::spawn(move || {
        enter_netns(&guest_ns);
        let guest = UdpSocket::bind("10.99.0.2:5000").unwrap();
        guest
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        guest
            .send_to(b"hello from guest", "10.99.0.1:5001")
            .unwrap();
        let mut buf = [0u8; 64];
        let (n, _) = guest.recv_from(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"hi");
    });

    let mut buf = [0u8; 64];
    let (n, peer) = host.recv_from(&mut buf).unwrap();
    assert_eq!(&buf[..n], b"hello from guest");
    host.send_to(b"hi", peer).unwrap();
    guest_thread.join().unwrap();
    std::thread::sleep(Duration::from_millis(300));

    let stats = session.stop();
    assert!(stats.packets >= 2, "{stats:?}");
    assert!(stats.bytes_out > 0 && stats.bytes_in > 0, "{stats:?}");
    let mut flows = Vec::new();
    while let Ok(event) = rx.try_recv() {
        if event.kind == NetworkEventKind::Flow && event.dst_port == Some(5001) {
            flows.push(event);
        }
    }
    assert_eq!(flows.len(), 1, "one bucket for the exchange");
    assert_eq!(flows[0].src.unwrap().to_string(), "10.99.0.2");
    assert!(flows[0].bytes_out > flows[0].bytes_in);
}
