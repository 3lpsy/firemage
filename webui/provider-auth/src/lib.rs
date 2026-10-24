//! Browser session state. No bearer credentials are persisted by the UI.
use dioxus::prelude::*;
use firemage_webui_provider_api::{get, request};
use serde_json::{Value, json};
#[derive(Clone, Copy)]
pub struct Auth {
    pub session: Signal<Value>,
    pub ready: Signal<bool>,
    pub error: Signal<String>,
    revision: Signal<u64>,
}
impl Auth {
    fn replace_session(mut self, session: Value) {
        if *self.session.peek() == session {
            return;
        }
        firemage_webui_provider_api::advance_session();
        let revision = *self.revision.peek();
        self.revision.set(revision.wrapping_add(1));
        self.session.set(session);
    }
    fn apply_refresh(self, revision: u64, mut session: Value) {
        if *self.revision.peek() != revision {
            return;
        }
        if self.session.peek()["user"].is_object() && session["user"].is_null() {
            session["session_expired"] = Value::Bool(true);
        }
        self.replace_session(session);
    }
    pub fn session_revision(self) -> u64 {
        *self.revision.read()
    }
    pub fn is_admin(self) -> bool {
        self.session.read()["user"]["admin"]
            .as_bool()
            .unwrap_or(false)
    }
    pub fn username(self) -> String {
        self.session.read()["user"]["username"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }
    pub fn is_logged_in(self) -> bool {
        self.session.read()["user"].is_object()
    }
    pub fn csrf(self) -> String {
        self.session.read()["csrf_token"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }
    pub async fn login(self, username: String, password: String) -> Result<(), String> {
        let session = request(
            "POST",
            "/v1/browser/login",
            Some(json!({ "username" : username, "password" : password })),
            "",
        )
        .await?;
        self.replace_session(session);
        Ok(())
    }
    pub async fn logout(self) -> Result<(), String> {
        let session = request("POST", "/v1/browser/logout", Some(json!({})), &self.csrf()).await?;
        self.replace_session(session);
        Ok(())
    }
}
pub fn use_auth() -> Auth {
    use_context()
}
pub fn use_auth_provider() -> Auth {
    let mut auth = Auth {
        session: use_signal(|| Value::Null),
        ready: use_signal(|| false),
        error: use_signal(String::new),
        revision: use_signal(|| 0),
    };
    use_context_provider(|| auth);
    let _listener = use_hook(move || {
        std::rc::Rc::new(firemage_webui_provider_api::on_session_expired(move || {
            let mut session = auth.session.peek().clone();
            session["user"] = Value::Null;
            session["csrf_token"] = Value::Null;
            session["session_expired"] = Value::Bool(true);
            auth.replace_session(session);
        }))
    });
    use_future(move || async move {
        let revision = *auth.revision.peek();
        match get("/v1/browser/session").await {
            Ok(session) => auth.apply_refresh(revision, session),
            Err(error) if *auth.revision.peek() == revision => auth.error.set(error),
            Err(_) => {}
        }
        auth.ready.set(true);
        loop {
            gloo_timers::future::TimeoutFuture::new(60_000).await;
            let revision = *auth.revision.peek();
            if let Ok(session) = get("/v1/browser/session").await {
                auth.apply_refresh(revision, session);
            }
        }
    });
    auth
}

pub use firemage_webui_provider_api::is_oidc_failure;

#[cfg(test)]
mod tests;
