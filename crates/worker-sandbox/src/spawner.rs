use std::{
    io,
    panic::{AssertUnwindSafe, catch_unwind},
    process::{Child, Command},
    sync::{Mutex, PoisonError, mpsc},
};

type Request = (Command, mpsc::SyncSender<io::Result<Child>>);

static SPAWNER: Mutex<Option<mpsc::Sender<Request>>> = Mutex::new(None);

/// Spawns `command` from one thread that lives as long as the process. `PR_SET_PDEATHSIG` (bwrap
/// `--die-with-parent`) fires when the spawning thread exits, so a pooled thread would kill the child.
pub fn spawn_die_with_parent(command: Command) -> io::Result<Child> {
    let stopped = || io::Error::other("worker spawner stopped");
    let (reply, result) = mpsc::sync_channel(1);
    sender()?.send((command, reply)).map_err(|_| stopped())?;
    result.recv().map_err(|_| stopped())?
}

fn sender() -> io::Result<mpsc::Sender<Request>> {
    let mut slot = SPAWNER.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(sender) = slot.as_ref() {
        return Ok(sender.clone());
    }
    let (sender, requests) = mpsc::channel::<Request>();
    // The static sender is never dropped, so this loop and its thread end only with the process.
    std::thread::Builder::new()
        .name("worker-spawner".into())
        .spawn(move || serve(requests))?;
    Ok(slot.insert(sender).clone())
}

// Exiting would kill every worker this thread forked, so a panicking spawn fails only its caller.
fn serve(requests: mpsc::Receiver<Request>) {
    // Children inherit this mask; start empty whichever thread created the spawner.
    unsafe {
        let mut empty = std::mem::zeroed();
        libc::sigemptyset(&mut empty);
        libc::pthread_sigmask(libc::SIG_SETMASK, &empty, std::ptr::null_mut());
    }
    for (command, reply) in requests {
        // The command drops in here, closing descriptors its `pre_exec` holds before the reply.
        let spawned = catch_unwind(AssertUnwindSafe(move || {
            let mut command = command;
            command.spawn()
        }));
        let _ =
            reply.send(spawned.unwrap_or_else(|_| Err(io::Error::other("worker spawn panicked"))));
    }
}

#[cfg(test)]
#[path = "tests/spawner_tests.rs"]
mod tests;
