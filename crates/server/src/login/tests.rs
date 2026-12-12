use super::{GLOBAL_LIMIT, LoginBudget, PEER_LIMIT, USER_KEYS, USER_LIMIT};
use std::{
    net::IpAddr,
    time::{Duration, Instant},
};

// A flooding peer is refused at its own window and never spends the shared backstop, which
// still caps everyone once spent.
#[test]
fn one_peer_cannot_spend_the_global_window() {
    let mut budget = LoginBudget::new();
    let now = Instant::now();
    let flood = Some(IpAddr::from([100, 64, 0, 9]));
    for _ in 0..PEER_LIMIT {
        assert!(budget.charge_global_at(flood, now).is_ok());
    }
    for _ in 0..GLOBAL_LIMIT {
        assert!(budget.charge_global_at(flood, now).is_err());
    }
    let other = Some(IpAddr::from([100, 64, 0, 10]));
    assert!(budget.charge_global_at(other, now).is_ok());
    for _ in 0..GLOBAL_LIMIT - PEER_LIMIT - 1 {
        assert!(budget.charge_global_at(None, now).is_ok());
    }
    assert!(budget.charge_global_at(None, now).is_err());
    assert!(budget.charge_global_at(other, now).is_err());
    let later = now + Duration::from_secs(60);
    assert!(budget.charge_global_at(flood, later).is_ok());
}

#[test]
fn username_window_resets_after_a_minute() {
    let mut budget = LoginBudget::new();
    let start = Instant::now();
    for _ in 0..USER_LIMIT {
        assert!(budget.charge_user_at("alice", start).is_ok());
    }
    assert!(budget.charge_user_at("alice", start).is_err());
    assert!(budget.charge_user_at("bob", start).is_ok());
    let later = start + Duration::from_secs(60);
    assert!(budget.charge_user_at("alice", later).is_ok());
}

// The per-username map stays bounded: a flood of distinct names evicts the oldest window.
#[test]
fn username_windows_are_bounded_with_oldest_eviction() {
    let mut budget = LoginBudget::new();
    let start = Instant::now();
    assert!(budget.charge_user_at("oldest", start).is_ok());
    let later = start + Duration::from_millis(1);
    for i in 1..USER_KEYS {
        assert!(budget.charge_user_at(&format!("user-{i}"), later).is_ok());
    }
    assert_eq!(budget.user_count(), USER_KEYS);
    assert!(budget.charge_user_at("newest", later).is_ok());
    assert_eq!(budget.user_count(), USER_KEYS);
    assert!(!budget.is_tracking("oldest"));
    assert!(budget.is_tracking("newest"));
}

#[tokio::test]
async fn password_work_keeps_capacity_until_cancelled_requests_finish_hashing() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let app = crate::App::new(firemage_runtime::Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    ))
    .unwrap();
    let reserved = app
        .password_slots
        .clone()
        .try_acquire_many_owned(3)
        .unwrap();
    let (started, running) = tokio::sync::oneshot::channel();
    let (finish, release) = std::sync::mpsc::channel();
    let worker = app.clone();
    let request = tokio::spawn(async move {
        super::password_work(&worker, move || {
            let _ = started.send(());
            release.recv().unwrap();
            Ok(())
        })
        .await
        .map_err(|error| error.1)
    });
    running.await.unwrap();
    request.abort();
    let _ = request.await;
    let error = super::password_work(&app, || Ok(())).await.unwrap_err();
    assert_eq!(error.0, axum::http::StatusCode::TOO_MANY_REQUESTS);
    finish.send(()).unwrap();
    drop(reserved);
    let all = tokio::time::timeout(
        Duration::from_secs(5),
        app.password_slots.clone().acquire_many_owned(4),
    )
    .await
    .unwrap()
    .unwrap();
    drop(all);
    assert!(super::password_work(&app, || Ok(())).await.is_ok());
}
