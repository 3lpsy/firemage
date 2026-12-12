use super::*;
use std::time::Duration;
use tokio::sync::Mutex;

struct SharedAuthorization(Arc<Mutex<()>>);
#[async_trait::async_trait]
impl ConnectionAuthorizer for SharedAuthorization {
    async fn ensure_authorized(&self) -> anyhow::Result<()> {
        let _guard = self.0.lock().await;
        Ok(())
    }
}

#[tokio::test]
async fn authorization_wait_does_not_suspend_the_resource_holder() {
    let resource = Arc::new(Mutex::new(()));
    let client = RoutedClient::new(
        ClientPolicy {
            timeout: Duration::from_secs(2),
            ..Default::default()
        },
        DestinationDns::Server,
        PublicResolver::new(&[]),
        Default::default(),
        Arc::new(crate::NoSecrets),
        Arc::new(SharedAuthorization(resource.clone())),
        None,
    )
    .unwrap();
    let result = client
        .watch(async {
            let _guard = resource.lock().await;
            // The 500 ms authorization check must wait while this operation keeps progressing.
            tokio::time::sleep(Duration::from_millis(650)).await;
            Ok(42)
        })
        .await
        .unwrap();
    assert_eq!(result, 42);
}
