use super::{lifecycle, state::*};
use anyhow::{Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{os::unix::fs::PermissionsExt, path::Path, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
};

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case", deny_unknown_fields)]
enum Request {
    Status,
    Remove { device: usize },
    Recreate { device: usize },
    RestartOwner,
    ReplaceOwner,
    Connected { device: usize, connected: bool },
    Notify { device: usize, value: Vec<u8> },
    Delay { device: usize, milliseconds: u64 },
}

pub async fn run(address: &str, control: &Path) -> Result<()> {
    ensure!(
        address.starts_with("unix:path="),
        "fixture requires an explicit private Unix bus"
    );
    ensure!(control.is_absolute(), "control path must be absolute");
    let state = State::default();
    let mut connection = lifecycle::connect(address, state.clone()).await?;
    let listener = UnixListener::bind(control)?;
    let mut retired = Vec::new();
    std::fs::set_permissions(control, std::fs::Permissions::from_mode(0o600))?;
    println!(
        "{}",
        json!({"ready": true, "owner": connection.unique_name().map(ToString::to_string)})
    );
    loop {
        let (stream, _) = listener.accept().await?;
        let result = tokio::time::timeout(
            Duration::from_secs(10),
            handle(stream, address, &state, &mut connection, &mut retired),
        )
        .await;
        if let Err(error) = result {
            eprintln!("fixture control timeout: {error}");
        } else if let Ok(Err(error)) = result {
            eprintln!("fixture control failed: {error:#}");
        }
    }
}

async fn handle(
    stream: UnixStream,
    address: &str,
    state: &State,
    connection: &mut zbus::Connection,
    retired: &mut Vec<zbus::Connection>,
) -> Result<()> {
    let (read, mut write) = stream.into_split();
    let mut line = String::new();
    BufReader::new(read.take(8193)).read_line(&mut line).await?;
    let result = async {
        ensure!(
            line.len() <= 8192 && line.ends_with('\n'),
            "invalid control frame"
        );
        let request = serde_json::from_str::<Request>(&line)?;
        execute(request, address, state, connection, retired).await
    }
    .await;
    let reply = match result {
        Ok(value) => value,
        Err(error) => json!({"error": error.to_string()}),
    };
    write.write_all(format!("{reply}\n").as_bytes()).await?;
    Ok(())
}

async fn execute(
    request: Request,
    address: &str,
    state: &State,
    connection: &mut zbus::Connection,
    retired: &mut Vec<zbus::Connection>,
) -> Result<Value> {
    match request {
        Request::Status => {}
        Request::Remove { device } => {
            lifecycle::remove_device(connection, state, index(device)?).await?
        }
        Request::Recreate { device } => {
            let index = index(device)?;
            lifecycle::remove_device(connection, state, index).await?;
            tokio::time::sleep(Duration::from_millis(100)).await;
            lifecycle::add_device(connection.object_server(), state.clone(), index).await?;
        }
        Request::RestartOwner | Request::ReplaceOwner => {
            let visible = state.0.lock().unwrap().visible;
            if matches!(request, Request::ReplaceOwner) {
                ensure!(retired.len() < 4, "retired owner limit exceeded");
                connection.release_name("org.bluez").await?;
                retired.push(connection.clone());
            } else {
                connection.clone().close().await?;
            }
            {
                let mut data = state.0.lock().unwrap();
                data.visible = [false; 2];
                data.connected = [false; 2];
                data.discovering = [false; 2];
                data.notifying = [false; 2];
                data.epoch += 1;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            *connection = lifecycle::connect(address, state.clone()).await?;
            for (index, visible) in visible.into_iter().enumerate() {
                if visible {
                    lifecycle::add_device(connection.object_server(), state.clone(), index).await?;
                }
            }
        }
        Request::Connected { device, connected } => {
            let index = index(device)?;
            {
                let mut data = state.0.lock().unwrap();
                data.connected[index] = connected;
                if !connected {
                    data.notifying[index] = false;
                }
            }
            changed(
                connection,
                &device_path(index),
                "org.bluez.Device1",
                vec![
                    ("Connected", zbus::zvariant::Value::from(connected)),
                    ("ServicesResolved", zbus::zvariant::Value::from(connected)),
                ],
            )
            .await?;
        }
        Request::Notify { device, value } => {
            let index = index(device)?;
            ensure!(value.len() <= 512, "notification too large");
            ensure!(state.0.lock().unwrap().visible[index], "device is absent");
            state.0.lock().unwrap().values[index] = value.clone();
            if state.0.lock().unwrap().notifying[index] {
                changed(
                    connection,
                    &characteristic_path(index),
                    "org.bluez.GattCharacteristic1",
                    vec![("Value", zbus::zvariant::Value::from(value))],
                )
                .await?;
            }
        }
        Request::Delay {
            device,
            milliseconds,
        } => {
            ensure!(milliseconds <= 30_000, "delay exceeds limit");
            state.0.lock().unwrap().delay_ms[index(device)?] = milliseconds;
        }
    }
    let mut snapshot = serde_json::to_value(&*state.0.lock().unwrap())?;
    snapshot["owner"] = json!(connection.unique_name().map(ToString::to_string));
    Ok(snapshot)
}

fn index(device: usize) -> Result<usize> {
    if !(1..=2).contains(&device) {
        bail!("device must be 1 or 2");
    }
    Ok(device - 1)
}
