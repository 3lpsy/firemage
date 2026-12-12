/// Install the shared subscriber before Dioxus initializes its logging.
pub fn init() {
    #[cfg(target_arch = "wasm32")]
    web::init();
}

/// Install from the root component after Dioxus initializes its debug panic handler.
pub fn ensure_panic_hook() {
    #[cfg(target_arch = "wasm32")]
    web::ensure_panic_hook();
}

#[cfg(target_arch = "wasm32")]
pub(crate) mod web {
    use crate::errors::{ErrorEvent, ErrorLayer};
    use firemage_webui_provider_rum::{ClientError, ClientErrorKind, report_error};
    use tracing_subscriber::{Layer, layer::SubscriberExt, util::SubscriberInitExt};

    pub(super) fn init() {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| {
            let console = tracing_wasm::WASMLayer::new(
                tracing_wasm::WASMLayerConfigBuilder::new()
                    .set_max_level(tracing::Level::INFO)
                    .build(),
            );
            let _ = tracing_subscriber::registry()
                .with(console)
                .with(
                    ErrorLayer(report).with_filter(tracing_subscriber::filter::LevelFilter::ERROR),
                )
                .try_init();
        });
    }

    pub(super) fn ensure_panic_hook() {
        static INSTALLED: std::sync::Once = std::sync::Once::new();
        INSTALLED.call_once(|| {
            let previous = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                let location = info.location();
                let payload = info.payload();
                let message = payload
                    .downcast_ref::<&str>()
                    .copied()
                    .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                    .unwrap_or("panic");
                report_error(&ClientError {
                    kind: ClientErrorKind::Panic,
                    target: "firemage_webui_logging::panic",
                    file: location.map(|value| value.file()),
                    line: location.map(|value| value.line()),
                    column: location.map(|value| value.column()),
                    message,
                    fields: &serde_json::Map::new(),
                });
                previous(info);
            }));
        });
    }

    fn report(event: &ErrorEvent<'_>) {
        let kind = event
            .fields
            .get("error_kind")
            .and_then(|value| value.as_str());
        report_error(&ClientError {
            kind: ClientErrorKind::from_field(kind),
            target: event.target,
            file: event.file,
            line: event.line,
            column: None,
            message: &event.message,
            fields: &event.fields,
        });
    }
}
