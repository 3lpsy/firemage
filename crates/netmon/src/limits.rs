//! Fixed bounds of one monitoring session.

/// Live flow keys per session; older buckets are evicted beyond this.
pub const FLOW_TABLE: usize = 4096;
/// Suggested capacity of the event channel behind a `Bounded` sink.
pub const CHANNEL: usize = 8192;
/// Packets per second above which flow accounting samples 1 of N.
pub const SAMPLE_PPS: u64 = 20_000;
/// Largest sampling ratio; doubling stops here.
pub const SAMPLE_MAX_RATIO: u32 = 1024;
/// Rate limit (packets/s) of the nftables log rule per VM.
pub const NFLOG_RATE: u32 = 2000;
/// First nflog group handed to a VM; busy groups move to the next one.
pub const NFLOG_GROUP_BASE: u16 = 4096;
/// Bytes read per frame; longer frames are truncated (the wire length is kept).
pub const READ_BUFFER: usize = 2048;
pub const PCAP_SNAPLEN_TRUNCATED: u32 = 128;
pub const PCAP_SNAPLEN_FULL: u32 = 65535;
pub const BUCKET_SECS: i64 = 60;
/// Seconds after a minute boundary before its buckets are emitted.
pub const BUCKET_GRACE_SECS: i64 = 5;
/// Packets with payload inspected per flow before the decoders stop.
pub const DECODE_PACKETS: u8 = 4;
/// Pending DNS queries emitted without a response after this long.
pub const DNS_TIMEOUT_SECS: i64 = 5;
/// Outstanding DNS queries kept per session.
pub const DNS_PENDING: usize = 1024;
/// Socket read timeout; readers check the stop flag at this cadence.
pub const SOCKET_TIMEOUT_MS: u64 = 250;
