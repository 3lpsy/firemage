//! The nflog reader thread: dropped packets become denied counts on their flow.
use super::{Socket, parse_message};
use crate::{
    event::now_ms,
    session::{Context, lock},
    sockopt,
};
use std::sync::atomic::Ordering;

const BUFFER: usize = 64 * 1024;

pub(crate) fn run(socket: Socket, ctx: Context) {
    let mut buf = vec![0u8; BUFFER];
    while !ctx.shared.stop.load(Ordering::Relaxed) {
        match socket.recv(&mut buf) {
            Ok(n) => handle(&ctx, &buf[..n]),
            Err(err) if sockopt::is_timeout(&err) => {}
            Err(err) if sockopt::is_errno(&err, &[libc::ENOBUFS]) => {
                ctx.shared.dropped.fetch_add(1, Ordering::Relaxed);
            }
            Err(err) if sockopt::is_errno(&err, &[libc::EBADF]) => break,
            Err(_) => {}
        }
    }
    match socket.unbind_and_drain(|bytes| handle(&ctx, bytes)) {
        Ok(dropped) => {
            ctx.shared.dropped.fetch_add(dropped, Ordering::Relaxed);
        }
        Err(error) => {
            ctx.shared.dropped.fetch_add(1, Ordering::Relaxed);
            tracing::warn!(%error, "nflog shutdown drain failed");
        }
    }
}

fn handle(ctx: &Context, bytes: &[u8]) {
    let Ok(denied) = parse_message(bytes) else {
        return;
    };
    if denied.is_empty() {
        return;
    }
    let now = now_ms();
    let events = {
        let mut table = lock(&ctx.table);
        for item in &denied {
            ctx.shared.denied_packets.fetch_add(1, Ordering::Relaxed);
            ctx.shared
                .denied_bytes
                .fetch_add(u64::from(item.wire_len), Ordering::Relaxed);
            table.observe_denied(
                &item.packet,
                &item.data,
                item.from_guest,
                item.at.unwrap_or(now),
            );
        }
        ctx.take_events(&mut table)
    };
    ctx.emit_all(events);
}
