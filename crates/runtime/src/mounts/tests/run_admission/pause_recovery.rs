use super::*;

#[tokio::test]
async fn recovery_aborts_unfinished_pause_but_resumes_completed_pause() {
    for completed in [false, true] {
        let fixture = Fixture::new().await;
        let run = fixture
            .runtime
            .prepare_guest_mount_run(&fixture.row, &Status::default())
            .unwrap();
        let owner = uuid::Uuid::new_v4().to_string();
        fixture
            .runtime
            .record_guest_mount_phase(&fixture.row, MountRunPhase::Suspended, Some(owner.clone()))
            .unwrap();
        if completed {
            fixture
                .runtime
                .record_mounts_frozen(&fixture.row.id, &fixture.spec)
                .unwrap();
        }
        let restarted = Runtime::new(fixture.runtime.db.clone(), fixture.runtime.config.clone());
        let listener = fixture.listener;
        let token = run.run_token.clone();
        let freeze = owner.clone();
        let observed = Arc::new(Mutex::new(Vec::new()));
        let commands = observed.clone();
        let guest = tokio::spawn(async move {
            loop {
                let (mut stream, next) = request(&listener).await;
                let mut reply = response(&next);
                let done = match &next.command {
                    Command::Status => false,
                    Command::MountCapabilities | Command::AdoptRun { .. } if completed => false,
                    Command::SuspendRun {
                        run_token,
                        freeze_id,
                    } if !completed => {
                        assert_eq!(run_token, &token);
                        assert_eq!(freeze_id, &freeze);
                        false
                    }
                    Command::AbortSuspension {
                        run_token,
                        freeze_id,
                        bindings,
                    } if !completed => {
                        assert_eq!(run_token, &token);
                        assert_eq!(freeze_id, &freeze);
                        assert!(bindings.is_empty());
                        commands.lock().unwrap().push("abort");
                        true
                    }
                    Command::ResumeRun {
                        run_token,
                        freeze_id,
                    } if completed => {
                        assert_eq!(run_token, &token);
                        assert_eq!(freeze_id, &freeze);
                        commands.lock().unwrap().push("resume");
                        true
                    }
                    _ => panic!("unexpected recovery command"),
                };
                if next.command.is_mount_v2() {
                    reply.mount_progress = Some(VmMountStatus {
                        run_token: Some(token.clone()),
                        phase: if done {
                            MountRunPhase::Active
                        } else {
                            MountRunPhase::Suspended
                        },
                        ..Default::default()
                    });
                }
                write_response(&mut stream, &reply).await;
                if done {
                    break;
                }
            }
        });
        let result = tokio::time::timeout(
            Duration::from_secs(3),
            restarted.recover_vm_mounts(&fixture.row, &fixture.spec),
        )
        .await;
        guest.abort();
        let _ = guest.await;
        result.unwrap().unwrap();
        assert_eq!(
            &*observed.lock().unwrap(),
            &[if completed { "resume" } else { "abort" }]
        );
        assert_eq!(
            restarted
                .guest_mount_run_identity(&fixture.row)
                .unwrap()
                .unwrap()
                .phase,
            MountRunPhase::Active
        );
        assert!(
            restarted
                .guest_mount_freeze_owner(&fixture.row)
                .unwrap()
                .is_none()
        );
        assert!(
            !restarted
                .is_mount_restore_pending(&fixture.row.id, &fixture.spec)
                .unwrap()
        );
        restarted.shutdown_mount_workers().await.unwrap();
    }
}

