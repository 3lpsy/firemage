use crate::DatagramDirection;
use std::{
    collections::{HashMap, VecDeque},
    io,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::oneshot;
pub(crate) type DatagramReply = (u64, DatagramDirection, oneshot::Sender<io::Result<Vec<u8>>>);
#[derive(Default)]
pub(crate) struct PendingPackets {
    pub pending: HashMap<u64, DatagramReply>,
    expired: VecDeque<(u64, Instant)>,
}
impl PendingPackets {
    pub fn take(&mut self, id: u64) -> io::Result<Option<DatagramReply>> {
        if let Some(reply) = self.pending.remove(&id) {
            return Ok(Some(reply));
        }
        while self
            .expired
            .front()
            .is_some_and(|(_, at)| at.elapsed() > Duration::from_secs(10))
        {
            self.expired.pop_front();
        }
        if let Some(index) = self.expired.iter().position(|(packet, _)| *packet == id) {
            self.expired.remove(index);
            return Ok(None);
        }
        Err(io::Error::other("unsolicited service datagram response"))
    }
    pub fn clear(&mut self) {
        self.pending.clear();
        self.expired.clear();
    }
}
pub(crate) struct PacketGuard {
    pub packet: u64,
    pub packets: Arc<Mutex<PendingPackets>>,
}
impl Drop for PacketGuard {
    fn drop(&mut self) {
        let mut packets = self.packets.lock().unwrap();
        if packets.pending.remove(&self.packet).is_some() {
            if packets.expired.len() >= 256 {
                packets.expired.pop_front();
            }
            packets.expired.push_back((self.packet, Instant::now()));
        }
    }
}

#[cfg(test)]
mod tests {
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
}
