use crate::{AgentConnection, Policy, RequestDecision, write_string};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
};

pub async fn load(stream: &mut UnixStream, input: &crate::KeyLoad) -> anyhow::Result<()> {
    let packet = input.encode()?;
    let response = exchange(stream, &packet).await?;
    anyhow::ensure!(
        response == [6],
        "OpenSSH agent rejected the managed key or destination constraints"
    );
    Ok(())
}
pub async fn serve(
    mut client: UnixStream,
    mut backend: UnixStream,
    policy: Policy,
    rate: std::sync::Arc<tokio::sync::Mutex<tokio::time::Instant>>,
    events: tokio::sync::mpsc::Sender<firemage_identity_worker::Event>,
) -> anyhow::Result<()> {
    let mut connection = AgentConnection::new(policy.clone())?;
    loop {
        let packet =
            tokio::time::timeout(Duration::from_secs(300), read_message(&mut client)).await??;
        let started = std::time::Instant::now();
        {
            let mut next = rate.lock().await;
            tokio::time::sleep_until(*next).await;
            *next = tokio::time::Instant::now() + Duration::from_millis(20);
        }
        let queue_wait_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
        let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())?;
        let decision = connection.authorize(&packet, now);
        let response = match decision {
            Ok(RequestDecision::List) => {
                let mut out = vec![12];
                out.extend(1u32.to_be_bytes());
                write_string(&mut out, &policy.key);
                write_string(&mut out, b"firemage-managed");
                out
            }
            Ok(RequestDecision::Bind) => {
                let response = exchange(&mut backend, &packet).await?;
                anyhow::ensure!(response == [6], "OpenSSH agent rejected session binding");
                let _ = events.try_send(firemage_identity_worker::Event {
                    binding: policy.binding_id.clone(),
                    action: firemage_identity_worker::Action::SessionBind,
                    allowed: true,
                    reason: firemage_identity_worker::Reason::Allowed,
                    remote_user: None,
                    destination_verified: false,
                    require_host_bound: policy.require_host_bound,
                    host_fingerprint: connection.host_fingerprint(),
                    duration_ms: started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                    queue_wait_ms,
                });
                response
            }
            Ok(RequestDecision::Sign(details)) => {
                let response = exchange(&mut backend, &packet).await?;
                let allowed = response.first() == Some(&14);
                let _ = events.try_send(firemage_identity_worker::Event {
                    binding: policy.binding_id.clone(),
                    action: firemage_identity_worker::Action::Sign,
                    allowed,
                    reason: if allowed {
                        firemage_identity_worker::Reason::Allowed
                    } else {
                        firemage_identity_worker::Reason::BackendDenied
                    },
                    remote_user: details.remote_user,
                    destination_verified: details.destination_verified,
                    require_host_bound: policy.require_host_bound,
                    host_fingerprint: connection.host_fingerprint(),
                    duration_ms: started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                    queue_wait_ms,
                });
                response
            }
            Err(error) => {
                if packet.first() == Some(&13) || packet.first() == Some(&27) {
                    let _ = events.try_send(firemage_identity_worker::Event {
                        binding: policy.binding_id.clone(),
                        action: if packet.first() == Some(&13) {
                            firemage_identity_worker::Action::Sign
                        } else {
                            firemage_identity_worker::Action::SessionBind
                        },
                        allowed: false,
                        reason: error
                            .downcast_ref::<firemage_identity_worker::Reason>()
                            .copied()
                            .unwrap_or(firemage_identity_worker::Reason::MalformedRequest),
                        remote_user: None,
                        destination_verified: false,
                        require_host_bound: policy.require_host_bound,
                        host_fingerprint: connection.host_fingerprint(),
                        duration_ms: started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                        queue_wait_ms,
                    });
                }
                vec![5]
            }
        };
        tokio::time::timeout(
            Duration::from_secs(10),
            write_message(&mut client, &response),
        )
        .await??;
    }
}
pub async fn exchange(stream: &mut UnixStream, packet: &[u8]) -> anyhow::Result<Vec<u8>> {
    tokio::time::timeout(Duration::from_secs(10), async {
        write_message(stream, packet).await?;
        read_message(stream).await
    })
    .await
    .map_err(|_| anyhow::anyhow!("OpenSSH agent did not respond within 10 seconds"))?
}
pub async fn read_message(stream: &mut UnixStream) -> anyhow::Result<Vec<u8>> {
    let length = stream.read_u32().await? as usize;
    anyhow::ensure!(
        length > 0 && length <= crate::framing::MAX_AGENT_MESSAGE,
        "SSH agent message exceeds its limit"
    );
    let mut message = vec![0; length];
    stream.read_exact(&mut message).await?;
    Ok(message)
}
pub async fn write_message(stream: &mut UnixStream, message: &[u8]) -> anyhow::Result<()> {
    anyhow::ensure!(
        !message.is_empty() && message.len() <= crate::framing::MAX_AGENT_MESSAGE,
        "SSH agent message exceeds its limit"
    );
    stream.write_u32(message.len() as u32).await?;
    stream.write_all(message).await?;
    Ok(())
}
