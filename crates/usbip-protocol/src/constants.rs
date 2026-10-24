pub const HEADER_BYTES: usize = 48;
pub const ISO_DESCRIPTOR_BYTES: usize = 16;
pub const MAX_TRANSFER_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_ISO_PACKETS: usize = 1024;
pub const MAX_PENDING: usize = 128;
pub const MAX_IN_FLIGHT_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_UNLINKS: usize = 32;
pub const MAX_RECENT_COMPLETIONS: usize = 256;
pub const MAX_DESCRIPTOR_BYTES: usize = 64 * 1024;
pub const MAX_FRAME_BYTES: usize =
    HEADER_BYTES + MAX_TRANSFER_BYTES + MAX_ISO_PACKETS * ISO_DESCRIPTOR_BYTES;
