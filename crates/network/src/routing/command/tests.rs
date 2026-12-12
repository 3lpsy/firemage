#![allow(unsafe_code)]
use super::{Authority, Mutation};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

#[tokio::test]
async fn absolute_budget_terminates_and_reaps_timed_out_writer() {
    let pid = Arc::new(AtomicU32::new(0));
    let mutation = Mutation {
        authority: Authority::SpawnFixture(pid.clone()),
        deadline: Instant::now() + Duration::from_millis(100),
        rollback: true,
    };
    let error = mutation
        .output("/bin/sleep", &["60"], None)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("terminated and reaped"));
    let pid: i32 = pid.load(Ordering::SeqCst).try_into().unwrap();
    assert!(pid > 0, "the timeout must kill an actual spawned child");
    assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::ESRCH)
    );
}

#[tokio::test]
async fn normal_commands_cannot_consume_reserved_cleanup_budget() {
    let mutation = Mutation {
        authority: Authority::CommandFixture(None),
        deadline: Instant::now() + Duration::from_secs(9),
        rollback: false,
    };
    assert!(
        mutation
            .output("/bin/true", &[], None)
            .await
            .unwrap_err()
            .to_string()
            .contains("deadline exhausted")
    );
    let mutation = Mutation {
        rollback: true,
        ..mutation
    };
    mutation.output("/bin/true", &[], None).await.unwrap();
}
