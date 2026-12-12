//! Case `mounts`: synchronized local mounts across snapshots, read-only mount enforcement,
//! and remote CLI mounts connected over WebSocket with `firemage mount connect`.

mod local;
mod remote_ro;

pub use local::run;
