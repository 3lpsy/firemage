use super::{Session, SessionConfig};
use crate::{Sink, nflog, packet::RawSocket, sink::Bounded, sockopt::is_permission};
use firemage_wire_network::{NetworkEvent, NetworkEventKind, Verdict};
use std::{net::Ipv4Addr, sync::Arc};

fn config(interface: &str) -> SessionConfig {
    SessionConfig {
        interface: interface.into(),
        guests: vec![Ipv4Addr::new(10, 0, 0, 2).into()],
        nflog_group: None,
        pcap: None,
        listeners: Vec::new(),
    }
}

#[test]
fn start_on_a_bogus_interface_fails() {
    if let Err(err) = RawSocket::probe() {
        if is_permission(&err) {
            eprintln!("skipped: requires CAP_NET_RAW");
            return;
        }
        panic!("probe: {err}");
    }
    let (tx, _rx) = tokio::sync::mpsc::channel(8);
    let err = Session::start(config("fmnope0"), Arc::new(Bounded::new(tx)))
        .err()
        .expect("no such interface");
    assert!(err.to_string().contains("fmnope0"), "{err:#}");
}

#[test]
fn invalid_interface_names_are_rejected_before_any_socket() {
    for name in ["", "a/b", "with space", "x".repeat(16).as_str()] {
        let err = RawSocket::open(name).err().expect(name);
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput, "{name:?}");
    }
}

#[test]
fn nflog_probe_round_trips_or_is_skipped() {
    match nflog::probe() {
        Ok(()) => {}
        Err(msg)
            if msg.contains("not permitted")
                || msg.contains("denied")
                || msg.contains("unavailable") =>
        {
            eprintln!("skipped: requires CAP_NET_RAW ({msg})");
        }
        Err(msg) => panic!("{msg}"),
    }
}

#[test]
fn bounded_sink_reports_full_and_closed_channels() {
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let sink = Bounded::new(tx);
    let event = crate::event::blank(NetworkEventKind::Marker, 0, Verdict::Unknown);
    assert!(sink.emit(event.clone()));
    assert!(!sink.emit(event.clone()), "full");
    let received: NetworkEvent = rx.try_recv().unwrap();
    assert_eq!((received.id, received.run), (0, None));
    drop(rx);
    assert!(!sink.emit(event), "closed");
}
