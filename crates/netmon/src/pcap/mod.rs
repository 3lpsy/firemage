mod merge;
mod ring;
#[cfg(test)]
mod tests;
mod writer;

pub use merge::{MergedPcap, on_disk_bytes};
pub use ring::{Ring, previous_path};
pub use writer::{GLOBAL_HEADER_LEN, RECORD_HEADER_LEN, global_header, record_header};
