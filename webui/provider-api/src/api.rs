use super::*;
use firemage_apiclient::{ApiClientError, ApiRequest, Method, Transport};
use serde_json::Value;

pub async fn request(
    method: &str,
    path: &str,
    body: Option<Value>,
    csrf: &str,
) -> Result<Value, String> {
    request_if_match(method, path, body, csrf, None).await
}

pub async fn request_if_match(
    method: &str,
    path: &str,
    body: Option<Value>,
    csrf: &str,
    revision: Option<&str>,
) -> Result<Value, String> {
    Ok(request_status(method, path, body, csrf, revision).await?)
}

/// `request_if_match` keeping the HTTP status, for callers that treat a 409 conflict specially.
pub async fn request_status(
    method: &str,
    path: &str,
    body: Option<Value>,
    csrf: &str,
    revision: Option<&str>,
) -> Result<Value, ApiError> {
    let result = send(method, path, body, csrf, revision).await;
    if let Err(error) = &result {
        error.report(method, path);
    }
    result
}

async fn send(
    method: &str,
    path: &str,
    body: Option<Value>,
    csrf: &str,
    revision: Option<&str>,
) -> Result<Value, ApiError> {
    if !path.starts_with("/v1/") || path.starts_with("//") {
        return Err(ApiError::local("Invalid API path"));
    }
    let method: Method = method
        .parse()
        .map_err(|_| ApiError::local("Invalid HTTP method"))?;
    let mut request = ApiRequest::new(method, path).with_csrf(csrf);
    if let Some(revision) = revision {
        request = request.with_if_match(revision);
    }
    if let Some(body) = body {
        let encoded = serde_json::to_string(&body).map_err(ApiError::local)?;
        request = request.with_body(encoded);
    }
    let generation = session::generation();
    let response = WebTransport::same_origin()
        .send(request)
        .await
        .map_err(|error| map_transport_error(error, generation))?;
    response::decode(
        response.status,
        &response.body,
        path,
        generation,
        notify_session_expired,
    )
}

/// Sends a browser-backed file as the request body without copying it into WASM memory.
pub async fn upload_blob(
    method: &str,
    path: &str,
    blob: &web_sys::Blob,
    csrf: &str,
) -> Result<Value, String> {
    if !path.starts_with("/v1/") || path.starts_with("//") {
        return Err("Invalid API path".into());
    }
    let method_parsed: Method = method.parse().map_err(|_| "Invalid HTTP method")?;
    let generation = session::generation();
    let result = match WebTransport::same_origin()
        .send_blob(method_parsed, path, blob, csrf)
        .await
    {
        Ok(response) => response::decode(
            response.status,
            &response.body,
            path,
            generation,
            notify_session_expired,
        ),
        Err(error) => Err(map_transport_error(error, generation)),
    };
    if let Err(error) = &result {
        error.report(method, path);
    }
    Ok(result?)
}

fn map_transport_error(error: ApiClientError, generation: u64) -> ApiError {
    if !session::is_current(generation) {
        return ApiError::stale();
    }
    match error {
        ApiClientError::Api { status, .. } => ApiError::interrupted(generation, Some(status)),
        ApiClientError::Request(message) => ApiError::local(message),
        _ => ApiError::interrupted(generation, None),
    }
}

/// The file chosen in the `<input type=file>` with this `id`, if any.
pub fn picked_file(id: &str) -> Option<web_sys::File> {
    use wasm_bindgen::JsCast;
    web_sys::window()?
        .document()?
        .get_element_by_id(id)?
        .dyn_into::<web_sys::HtmlInputElement>()
        .ok()?
        .files()?
        .get(0)
}

pub async fn get(path: &str) -> Result<Value, String> {
    request("GET", path, None, "").await
}
pub fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_owned()
}
pub fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}
pub fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

pub fn is_oidc_failure() -> bool {
    web_sys::window()
        .and_then(|window| window.location().search().ok())
        .is_some_and(|query| query.contains("login_error=oidc"))
}

pub fn timestamp(value: &Value) -> String {
    let Some(seconds) = value.as_i64() else {
        return value.as_str().unwrap_or_default().to_owned();
    };
    #[cfg(target_arch = "wasm32")]
    {
        js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(seconds as f64 * 1000.0))
            .to_iso_string()
            .as_string()
            .unwrap_or_default()
            .replace('T', " ")
            .replace(".000Z", " UTC")
    }
    #[cfg(not(target_arch = "wasm32"))]
    seconds.to_string()
}

pub fn notify_session_expired() {
    if let (Some(window), Ok(event)) = (
        web_sys::window(),
        web_sys::Event::new("firemage-session-expired"),
    ) {
        let _ = window.dispatch_event(&event);
    }
}

pub struct SessionListener(pub(crate) wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>);
impl Drop for SessionListener {
    fn drop(&mut self) {
        use wasm_bindgen::JsCast;
        if let Some(window) = web_sys::window() {
            let _ = window.remove_event_listener_with_callback(
                "firemage-session-expired",
                self.0.as_ref().unchecked_ref(),
            );
        }
    }
}
pub fn on_session_expired(mut callback: impl FnMut() + 'static) -> SessionListener {
    use wasm_bindgen::JsCast;
    let listener =
        wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(move |_| callback());
    if let Some(window) = web_sys::window() {
        let _ = window.add_event_listener_with_callback(
            "firemage-session-expired",
            listener.as_ref().unchecked_ref(),
        );
    }
    SessionListener(listener)
}
