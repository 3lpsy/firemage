use serde_json::Value;

#[cfg(target_arch = "wasm32")]
pub(crate) mod web {
    use wasm_bindgen::prelude::*;
    #[wasm_bindgen(module = "/src/rum.js")]
    extern "C" {
        pub fn rum_start(config: JsValue, bundle_url: &str, options: JsValue);
        pub fn rum_set_user(id: &str);
        pub fn rum_clear_user();
        pub fn rum_report_error(
            kind: &str,
            target: &str,
            message: &str,
            fields: &str,
            file: &str,
            line: u32,
            column: u32,
        ) -> bool;
    }
}

/// Adopt only the session accepted by the existing auth generation guard, including unchanged successful polls.
pub fn apply_session(session: &Value) {
    #[cfg(target_arch = "wasm32")]
    {
        let user = session["user"]["id"]
            .as_str()
            .zip(session["csrf_token"].as_str())
            .filter(|_| session["rum"].is_object());
        if let Some((user, _)) = user {
            web::rum_set_user(user);
            start(&session["rum"]);
        } else {
            clear_user();
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _ = session;
}

/// Routes whose segments are names, not ids; the loader turns ids into `*` on its own.
#[cfg(target_arch = "wasm32")]
const NAMED_ROUTES: &[&str] = &[
    "/v1/secrets/*",
    "/v1/secrets/*/check",
    "/v1/secrets/*/refresh",
    "/v1/secrets/*/source",
    "/v1/networks/*",
    "/v1/networks/*/suggestion",
    "/v1/networks/*/traffic",
    "/v1/kernels/*",
    "/v1/kernels/*/content",
    "/v1/kernels/*/source",
    "/v1/vms/*/shell/sessions/*",
];

#[cfg(target_arch = "wasm32")]
pub(crate) fn start(rum: &Value) {
    let revision = option_env!("FIREMAGE_SOURCE_REVISION")
        .filter(|value| value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit()));
    let options = serde_json::json!({
        "long_lived": ["/v1/vms/*/logs", "/v1/vms/*/vm-logs/stream"],
        "trace_paths": ["/v1/"],
        "error_paths": NAMED_ROUTES,
        "source_revision": revision,
    });
    if let (Ok(config), Ok(options)) = (
        js_sys::JSON::parse(&rum.to_string()),
        js_sys::JSON::parse(&options.to_string()),
    ) {
        web::rum_start(config, "/assets/vendor/openobserve-rum.js", options);
    }
}

/// Deny future collection before an account/session transition; buffered data cannot be recalled.
pub fn clear_user() {
    #[cfg(target_arch = "wasm32")]
    web::rum_clear_user();
}

/// What failed: the app itself, a server answer, the connection, or a panic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientErrorKind {
    Local,
    Server,
    Transport,
    Panic,
}

impl ClientErrorKind {
    /// The kind an event's `error_kind` field names; any other value is a local error.
    pub fn from_field(value: Option<&str>) -> Self {
        match value {
            Some("server") => Self::Server,
            Some("transport") => Self::Transport,
            Some("panic") => Self::Panic,
            _ => Self::Local,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Server => "server",
            Self::Transport => "transport",
            Self::Panic => "panic",
        }
    }
}

/// One application error: its real message and structured fields. The loader redacts credentials before sending.
pub struct ClientError<'a> {
    pub kind: ClientErrorKind,
    pub target: &'a str,
    pub file: Option<&'a str>,
    pub line: Option<u32>,
    pub column: Option<u32>,
    pub message: &'a str,
    pub fields: &'a serde_json::Map<String, Value>,
}

/// Hand an error to the loader, which drops it outside the current opted-in session.
pub fn report_error(error: &ClientError<'_>) {
    #[cfg(target_arch = "wasm32")]
    {
        let fields = serde_json::to_string(error.fields).unwrap_or_default();
        web::rum_report_error(
            error.kind.as_str(),
            error.target,
            error.message,
            &fields,
            error.file.unwrap_or_default(),
            error.line.unwrap_or_default(),
            error.column.unwrap_or_default(),
        );
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _ = error;
}
