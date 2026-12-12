use firemage_cli_support::backend::Backend;
use firemage_cli_support::print;
use std::time::Duration;

pub async fn run(backend: &Backend) -> anyhow::Result<()> {
    let mut scan = backend.start_hardware_discovery().await?;
    let id = scan.id.to_string();
    eprintln!("Bluetooth discovery started; Ctrl-C stops this scan.");
    let stopped = tokio::signal::ctrl_c();
    tokio::pin!(stopped);
    let result = loop {
        if firemage_queries::now().saturating_mul(1000) >= scan.expires_at_ms {
            break Ok(());
        }
        tokio::select! {
            result=&mut stopped => break result.map_err(anyhow::Error::from),
            _=tokio::time::sleep(Duration::from_millis(500)) => {
                match backend.hardware_discovery(&id).await { Ok(value)=>scan=value,Err(error)=>break Err(error) }
            }
        }
    };
    let cancelled = backend.stop_hardware_discovery(&id).await;
    result?;
    cancelled?;
    print(&scan)
}
