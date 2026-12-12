use dioxus::prelude::*;
use firemage_webui_provider_api::request;
use serde_json::{Value, json};

#[derive(Clone, Copy)]
pub struct Auth {
    pub session: Signal<Value>,
    pub ready: Signal<bool>,
    pub error: Signal<String>,
    pub(crate) revision: Signal<u64>,
    pub(crate) pending_auth: Signal<Option<u64>>,
    // The user whose pages are mounted; it outlives an expired session until sign-in or sign-out.
    pub(crate) mounted: Signal<Value>,
}
impl Auth {
    pub(crate) fn replace_session(mut self, session: Value) {
        if *self.session.peek() == session {
            firemage_webui_provider_rum::apply_session(&session);
            return;
        }
        let changed_identity = {
            let previous = self.session.peek();
            previous["user"]["id"] != session["user"]["id"]
                || previous["csrf_token"] != session["csrf_token"]
                || previous["rum"] != session["rum"]
        };
        if changed_identity {
            firemage_webui_provider_rum::clear_user();
        }
        firemage_webui_provider_api::advance_session();
        if self.is_remount(&session) {
            self.mounted.set(session["user"].clone());
            let revision = *self.revision.peek();
            self.revision.set(revision.wrapping_add(1));
        } else if session["user"].is_object() {
            self.mounted.set(session["user"].clone());
        }
        self.session.set(session.clone());
        firemage_webui_provider_rum::apply_session(&session);
    }
    pub(crate) fn apply_refresh(self, generation: u64, mut session: Value) {
        if self.pending_auth.peek().is_some()
            || firemage_webui_provider_api::session_generation() != generation
        {
            return;
        }
        // A poll while suspended still reports the expiry, so it keeps the pages mounted.
        let was_signed_in =
            self.session.peek()["user"].is_object() || self.mounted.peek().is_object();
        if was_signed_in && session["user"].is_null() {
            session["session_expired"] = Value::Bool(true);
        }
        self.replace_session(session);
    }
    // Only another user or a sign-out drops the pages; an expiry keeps them under the sign-in
    // dialog, and the same user signing back in keeps them as they were.
    fn is_remount(self, session: &Value) -> bool {
        let mounted = self.mounted.peek();
        if session["user"].is_object() {
            mounted["id"] != session["user"]["id"]
        } else {
            !(session["session_expired"] == true && mounted.is_object())
        }
    }
    /// Whether an expired session waits for sign-in over the pages it left mounted.
    pub fn is_suspended(self) -> bool {
        !self.is_logged_in() && self.mounted.read().is_object()
    }
    /// Gives up the suspended pages for the sign-in screen, unsaved changes included.
    pub fn discard_suspended(mut self) {
        if self.is_suspended() {
            self.mounted.set(Value::Null);
            let revision = *self.revision.peek();
            self.revision.set(revision.wrapping_add(1));
        }
    }
    // The signed-in user, or while suspended the one whose pages stay mounted.
    fn user(self) -> Value {
        let session = self.session.read();
        if session["user"].is_object() {
            session["user"].clone()
        } else {
            self.mounted.read().clone()
        }
    }
    pub fn session_revision(self) -> u64 {
        *self.revision.read()
    }
    pub fn is_admin(self) -> bool {
        self.user()["admin"].as_bool().unwrap_or(false)
    }
    pub fn user_id(self) -> String {
        self.user()["id"].as_str().unwrap_or_default().to_owned()
    }
    pub fn username(self) -> String {
        self.user()["username"]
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
        let attempt = self.begin_auth_change();
        let session = request(
            "POST",
            "/v1/browser/login",
            Some(json!({ "username" : username, "password" : password })),
            "",
        )
        .await?;
        attempt.finish()?;
        self.replace_session(session);
        Ok(())
    }
    pub(crate) fn begin_auth_change(mut self) -> AuthAttempt {
        firemage_webui_provider_rum::clear_user();
        firemage_webui_provider_api::advance_session();
        let generation = firemage_webui_provider_api::session_generation();
        self.pending_auth.set(Some(generation));
        AuthAttempt {
            generation,
            pending: self.pending_auth,
        }
    }
    pub async fn logout(self) -> Result<(), String> {
        let attempt = self.begin_auth_change();
        let session = request("POST", "/v1/browser/logout", Some(json!({})), &self.csrf()).await?;
        attempt.finish()?;
        self.replace_session(session);
        Ok(())
    }
}
// Pending auth suppresses poll adoption without remounting the scope that owns the request.
pub(crate) struct AuthAttempt {
    generation: u64,
    pending: Signal<Option<u64>>,
}
impl AuthAttempt {
    fn finish(self) -> Result<(), String> {
        if firemage_webui_provider_api::session_generation() != self.generation {
            return Err("Session changed; retry authentication".into());
        }
        Ok(())
    }
}
impl Drop for AuthAttempt {
    fn drop(&mut self) {
        let is_current = self
            .pending
            .try_peek()
            .is_ok_and(|value| *value == Some(self.generation));
        if is_current && let Ok(mut value) = self.pending.try_write() {
            *value = None;
        }
    }
}