#[tokio::test]
async fn failed_pause_abort_retains_owned_suspension_for_retry() {
    let fixture = Fixture::new().await;
    let run = fixture
        .runtime
        .prepare_guest_mount_run(&fixture.row, &Status::default())
        .unwrap();
    let owner = uuid::Uuid::new_v4().to_string();
    fixture
        .runtime
        .record_guest_mount_phase(&fixture.row, MountRunPhase::Suspended, Some(owner.clone()))
        .unwrap();
    let listener = fixture.listener;
    let guest = tokio::spawn(async move {
        let (mut stream, status) = request(&listener).await;
        assert!(matches!(status.command, Command::Status));
        reply(&mut stream, &status).await;
        let (mut stream, mut abort) = request(&listener).await;
        if matches!(abort.command, Command::SuspendRun { .. }) {
            let mut suspended = response(&abort);
            suspended.mount_progress = Some(VmMountStatus {
                phase: MountRunPhase::Suspended,
                run_token: Some(run.run_token.clone()),
                ..Default::default()
            });
            write_response(&mut stream, &suspended).await;
            (stream, abort) = request(&listener).await;
        }
        assert!(matches!(abort.command, Command::AbortSuspension { .. }));
        let mut rejected = response(&abort);
        rejected.error = Some("freeze owner rejected".into());
        rejected.mount_progress = Some(VmMountStatus {
            phase: MountRunPhase::Suspended,
            run_token: Some(run.run_token),
            ..Default::default()
        });
        write_response(&mut stream, &rejected).await;
    });
    let result = tokio::time::timeout(
        Duration::from_secs(3),
        fixture
            .runtime
            .recover_vm_mounts(&fixture.row, &fixture.spec),
    )
    .await;
    guest.abort();
    let _ = guest.await;
    assert!(
        result
            .unwrap()
            .unwrap_err()
            .to_string()
            .contains("freeze owner rejected")
    );
    assert_eq!(
        fixture
            .runtime
            .guest_mount_freeze_owner(&fixture.row)
            .unwrap(),
        Some(owner)
    );
    assert_eq!(
        fixture
            .runtime
            .guest_mount_run_identity(&fixture.row)
            .unwrap()
            .unwrap()
            .phase,
        MountRunPhase::Suspended
    );
}

#[derive(Clone, Copy, Debug)]
enum Delivery {
    Undelivered,
    Delivered,
    LostAbortReply,
    ForeignOwner,
    Unreleased,
}

