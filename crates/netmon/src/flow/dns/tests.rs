use super::*;
use crate::packet::Proto;

fn key(remote: &str) -> FlowKey {
    FlowKey {
        proto: Proto::Udp,
        guest: "10.0.0.2".parse().unwrap(),
        guest_port: Some(40000),
        remote: remote.parse().unwrap(),
        remote_port: Some(53),
    }
}

fn message(id: u16, name: &str) -> DnsMessage {
    DnsMessage {
        id,
        is_response: false,
        qname: name.into(),
        qtype: 1,
        rcode: 0,
        answers: 1,
    }
}

#[test]
fn responses_match_the_resolver_and_question() {
    let mut pending = DnsPending::default();
    let mut rows = Vec::new();
    let first = key("192.0.2.1");
    let second = key("192.0.2.2");
    pending.query(
        first,
        &message(7, "first.example"),
        100,
        &mut rows,
        Verdict::Allowed,
    );
    pending.query(
        second,
        &message(7, "second.example"),
        110,
        &mut rows,
        Verdict::Allowed,
    );
    assert!(
        pending
            .response(&first, &message(7, "wrong.example"), 120, Verdict::Allowed)
            .is_none()
    );
    let response = pending
        .response(&first, &message(7, "FIRST.example"), 130, Verdict::Allowed)
        .unwrap();
    assert_eq!(response.host.as_deref(), Some("first.example"));
    assert_eq!(response.dst, Some(first.remote));
    assert_eq!(response.duration_ms, Some(30));
    let response = pending
        .response(
            &second,
            &message(7, "second.example"),
            140,
            Verdict::Allowed,
        )
        .unwrap();
    assert_eq!(response.host.as_deref(), Some("second.example"));
    assert_eq!(response.dst, Some(second.remote));
    assert!(pending.map.is_empty());
    assert!(pending.order.is_empty());
}

#[test]
fn retransmission_keeps_expiry_index_bounded_and_ordered() {
    let mut pending = DnsPending::default();
    let mut rows = Vec::new();
    let peer = key("192.0.2.1");
    pending.query(
        peer,
        &message(1, "retry.example"),
        0,
        &mut rows,
        Verdict::Allowed,
    );
    pending.query(
        peer,
        &message(2, "lost.example"),
        1,
        &mut rows,
        Verdict::Allowed,
    );
    for at in 2..10_000 {
        pending.query(
            peer,
            &message(1, "retry.example"),
            at,
            &mut rows,
            Verdict::Allowed,
        );
        assert_eq!(pending.order.len(), 2);
    }
    pending.expire(10_000, &mut rows, |_| Some(Verdict::Allowed));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].host.as_deref(), Some("lost.example"));
    assert_eq!(pending.order.len(), 1);
}

#[test]
fn capacity_eviction_retains_the_evicted_query_verdict() {
    let mut pending = DnsPending::default();
    let mut rows = Vec::new();
    let peer = key("192.0.2.1");
    pending.query(
        peer,
        &message(0, "denied.example"),
        0,
        &mut rows,
        Verdict::Denied,
    );
    for id in 1..=DNS_PENDING as u16 {
        pending.query(
            peer,
            &message(id, "allowed.example"),
            i64::from(id),
            &mut rows,
            Verdict::Allowed,
        );
    }
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].verdict, Verdict::Denied);
    assert_eq!(pending.map.len(), DNS_PENDING);
    assert_eq!(pending.order.len(), DNS_PENDING);
}
