use super::*;
#[test]
fn cancelled_packets_allow_one_late_reply_and_reject_unsolicited_replay() {
    let packets = Arc::new(Mutex::new(PendingPackets::default()));
    let (send, _) = oneshot::channel();
    packets
        .lock()
        .unwrap()
        .pending
        .insert(1, (9, DatagramDirection::ToGuest, send));
    drop(PacketGuard {
        packet: 1,
        packets: packets.clone(),
    });
    assert!(packets.lock().unwrap().pending.is_empty());
    assert!(packets.lock().unwrap().take(1).unwrap().is_none());
    assert!(packets.lock().unwrap().take(1).is_err());
    assert!(packets.lock().unwrap().take(999).is_err());
}
