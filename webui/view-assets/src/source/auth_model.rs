use firemage_webui_provider_api::text;
use serde_json::{Map, Value, json};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeaderForm {
    pub name: String,
    pub secret: String,
    pub prefix: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AuthForm {
    pub headers: Vec<HeaderForm>,
    pub basic: bool,
    pub username_secret: String,
    pub password_secret: String,
    pub sigv4: bool,
    pub region: String,
    pub service: String,
    pub access_key_secret: String,
    pub secret_key_secret: String,
    pub session_token_secret: String,
    pub ssh: bool,
    pub ssh_username: String,
    pub private_key_secret: String,
    pub passphrase_secret: String,
    pub host_key_mode: String,
    pub known_hosts: String,
}

impl Default for AuthForm {
    fn default() -> Self {
        Self {
            headers: Vec::new(),
            basic: false,
            username_secret: String::new(),
            password_secret: String::new(),
            sigv4: false,
            region: String::new(),
            service: String::new(),
            access_key_secret: String::new(),
            secret_key_secret: String::new(),
            session_token_secret: String::new(),
            ssh: false,
            ssh_username: "git".into(),
            private_key_secret: String::new(),
            passphrase_secret: String::new(),
            host_key_mode: "tofu".into(),
            known_hosts: String::new(),
        }
    }
}

impl AuthForm {
    pub fn from_view(value: &Value) -> Self {
        Self {
            headers: value["headers"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(name, value)| HeaderForm {
                    name: name.clone(),
                    secret: text(value, "secret"),
                    prefix: text(value, "prefix"),
                })
                .collect(),
            basic: value["basic"].is_object(),
            username_secret: text(&value["basic"], "username_secret"),
            password_secret: text(&value["basic"], "password_secret"),
            sigv4: value["sigv4"].is_object(),
            region: text(&value["sigv4"], "region"),
            service: text(&value["sigv4"], "service"),
            access_key_secret: text(&value["sigv4"], "access_key_secret"),
            secret_key_secret: text(&value["sigv4"], "secret_key_secret"),
            session_token_secret: text(&value["sigv4"], "session_token_secret"),
            ssh: value["ssh"].is_object(),
            ssh_username: value["ssh"]["username"].as_str().unwrap_or("git").into(),
            private_key_secret: text(&value["ssh"], "private_key_secret"),
            passphrase_secret: text(&value["ssh"], "passphrase_secret"),
            host_key_mode: value["ssh"]["host_key"]["mode"]
                .as_str()
                .unwrap_or("tofu")
                .into(),
            known_hosts: text(&value["ssh"]["host_key"], "known_hosts"),
        }
    }

    pub fn body(&self, is_git: bool) -> Result<Value, String> {
        if self.basic && self.sigv4 {
            return Err("Basic and AWS SigV4 both write Authorization. Choose one; custom headers can accompany either.".into());
        }
        let mut headers = Map::new();
        for header in &self.headers {
            let name = header.name.trim().to_ascii_lowercase();
            if name.is_empty() || header.secret.is_empty() {
                return Err("Each custom header needs a name and a value secret.".into());
            }
            if headers
                .insert(
                    name,
                    json!({"secret": header.secret, "prefix": header.prefix}),
                )
                .is_some()
            {
                return Err("Custom header names must be unique, ignoring case.".into());
            }
        }
        let mut value = json!({"headers": headers});
        if self.basic {
            value["basic"] = json!({"username_secret": self.username_secret, "password_secret": self.password_secret});
        }
        if self.sigv4 {
            value["sigv4"] = json!({"region": self.region, "service": self.service,
                "access_key_secret": self.access_key_secret, "secret_key_secret": self.secret_key_secret,
                "session_token_secret": super::model::optional(&self.session_token_secret)});
        }
        // URL imports hide SSH controls but retain their draft for switching back to Git.
        if self.ssh && is_git {
            let mut host_key = json!({"mode": self.host_key_mode});
            if self.host_key_mode == "known_hosts" {
                host_key["known_hosts"] = json!(self.known_hosts);
            }
            value["ssh"] = json!({"username": self.ssh_username, "private_key_secret": self.private_key_secret,
                "passphrase_secret": super::model::optional(&self.passphrase_secret), "host_key": host_key});
        }
        Ok(value)
    }
}
