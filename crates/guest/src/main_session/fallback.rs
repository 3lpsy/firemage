use crate::session::{Chunk, read_chunk, wait_readable};
use std::{
    fs::File,
    io::{self, Write},
    os::fd::AsRawFd,
    time::Duration,
};

/// Most bytes a closing drain copies; more means a leftover process is still writing.
const DRAIN_BUDGET: usize = 1 << 20;

/// Where the PTY goes whenever no helper serves it: a file in tests, else init's console.
pub struct Output<'a>(pub Option<&'a File>);

impl Output<'_> {
    /// One PTY read to the output; `None` once every slave is closed.
    pub fn copy_once(&mut self, master: &mut File) -> Option<usize> {
        let mut buffer = [0; 8192];
        let count = match read_chunk(master, &mut buffer) {
            Chunk::Data(count) => count,
            Chunk::Idle => return Some(0),
            Chunk::Closed => return None,
        };
        let _ = match self.0 {
            Some(mut file) => file.write_all(&buffer[..count]),
            None => {
                let mut stdout = io::stdout().lock();
                stdout
                    .write_all(&buffer[..count])
                    .and_then(|()| stdout.flush())
            }
        };
        Some(count)
    }

    /// Copies what the PTY still holds, until it is quiet for `quiet` or closes.
    pub fn drain(&mut self, master: &mut File, quiet: Duration) {
        let mut copied = 0;
        while copied < DRAIN_BUDGET && wait_readable(master.as_raw_fd(), Some(quiet)) {
            match self.copy_once(master) {
                Some(count) => copied += count,
                None => return,
            }
        }
    }
}
