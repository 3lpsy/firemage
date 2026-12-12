use dioxus::prelude::*;
use firemage_apiclient::ApiClient;
use serde_json::Value;

use crate::{ApiError, WebTransport};

pub type WebApiClient = ApiClient<WebTransport>;

/// Shared browser API context provided above the router.
#[derive(Clone, Copy, Default)]
pub struct ApiContext;

impl ApiContext {
    pub fn new() -> Self {
        Self
    }

    pub fn client(self) -> WebApiClient {
        ApiClient::new(WebTransport::same_origin())
    }

    pub async fn get(self, path: &str) -> Result<Value, String> {
        crate::get(path).await
    }

    pub async fn request(
        self,
        method: &str,
        path: &str,
        body: Option<Value>,
        csrf: &str,
    ) -> Result<Value, String> {
        crate::request(method, path, body, csrf).await
    }

    pub async fn request_if_match(
        self,
        method: &str,
        path: &str,
        body: Option<Value>,
        csrf: &str,
        revision: Option<&str>,
    ) -> Result<Value, String> {
        crate::request_if_match(method, path, body, csrf, revision).await
    }

    pub async fn request_status(
        self,
        method: &str,
        path: &str,
        body: Option<Value>,
        csrf: &str,
        revision: Option<&str>,
    ) -> Result<Value, ApiError> {
        crate::request_status(method, path, body, csrf, revision).await
    }

    pub async fn upload_blob(
        self,
        method: &str,
        path: &str,
        blob: &web_sys::Blob,
        csrf: &str,
    ) -> Result<Value, String> {
        crate::upload_blob(method, path, blob, csrf).await
    }
}

/// Mount above the router so every page and auth hook shares the browser API provider.
#[component]
pub fn ApiProvider(children: Element) -> Element {
    use_context_provider(ApiContext::new);
    rsx! {
        {children}
    }
}

pub fn use_api() -> ApiContext {
    use_context::<ApiContext>()
}
