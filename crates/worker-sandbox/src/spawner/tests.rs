#![allow(unsafe_code)]
use super::*;
use std::{os::unix::process::CommandExt, path::Path, time::Duration};

#[test]
fn child_outlives_the_thread_that_requested_it() {
    let mut command = Command::new("/bin/sleep");
    command.arg("30");
    // The same parent-death contract bwrap `--die-with-parent` applies, without needing namespaces.
    unsafe {
        command.pre_exec(
            || match libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) {
                0 => Ok(()),
                _ => Err(io::Error::last_os_error()),
            },
        );
    }
    let (thread, spawned) =
        std::thread::spawn(move || (unsafe { libc::gettid() }, spawn_die_with_parent(command)))
            .join()
            .unwrap();
    let mut child = spawned.unwrap();
    // The task entry goes only after the kernel has sent the thread's parent-death signals.
    while Path::new(&format!("/proc/self/task/{thread}")).exists() {
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(200));
    let alive = child.try_wait().unwrap().is_none();
    let _ = child.kill();
    let _ = child.wait();
    assert!(alive, "child died with the thread that requested it");
}

#[test]
fn concurrent_requests_each_receive_their_own_result() {
    let requests: Vec<_> = (0..8)
        .map(|index| {
            std::thread::spawn(move || {
                let program = if index % 2 == 0 {
                    "/bin/true"
                } else {
                    "/nonexistent/worker"
                };
                spawn_die_with_parent(Command::new(program)).map(|mut child| child.wait())
            })
        })
        .collect();
    for (index, request) in requests.into_iter().enumerate() {
        match request.join().unwrap() {
            Ok(status) if index % 2 == 0 => assert!(status.unwrap().success()),
            Err(error) if index % 2 == 1 => assert_eq!(error.kind(), io::ErrorKind::NotFound),
            other => panic!("request {index} got {other:?}"),
        }
    }
}
