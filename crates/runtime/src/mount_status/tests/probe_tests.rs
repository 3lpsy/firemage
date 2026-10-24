use super::super::probe::read_progress;
use firemage_guest_control_protocol::{Command, MOUNT_CONTROL_VERSION, Request, Response, Status};
use firemage_mount_types::VmMountStatus;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn request() -> Request {
    Request {
        version: MOUNT_CONTROL_VERSION,
        request_id: uuid::Uuid::new_v4().to_string(),
        expected_generation: 0,
        generation: 0,
        command: Command::MountStatus,
    }
}

fn response(request: &Request) -> Response {
    Response {
        version: MOUNT_CONTROL_VERSION,
        request_id: request.request_id.clone(),
        status: Status {
            generation: 93,
            ..Default::default()
        },
        error: None,
        usb: None,
        mount_capabilities: None,
        mount_progress: Some(VmMountStatus::default()),
        shutdown: None,
    }
}

async fn read(request: &Request, response: &Response) -> anyhow::Result<VmMountStatus> {
    let (mut client, mut server) = tokio::net::UnixStream::pair().unwrap();
    let bytes = firemage_guest_control_protocol::encode(response).unwrap();
    server.write_u32(bytes.len() as u32).await.unwrap();
    server.write_all(&bytes).await.unwrap();
    read_progress(request, &mut client).await
}

#[tokio::test]
async fn read_only_progress_rejects_foreign_replies_without_requiring_control_generation() {
    let request = request();
    let mut response = response(&request);
    assert!(read(&request, &response).await.is_ok());
    response.version = 1;
    assert!(read(&request, &response).await.is_err());
    response.version = MOUNT_CONTROL_VERSION;
    response.request_id = uuid::Uuid::new_v4().to_string();
    assert!(read(&request, &response).await.is_err());
    response.request_id = request.request_id.clone();
    response.error = Some("secret-source-detail".into());
    let error = read(&request, &response).await.unwrap_err().to_string();
    assert!(!error.contains("secret-source-detail"));
    response.error = None;
    response.mount_progress = None;
    assert!(read(&request, &response).await.is_err());
}

#[tokio::test]
async fn frame_budget_and_truncated_body_are_checked_before_progress() {
    let (mut client, mut server) = tokio::net::UnixStream::pair().unwrap();
    server
        .write_u32(firemage_guest_control_protocol::MAX_FRAME_BYTES as u32 + 1)
        .await
        .unwrap();
    assert!(read_progress(&request(), &mut client).await.is_err());
    let (mut client, mut server) = tokio::net::UnixStream::pair().unwrap();
    server.write_u32(128).await.unwrap();
    server.write_all(b"{").await.unwrap();
    server.shutdown().await.unwrap();
    assert!(read_progress(&request(), &mut client).await.is_err());
    assert_eq!(client.read(&mut [0]).await.unwrap(), 0);
}
