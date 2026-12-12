use std::{sync::Arc, time::Duration};

use anyhow::{Result, ensure};
use firemage_usbip_protocol::{Action, DeviceSession};
use tokio::{net::UnixStream, time::Instant};

use super::{
    counters::CounterWriter,
    framing::{Reader, Writer},
    model::RawUsbWorkerStatus,
};
use crate::{
    channel::Channel,
    message::{Parent, Worker},
};

struct Confirmation {
    request: u64,
    sequence: u32,
    completion: Vec<u8>,
    deadline: Instant,
}

// Each direction keeps bounded partial frames across select cancellation; no read copies a following frame.
pub(super) async fn run(
    channel: &Arc<Channel>,
    kernel: UnixStream,
    guest: UnixStream,
    mut session: DeviceSession,
    status: &mut RawUsbWorkerStatus,
    counters: &CounterWriter,
) -> Result<()> {
    let (mut host_read, mut host_write) = kernel.into_split();
    let (mut guest_read, mut guest_write) = guest.into_split();
    let (mut from_host, mut from_guest) = (Reader::default(), Reader::default());
    let (mut to_host, mut to_guest) = (Writer::default(), Writer::default());
    let mut held: Option<Confirmation> = None;
    let mut request_id = 0u64;
    loop {
        let deadline = held
            .as_ref()
            .map(|item| item.deadline)
            .unwrap_or_else(|| Instant::now() + Duration::from_secs(5));
        tokio::select! {
            message = channel.receive::<Parent>() => {
                let (message, fd) = message?;
                ensure!(fd.is_none(), "unexpected raw USB control descriptor");
                match message {
                    Parent::Shutdown => return Ok(()),
                    Parent::RawLayout { request, observed } => {
                        let confirmation = held.take().ok_or_else(|| anyhow::anyhow!("unsolicited raw USB layout observation"))?;
                        ensure!(confirmation.request == request, "stale raw USB layout observation");
                        ensure!(session.confirm_layout(confirmation.sequence, &observed)? == Action::Forward, "invalid raw USB layout confirmation");
                        status.counters.complete(&confirmation.completion)?;
                        to_guest.push(confirmation.completion)?;
                    }
                    _ => anyhow::bail!("invalid raw USB control message"),
                }
            }
            frame = from_guest.read(&mut guest_read, &session, false), if held.is_none() && to_host.is_available() && to_guest.is_available() => {
                let Some(frame) = frame? else { return Ok(()); };
                match session.accept_guest(&frame)? {
                    Action::Forward => {
                        let submitted = frame[..4] == 1u32.to_be_bytes();
                        to_host.push(frame)?;
                        status.counters.submitted_transfers = status.counters.submitted_transfers.saturating_add(u64::from(submitted));
                    },
                    Action::ReplyToGuest(reply) => to_guest.push(reply.to_vec())?,
                    _ => anyhow::bail!("invalid raw USB guest action"),
                }
                status.counters.guest_frames = status.counters.guest_frames.saturating_add(1);
            }
            frame = from_host.read(&mut host_read, &session, true), if held.is_none() && to_guest.is_available() => {
                let Some(frame) = frame? else { return Ok(()); };
                match session.accept_host(&frame)? {
                    Action::Forward => {
                        status.counters.complete(&frame)?;
                        to_guest.push(frame)?;
                    },
                    Action::DiscardLateCompletion => {},
                    Action::ConfirmLayout { sequence, .. } => {
                        request_id = request_id.checked_add(1).ok_or_else(|| anyhow::anyhow!("raw USB observation identifiers exhausted"))?;
                        // Briefly pause parsing while the host confirms cached endpoints; revocation and output still progress.
                        held = Some(Confirmation { request: request_id, sequence, completion: frame, deadline: Instant::now() + Duration::from_secs(5) });
                        tokio::time::timeout(Duration::from_secs(1), channel.send(&Worker::RawObserve { request: request_id }, None)).await??;
                    }
                    _ => anyhow::bail!("invalid raw USB host action"),
                }
                status.counters.host_frames = status.counters.host_frames.saturating_add(1);
            }
            count = to_host.write(&mut host_write), if to_host.is_pending() => {
                status.counters.bytes_to_host = status.counters.bytes_to_host.saturating_add(count? as u64);
            }
            count = to_guest.write(&mut guest_write), if to_guest.is_pending() => {
                status.counters.bytes_to_guest = status.counters.bytes_to_guest.saturating_add(count? as u64);
            }
            _ = tokio::time::sleep_until(deadline), if held.is_some() => anyhow::bail!("raw USB host layout confirmation timed out"),
        }
        // Publish accepted transfers before the next iteration can expose their queued output.
        counters.publish(&status.counters);
    }
}
