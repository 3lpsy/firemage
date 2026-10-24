//! The AF_PACKET reader thread: counts, captures, samples and feeds the flow table.
use super::{RawSocket, afpacket::is_recv_fatal, parse_ethernet};
use crate::{
    event::{marker, now_ms, now_us},
    limits::SAMPLE_PPS,
    sampling::Sampler,
    session::{Context, lock},
    sockopt::is_timeout,
};
use serde_json::json;
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

const TICK: Duration = Duration::from_secs(1);

/// `buffer` bytes are read per frame; see `limits::read_buffer`.
pub(crate) fn run(socket: RawSocket, ctx: Context, buffer: usize) {
    let mut buf = vec![0u8; buffer];
    let mut sampler = Sampler::new(SAMPLE_PPS);
    let mut last_tick = Instant::now();
    while !ctx.shared.stop.load(Ordering::Relaxed) {
        match socket.recv(&mut buf) {
            Ok(frame) => handle(&ctx, &mut sampler, &buf, frame.len, frame.outgoing),
            Err(err) if is_timeout(&err) => {}
            Err(err) if is_recv_fatal(&err) => {
                ctx.shared.finished.store(true, Ordering::Release);
                break;
            }
            Err(_) => {}
        }
        if last_tick.elapsed() >= TICK {
            last_tick = Instant::now();
            tick(&ctx, &socket);
        }
    }
}

fn handle(ctx: &Context, sampler: &mut Sampler, buf: &[u8], wire_len: usize, outgoing: bool) {
    let now = now_ms();
    let captured = &buf[..wire_len.min(buf.len())];
    let shared = &ctx.shared;
    shared.packets.fetch_add(1, Ordering::Relaxed);
    if outgoing {
        shared
            .bytes_in
            .fetch_add(wire_len as u64, Ordering::Relaxed);
    } else {
        shared
            .bytes_out
            .fetch_add(wire_len as u64, Ordering::Relaxed);
    }
    if let Some(ring) = lock(&ctx.pcap).as_mut()
        && ring.write(now_us(), captured, wire_len as u32).is_ok()
    {
        shared.pcap_bytes.store(ring.bytes(), Ordering::Relaxed);
    }
    let decision = sampler.observe(now);
    if let Some(ratio) = decision.transition {
        ctx.emit(marker(now, json!({ "kind": "sampling", "ratio": ratio })));
    }
    shared.sampled.store(decision.ratio > 1, Ordering::Relaxed);
    if !decision.keep {
        return;
    }
    let Some(packet) = parse_ethernet(captured, wire_len as u32) else {
        return;
    };
    let events = {
        let mut table = lock(&ctx.table);
        table.observe(&packet, captured, !outgoing, now, decision.ratio);
        ctx.take_events(&mut table)
    };
    ctx.emit_all(events);
}

/// Once a second: fold kernel drops in, expire buckets, flush the pcap ring.
fn tick(ctx: &Context, socket: &RawSocket) {
    let drops = socket.drops();
    if drops > 0 {
        ctx.shared.dropped.fetch_add(drops, Ordering::Relaxed);
    }
    let events = {
        let mut table = lock(&ctx.table);
        table.expire(now_ms());
        ctx.take_events(&mut table)
    };
    ctx.emit_all(events);
    ctx.flush_pcap();
}
