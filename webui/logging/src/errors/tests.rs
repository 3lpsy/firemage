use std::sync::Mutex;

use serde_json::json;
use tracing_subscriber::layer::SubscriberExt;

use super::*;

type Observed = (String, Option<String>, Option<u32>, String, Value);
static OBSERVED: Mutex<Vec<Observed>> = Mutex::new(Vec::new());

fn report(event: &ErrorEvent<'_>) {
    OBSERVED.lock().unwrap().push((
        event.target.into(),
        event.file.map(str::to_owned),
        event.line,
        event.message.clone(),
        Value::Object(event.fields.clone()),
    ));
}

#[test]
fn error_sink_carries_the_message_and_fields_of_error_events_only() {
    let subscriber = tracing_subscriber::registry().with(ErrorLayer(report));
    tracing::subscriber::with_default(subscriber, || {
        tracing::info!("ordinary local information");
        tracing::warn!("ordinary local warning");
        tracing::error!(
            error_kind = "server",
            http_status = 500u16,
            http_method = "GET",
            url = "/v1/vms/7/files?inode=2",
            retried = false,
            "VM {} files failed",
            7
        );
    });
    let observed = OBSERVED.lock().unwrap();
    assert_eq!(observed.len(), 1);
    let (target, file, line, message, fields) = &observed[0];
    assert_eq!(target, module_path!());
    assert!(file.as_deref().unwrap().ends_with("errors/tests.rs"));
    assert!(line.is_some());
    assert_eq!(message, "VM 7 files failed");
    assert_eq!(
        fields,
        &json!({
            "error_kind": "server",
            "http_status": 500,
            "http_method": "GET",
            "url": "/v1/vms/7/files?inode=2",
            "retried": false,
        })
    );
}
