use super::*;
use firemage_test_support::STEP_TIMEOUT;
use std::{net::UdpSocket, os::fd::AsRawFd, sync::Arc, time::Duration};
use tokio::sync::Semaphore;

// A freed port may go to any parallel test, so release is read from this process's own
// descriptors: the kernel names each socket uniquely there, and a rebind would race.
fn socket_name(socket: &UdpSocket) -> std::path::PathBuf {
    std::fs::read_link(format!("/proc/self/fd/{}", socket.as_raw_fd())).unwrap()
}
fn is_socket_open(name: &std::path::Path) -> bool {
    std::fs::read_dir("/proc/self/fd")
        .unwrap()
        .filter_map(|entry| std::fs::read_link(entry.ok()?.path()).ok())
        .any(|target| target == name)
}

#[tokio::test]
async fn cancelled_admission_retains_port_and_permit_through_quarantine() {
    let permits = Arc::new(Semaphore::new(1));
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let address = socket.local_addr().unwrap();
    let reserved = socket_name(&socket);
    let pending = PendingGrant::new(
        uuid::Uuid::new_v4().to_string(),
        uuid::Uuid::new_v4().to_string(),
        socket.into(),
    )
    .with_permits(vec![permits.clone().acquire_owned().await.unwrap()])
    .with_quarantine(Duration::from_millis(30));
    drop(pending);
    assert_eq!(permits.available_permits(), 0);
    assert!(UdpSocket::bind(address).is_err());
    assert!(is_socket_open(&reserved));
    let permit = tokio::time::timeout(STEP_TIMEOUT, permits.acquire())
        .await
        .unwrap()
        .unwrap();
    assert!(!is_socket_open(&reserved));
    drop(permit);
}

#[tokio::test]
async fn successful_admission_transfers_reserved_port_and_permit() {
    let permits = Arc::new(Semaphore::new(1));
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let address = socket.local_addr().unwrap();
    let reserved = socket_name(&socket);
    let pending = PendingGrant::new(
        uuid::Uuid::new_v4().to_string(),
        uuid::Uuid::new_v4().to_string(),
        socket.into(),
    )
    .with_permits(vec![permits.clone().acquire_owned().await.unwrap()]);
    let lease = pending.take().unwrap();
    assert_eq!(permits.available_permits(), 0);
    assert!(UdpSocket::bind(address).is_err());
    assert!(is_socket_open(&reserved));
    drop(lease);
    assert_eq!(permits.available_permits(), 1);
    assert!(!is_socket_open(&reserved));
}