// This peer enforces the guest's owner, released-boot and completed-thaw rules without a freezer.
async fn recover_delivery(delivery: Delivery) {
    let fixture = Fixture::new().await;
    let run = fixture
        .runtime
        .prepare_guest_mount_run(&fixture.row, &Status::default())
        .unwrap();
    let owner = uuid::Uuid::new_v4().to_string();
    fixture
        .runtime
        .record_guest_mount_phase(&fixture.row, MountRunPhase::Suspended, Some(owner.clone()))
        .unwrap();
    let token = run.run_token;
    let expected_owner = owner.clone();
    let foreign = uuid::Uuid::new_v4().to_string();
    let initial_owner = match delivery {
        Delivery::Undelivered => None,
        Delivery::ForeignOwner => Some(foreign.clone()),
        _ => Some(owner.clone()),
    };
    let state = Arc::new(Mutex::new((initial_owner, None::<String>, 0usize)));
    let guest_state = state.clone();
    let listener = fixture.listener;
    let guest = tokio::spawn(async move {
        let mut lose_reply = matches!(delivery, Delivery::LostAbortReply);
        loop {
            let (mut stream, next) = request(&listener).await;
            let mut reply = response(&next);
            let mut lost = false;
            {
                let mut state = guest_state.lock().unwrap();
                match &next.command {
                    Command::Status => {}
                    Command::SuspendRun {
                        run_token,
                        freeze_id,
                    } => {
                        assert_eq!(run_token, &token);
                        assert_eq!(freeze_id, &expected_owner);
                        if state.0.as_ref().is_some_and(|held| held != freeze_id) {
                            reply.error = Some("mount freezer already has another owner".into());
                        } else {
                            state.0 = Some(freeze_id.clone());
                        }
                    }
                    Command::AbortSuspension {
                        run_token,
                        freeze_id,
                        bindings,
                    } => {
                        assert_eq!(run_token, &token);
                        assert_eq!(freeze_id, &expected_owner);
                        assert!(bindings.is_empty());
                        if matches!(delivery, Delivery::Unreleased) {
                            reply.error =
                                Some("initial boot cannot abort its readiness barrier".into());
                        } else if state.0.is_none() && state.1.as_ref() == Some(freeze_id) {
                            // A committed abort can be replayed after its response was lost.
                        } else if state.0.as_ref() != Some(freeze_id) {
                            reply.error =
                                Some("mount suspension cleanup requires its owner".into());
                        } else {
                            state.0 = None;
                            state.1 = Some(freeze_id.clone());
                            state.2 += 1;
                            lost = std::mem::take(&mut lose_reply);
                        }
                    }
                    _ => panic!("unexpected recovery command: {:?}", next.command),
                }
                if next.command.is_mount_v2() {
                    reply.mount_progress = Some(VmMountStatus {
                        run_token: Some(token.clone()),
                        phase: if state.0.is_some() {
                            MountRunPhase::Suspended
                        } else {
                            MountRunPhase::Active
                        },
                        ..Default::default()
                    });
                }
            }
            if !lost {
                write_response(&mut stream, &reply).await;
            }
        }
    });
    let mut restarted = Runtime::new(fixture.runtime.db.clone(), fixture.runtime.config.clone());
    if matches!(delivery, Delivery::LostAbortReply) {
        let failed = tokio::time::timeout(
            Duration::from_secs(3),
            restarted.recover_vm_mounts(&fixture.row, &fixture.spec),
        )
        .await
        .unwrap();
        assert!(failed.is_err());
        assert_eq!(
            restarted.guest_mount_freeze_owner(&fixture.row).unwrap(),
            Some(owner.clone())
        );
        assert!(
            state.lock().unwrap().0.is_none(),
            "guest committed the lost abort"
        );
        restarted = Runtime::new(fixture.runtime.db.clone(), fixture.runtime.config.clone());
    }
    let result = tokio::time::timeout(
        Duration::from_secs(3),
        restarted.recover_vm_mounts(&fixture.row, &fixture.spec),
    )
    .await;
    guest.abort();
    let _ = guest.await;
    let result = result.unwrap();
    let rejected = matches!(delivery, Delivery::ForeignOwner | Delivery::Unreleased);
    if rejected {
        let error = result.unwrap_err().to_string();
        assert!(
            error.contains(if matches!(delivery, Delivery::Unreleased) {
                "initial boot"
            } else {
                "owner"
            }),
            "{error}"
        );
        assert_eq!(
            restarted.guest_mount_freeze_owner(&fixture.row).unwrap(),
            Some(owner)
        );
        assert_eq!(
            restarted
                .guest_mount_run_identity(&fixture.row)
                .unwrap()
                .unwrap()
                .phase,
            MountRunPhase::Suspended
        );
        let state = state.lock().unwrap();
        assert_eq!(state.2, 0, "rejected ownership must never thaw");
        if matches!(delivery, Delivery::ForeignOwner) {
            assert_eq!(state.0, Some(foreign));
        }
    } else {
        result.unwrap();
        assert!(
            restarted
                .guest_mount_freeze_owner(&fixture.row)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            restarted
                .guest_mount_run_identity(&fixture.row)
                .unwrap()
                .unwrap()
                .phase,
            MountRunPhase::Active
        );
        assert!(state.lock().unwrap().0.is_none());
    }
    restarted.shutdown_mount_workers().await.unwrap();
}

#[tokio::test]
async fn recovery_acquires_undelivered_suspension_before_abort() {
    recover_delivery(Delivery::Undelivered).await;
}

#[tokio::test]
async fn recovery_aborts_delivered_suspension() {
    recover_delivery(Delivery::Delivered).await;
}

#[tokio::test]
async fn recovery_retries_lost_abort_reply() {
    recover_delivery(Delivery::LostAbortReply).await;
}

#[tokio::test]
async fn recovery_preserves_foreign_freeze_owner() {
    recover_delivery(Delivery::ForeignOwner).await;
}

#[tokio::test]
async fn recovery_cannot_release_initial_boot() {
    recover_delivery(Delivery::Unreleased).await;
}
