use super::*;
use std::{net::UdpSocket, sync::Arc, time::Duration};
use tokio::sync::Semaphore;

#[tokio::test]
async fn cancelled_admission_retains_port_and_permit_through_quarantine() {
    let permits = Arc::new(Semaphore::new(1));
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let address = socket.local_addr().unwrap();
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
    let permit = tokio::time::timeout(Duration::from_secs(1), permits.acquire())
        .await
        .unwrap()
        .unwrap();
    assert!(UdpSocket::bind(address).is_ok());
    drop(permit);
}

#[tokio::test]
async fn successful_admission_transfers_reserved_port_and_permit() {
    let permits = Arc::new(Semaphore::new(1));
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let address = socket.local_addr().unwrap();
    let pending = PendingGrant::new(
        uuid::Uuid::new_v4().to_string(),
        uuid::Uuid::new_v4().to_string(),
        socket.into(),
    )
    .with_permits(vec![permits.clone().acquire_owned().await.unwrap()]);
    let lease = pending.take();
    assert_eq!(permits.available_permits(), 0);
    assert!(UdpSocket::bind(address).is_err());
    drop(lease);
    assert_eq!(permits.available_permits(), 1);
    assert!(UdpSocket::bind(address).is_ok());
}
