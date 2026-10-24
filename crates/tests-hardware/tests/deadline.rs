use anyhow::Result;
use std::time::Duration;
use tokio::io::AsyncReadExt;

#[tokio::test]
async fn process_deadline_bounds_synchronous_dbus_authentication() -> Result<()> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = format!("tcp:host=127.0.0.1,port={}", listener.local_addr()?.port());
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_firemage-test-ble"))
        .env("DBUS_SYSTEM_BUS_ADDRESS", address)
        .args(["--timeout", "1", "read", "--address", "AA:BB:CC:DD:EE:01"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    tokio::time::timeout(Duration::from_secs(5), async {
        let (mut socket, _) = listener.accept().await?;
        let mut first = [255];
        socket.read_exact(&mut first).await?;
        assert_eq!(
            first,
            [0],
            "the actual client must start D-Bus authentication"
        );
        let status = child.wait().await?;
        assert_eq!(status.code(), Some(124));
        let mut error = String::new();
        child
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut error)
            .await?;
        assert_eq!(
            error,
            "Bluetooth client deadline exceeded after 1 seconds\n"
        );
        anyhow::Ok(())
    })
    .await?
}
