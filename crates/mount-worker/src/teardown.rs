use crate::{
    WorkerHandle,
    control::{self, Command},
};
use std::{
    io,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

impl WorkerHandle {
    pub fn shutdown(&mut self) -> io::Result<()> {
        // An exit before this request was not asked for; it is logged at warn here.
        self.exit_status()?;
        let _ = control::send(&self.socket, &Command::Shutdown, None);
        let writer_stop = self
            .writer
            .as_ref()
            .map(|writer| writer.terminate())
            .transpose();
        if self.process.try_wait()?.is_none() {
            self.process.kill()?;
        }
        let status = self.process.wait()?;
        self.note_exit(status, true);
        writer_stop?;
        if let Some(writer) = &self.writer {
            let deadline = Instant::now() + Duration::from_secs(1);
            while !writer.is_exited()? {
                if Instant::now() >= deadline {
                    return Err(io::Error::other("mount writer exit could not be confirmed"));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        self.source_lock.take();
        self.launch_aliases.take();
        Ok(())
    }
}
impl Drop for WorkerHandle {
    fn drop(&mut self) {
        if self.shutdown().is_ok() {
            return;
        }
        let Some(writer) = self.writer.clone() else {
            return;
        };
        // A writer stuck in a kernel filesystem call must retain its exclusive source ownership.
        let retained = Arc::new(Mutex::new(Some((
            self.source_lock.take(),
            self.launch_aliases.take(),
        ))));
        let pending = retained.clone();
        if std::thread::Builder::new()
            .name("mount-writer-reap".into())
            .spawn(move || {
                while !writer.is_exited().unwrap_or(false) {
                    std::thread::sleep(Duration::from_millis(100));
                }
                pending.lock().expect("mount writer resources").take();
            })
            .is_err()
        {
            // Keep ownership if the host cannot create its cleanup thread.
            std::mem::forget(retained);
        }
    }
}
