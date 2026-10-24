use firemage_webui_provider_api::text;
use serde_json::{Value, json};

/// Upstream proxy form state. `username` is a literal string or `{"secret": name}`; `pem` is the
/// stored inline CA, sent only while no CA secret is selected.
#[derive(Clone, Debug, PartialEq)]
pub struct ProxyDraft {
    pub alias: String,
    pub url: String,
    pub username: Value,
    pub password: String,
    pub ca: String,
    pub pem: String,
    pub dns: firemage_wire::DestinationDns,
    pub udp: bool,
}

impl Default for ProxyDraft {
    fn default() -> Self {
        Self {
            alias: String::new(),
            url: String::new(),
            username: Value::Null,
            password: String::new(),
            ca: String::new(),
            pem: String::new(),
            dns: firemage_wire::DestinationDns::Server,
            udp: false,
        }
    }
}

impl ProxyDraft {
    pub fn new(value: &Value) -> Self {
        Self {
            alias: text(value, "alias"),
            url: text(&value["proxy"], "url"),
            username: value["proxy"]["username"].clone(),
            password: text(&value["proxy"]["password"], "secret"),
            ca: text(value, "ca_secret"),
            pem: text(&value["proxy"], "ca_pem"),
            dns: serde_json::from_value(value["proxy"]["dns"].clone())
                .unwrap_or(firemage_wire::DestinationDns::Server),
            udp: value["proxy"]["udp"].is_object(),
        }
    }

    /// Create/update body without `revision`, validated as the server's input type.
    /// `previous` is the stored alias an edit may keep.
    pub fn input(&self, previous: Option<&str>) -> Result<Value, String> {
        if self.alias.trim().is_empty() {
            return Err("Enter a unique proxy alias.".into());
        }
        firemage_wire::ensure_alias_change("upstream proxy alias", self.alias.trim(), previous)
            .map_err(|e| e.to_string())?;
        let mut proxy = json!({"url": self.url.trim(), "dns":self.dns});
        if self.udp {
            proxy["udp"] = json!({});
        }
        if self.is_username_set() {
            proxy["username"] = self.username.clone();
        }
        if !self.password.is_empty() {
            proxy["password"] = json!({"secret": self.password});
        }
        if self.ca.is_empty() && !self.pem.trim().is_empty() {
            proxy["ca_pem"] = json!(self.pem);
        }
        let ca_secret = (!self.ca.is_empty()).then(|| self.ca.clone());
        let body = json!({"alias": self.alias.trim(), "proxy": proxy, "ca_secret": ca_secret});
        serde_json::from_value::<firemage_wire::UpstreamProxyInput>(body.clone())
            .map_err(|e| e.to_string())?
            .validate()
            .map_err(|e| e.to_string())?;
        Ok(body)
    }

    /// Connection section summary: "HTTPS · proxy.example.com:3129".
    pub fn connection_summary(&self) -> String {
        let url = self.url.trim();
        match url.split_once("://") {
            _ if url.is_empty() => "Not set".into(),
            Some((scheme, rest)) => {
                let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
                format!("{} · {authority}", scheme.to_ascii_uppercase())
            }
            None => url.into(),
        }
    }

    /// Authentication section summary: "Username · Password secret" or "None".
    pub fn authentication_summary(&self) -> String {
        let parts: Vec<&str> = [
            self.is_username_set().then_some("Username"),
            (!self.password.is_empty()).then_some("Password secret"),
        ]
        .into_iter()
        .flatten()
        .collect();
        if parts.is_empty() {
            "None".into()
        } else {
            parts.join(" · ")
        }
    }

    /// Proxy TLS section summary.
    pub fn tls_summary(&self) -> String {
        if !self.ca.is_empty() {
            format!("CA secret · {}", self.ca)
        } else if !self.pem.trim().is_empty() {
            "Existing CA certificates".into()
        } else {
            "System trust".into()
        }
    }

    fn is_username_set(&self) -> bool {
        !self.username.is_null() && self.username.as_str() != Some("")
    }
}

#[cfg(test)]
#[path = "tests/proxy_model_tests.rs"]
mod tests;
