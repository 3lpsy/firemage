use crate::process::{exit_after, signal};
use anyhow::{Context, ensure};
use serde_json::Value;
use std::{
    io::{Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    process::ExitCode,
    time::Duration,
};

const TIMEOUT: Duration = Duration::from_secs(5);

/// `mount-guest SOCKET TEMPLATE`: a guest helper that answers MountCapabilities, then sends only
/// the length of its Status reply, prints `STATUS` and finishes the body after `X` on stdin.
pub fn run(args: &[String]) -> anyhow::Result<ExitCode> {
    let [socket, template] = args else {
        anyhow::bail!("mount-guest needs SOCKET and TEMPLATE");
    };
    exit_after(Duration::from_secs(60));
    let listener = UnixListener::bind(socket)?;
    signal("READY")?;
    let (mut stream, request, response) = receive(&listener, template)?;
    ensure!(request["command"]["command"] == "mount_capabilities");
    let body = response.to_string();
    stream.write_all(&frame_length(&body)?)?;
    stream.write_all(body.as_bytes())?;
    drop(stream);
    let (mut stream, request, mut response) = receive(&listener, template)?;
    ensure!(request["command"]["command"] == "status");
    response["mount_capabilities"] = Value::Null;
    response["mount_progress"] = Value::Null;
    let body = response.to_string();
    stream.write_all(&frame_length(&body)?)?;
    signal("STATUS")?;
    let mut release = [0];
    std::io::stdin().read_exact(&mut release)?;
    ensure!(release == *b"X", "unexpected release byte");
    stream.write_all(body.as_bytes())?;
    Ok(ExitCode::SUCCESS)
}

/// Accepts one connection, completes the `OK 1` handshake and reads one framed request; the
/// reply is TEMPLATE carrying that request's version and id.
fn receive(listener: &UnixListener, template: &str) -> anyhow::Result<(UnixStream, Value, Value)> {
    let (mut stream, _) = listener.accept()?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    let mut byte = [0];
    while byte != *b"\n" {
        stream.read_exact(&mut byte)?;
    }
    stream.write_all(b"OK 1\n")?;
    let mut length = [0; 4];
    stream.read_exact(&mut length)?;
    let mut request = vec![0; u32::from_be_bytes(length) as usize];
    stream.read_exact(&mut request)?;
    let request: Value = serde_json::from_slice(&request).context("request JSON")?;
    let mut response: Value = serde_json::from_str(template).context("template JSON")?;
    response["version"] = request["version"].clone();
    response["request_id"] = request["request_id"].clone();
    Ok((stream, request, response))
}

fn frame_length(body: &str) -> anyhow::Result<[u8; 4]> {
    Ok(u32::try_from(body.len())?.to_be_bytes())
}
