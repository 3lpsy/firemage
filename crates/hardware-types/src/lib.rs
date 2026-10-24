mod device;
mod grants;
mod status;

pub use device::*;
pub use grants::*;
pub use status::*;

pub const MAX_OBSERVATIONS: usize = 256;
pub const MAX_VM_DEVICES: usize = 16;
pub const MAX_VM_STREAMS: usize = 64;
pub const MAX_STREAMS: usize = 256;

#[cfg(test)]
mod tests;
