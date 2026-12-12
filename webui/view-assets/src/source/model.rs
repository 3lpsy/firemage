use firemage_webui_provider_api::text;
use firemage_wire::OutboundConnection;
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq)]
pub struct SourceForm {
    pub url: String,
    pub original_url: String,
    pub sha256: String,
    pub connection: OutboundConnection,
    pub is_git: bool,
    pub reference_kind: String,
    pub reference_name: String,
    pub submodules: bool,
    pub auth: super::auth_model::AuthForm,
    pub reset_host_key: bool,
}

impl Default for SourceForm {
    fn default() -> Self {
        Self {
            url: String::new(),
            original_url: String::new(),
            sha256: String::new(),
            connection: OutboundConnection::direct(),
            is_git: false,
            reference_kind: "default_branch".into(),
            reference_name: String::new(),
            submodules: false,
            auth: Default::default(),
            reset_host_key: false,
        }
    }
}

impl SourceForm {
    pub fn from_view(value: &Value) -> Result<Self, String> {
        Ok(Self {
            url: text(value, "url"),
            original_url: text(value, "url"),
            sha256: text(value, "sha256"),
            connection: serde_json::from_value(value["connection"].clone())
                .map_err(|error| format!("Could not read source connection: {error}"))?,
            is_git: value["source_kind"] == "git",
            reference_kind: value["git"]["reference"]["kind"]
                .as_str()
                .unwrap_or("default_branch")
                .into(),
            reference_name: value["git"]["reference"]["name"]
                .as_str()
                .or(value["git"]["reference"]["commit"].as_str())
                .unwrap_or_default()
                .into(),
            submodules: value["git"]["submodules"].as_bool().unwrap_or(false),
            auth: super::auth_model::AuthForm::from_view(&value["auth"]),
            reset_host_key: false,
        })
    }

    pub fn body(&self) -> Result<Value, String> {
        let mut value = json!({
            "url": self.url,
            "connection": self.connection,
            "auth": self.auth.body(self.is_git)?,
        });
        if self.is_git {
            let reference = match self.reference_kind.as_str() {
                "default_branch" => json!({"kind": "default_branch"}),
                "commit" => json!({"kind": "commit", "commit": self.reference_name.trim()}),
                kind => json!({"kind": kind, "name": self.reference_name.trim()}),
            };
            value["git"] = json!({"reference": reference, "submodules": self.submodules});
        } else {
            value["sha256"] = json!(optional(&self.sha256));
        }
        Ok(value)
    }

    pub fn update_body(&self, revision: u64) -> Result<Value, String> {
        let mut value = self.body()?;
        value["revision"] = json!(revision);
        value["reset_host_key"] =
            json!(self.reset_host_key && self.auth.ssh && self.auth.host_key_mode == "tofu");
        // The view URL can hide a signed query; null asks the server to retain it.
        if self.url == self.original_url {
            value["url"] = Value::Null;
        }
        Ok(value)
    }
}

pub(super) fn optional(value: &str) -> Option<&str> {
    (!value.trim().is_empty()).then(|| value.trim())
}
