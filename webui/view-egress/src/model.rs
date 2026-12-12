mod parse;
mod tunnel;
use parse::{list, port, timeout};
use serde_json::{Value, json};
pub use tunnel::{destination_label, is_unix, set_destination};

#[derive(Clone, PartialEq)]
pub struct Draft {
    pub http: bool,
    pub port: String,
    pub rules: Vec<Value>,
    pub tunnels: Vec<Value>,
    pub socks: Vec<Value>,
    pub socks_enabled: bool,
    original: Value,
}
impl Draft {
    pub fn new(value: &Value) -> Self {
        Self {
            http: value["http"].is_object(),
            port: value["http"]["port"].as_u64().unwrap_or(3128).to_string(),
            rules: value["http"]["rules"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|rule| {
                    let mut rule = rule.clone();
                    rule["_headers"] = json!(
                        rule["headers"]
                            .as_object()
                            .into_iter()
                            .flatten()
                            .map(|(name, value)| json!({"name":name,"value":value}))
                            .collect::<Vec<_>>()
                    );
                    rule
                })
                .collect(),
            tunnels: value["tunnels"].as_array().cloned().unwrap_or_default(),
            socks: value["socks"].as_array().cloned().unwrap_or_default(),
            socks_enabled: value["socks"]
                .as_array()
                .is_some_and(|rules| !rules.is_empty()),
            original: value.clone(),
        }
    }
    pub fn policy(&self) -> Result<Value, String> {
        let mut value = self.spec(&json!({"network": {}}))?["egress"].clone();
        if value.is_null() {
            value = json!({"tunnels": []});
        }
        Ok(value)
    }
    pub fn spec(&self, original: &Value) -> Result<Value, String> {
        let mut spec = original.clone();
        if !self.http && self.tunnels.is_empty() && (!self.socks_enabled || self.socks.is_empty()) {
            spec.as_object_mut()
                .ok_or("Invalid VM definition")?
                .remove("egress");
            return Ok(spec);
        }
        if !original["network"].is_object() {
            return Err("Attach a Firemage-only network before configuring egress.".into());
        }
        let mut egress = self.original.as_object().cloned().unwrap_or_default();
        if self.http {
            let mut http = egress
                .get("http")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            http.insert("port".into(), json!(port(&self.port, "Proxy port")?));
            http.insert(
                "rules".into(),
                json!(self.rules.iter().map(rule).collect::<Result<Vec<_>, _>>()?),
            );
            egress.insert("http".into(), Value::Object(http));
        } else {
            egress.remove("http");
        }
        egress.insert(
            "tunnels".into(),
            json!(
                self.tunnels
                    .iter()
                    .map(tunnel::serialize)
                    .collect::<Result<Vec<_>, _>>()?
            ),
        );
        if !self.socks.is_empty() || self.original.get("socks").is_some() {
            egress.insert(
                "socks".into(),
                json!(
                    self.socks
                        .iter()
                        .filter(|_| self.socks_enabled)
                        .map(crate::socks_rules::serialize)
                        .collect::<Result<Vec<_>, _>>()?
                ),
            );
        }
        spec["egress"] = Value::Object(egress);
        Ok(spec)
    }
}
pub fn string(value: &Value, key: &str) -> String {
    match &value[key] {
        Value::String(value) => value.clone(),
        Value::Number(value) => value.to_string(),
        Value::Array(value) => value
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", "),
        _ => String::new(),
    }
}
pub fn is_deny(rule: &Value) -> bool {
    rule["action"] == "deny"
}
/// Display form of a rule's destination: `https://*.example.com`, `http(s)://host:8443`.
pub fn rule_target(rule: &Value) -> String {
    let scheme = match rule["scheme"].as_str() {
        Some("http") => "http",
        Some("https") => "https",
        _ => "http(s)",
    };
    let port = string(rule, "port");
    let port = if port.is_empty() {
        port
    } else {
        format!(":{port}")
    };
    format!(
        "{scheme}://{}{port}",
        firemage_webui_provider_api::authority_host(&string(rule, "host"))
    )
}
fn rule(value: &Value) -> Result<Value, String> {
    let mut rule = value.clone();
    if string(value, "host").trim().is_empty() {
        return Err("Every HTTP rule needs a host.".into());
    }
    rule["host"] = json!(string(value, "host").trim());
    // An empty port means the scheme default; the policy stores no port at all.
    if string(value, "port").trim().is_empty() {
        rule.as_object_mut()
            .ok_or("HTTP rule must be an object")?
            .remove("port");
    } else {
        rule["port"] = json!(port(&string(value, "port"), "Destination port")?);
    }
    rule["action"] = json!(if is_deny(value) { "deny" } else { "allow" });
    rule["methods"] = json!(
        string(value, "methods")
            .split(',')
            .map(|m| m.trim().to_ascii_uppercase())
            .filter(|m| !m.is_empty())
            .collect::<Vec<_>>()
    );
    rule["allowed_ips"] = list(value, "allowed_ips");
    if !string(value, "path_prefix").starts_with('/') {
        return Err("HTTP path prefixes must start with /.".into());
    }
    if is_deny(value) {
        // Deny rules carry no injection, rewrite or timeout; the draft keeps them in case the action flips back.
        let object = rule.as_object_mut().ok_or("HTTP rule must be an object")?;
        for key in [
            "_headers",
            "headers",
            "signing",
            "client_identity",
            "timeout_secs",
            "upstream",
            "connection",
            "rewrite_host",
            "websocket",
            "_websocket_disabled",
        ] {
            object.remove(key);
        }
        return Ok(rule);
    }
    crate::client_identity::ensure_rule(&rule)?;
    crate::websocket::clean(&mut rule)?;
    match timeout(&string(value, "timeout_secs"))? {
        Some(secs) => rule["timeout_secs"] = json!(secs),
        None => {
            rule.as_object_mut()
                .ok_or("HTTP rule must be an object")?
                .remove("timeout_secs");
        }
    }
    if let Some(headers) = value["_headers"].as_array() {
        let mut values = serde_json::Map::new();
        for header in headers {
            let name = string(header, "name");
            if name.is_empty() {
                return Err("Injected headers need a name.".into());
            }
            ensure_secret(&header["value"], &format!("injected header {name}"))?;
            if values.insert(name, header["value"].clone()).is_some() {
                return Err("Injected header names must be unique.".into());
            }
        }
        rule["headers"] = Value::Object(values);
        rule.as_object_mut()
            .ok_or("HTTP rule must be an object")?
            .remove("_headers");
    }
    if rule["signing"].is_null() {
        rule.as_object_mut()
            .ok_or("HTTP rule must be an object")?
            .remove("signing");
    } else {
        for (name, label) in [
            ("key", "HMAC key"),
            ("access_key", "AWS access key"),
            ("secret_key", "AWS secret key"),
            ("session_token", "AWS session token"),
        ] {
            ensure_secret(&rule["signing"][name], label)?;
        }
        rule["signing"] = clean_optional_sources(&rule["signing"])?;
    }
    Ok(rule)
}
pub fn new_rule() -> Value {
    json!({"action":"allow", "host":"", "port":"", "scheme":"any", "methods":[], "path_prefix":"/", "allowed_ips":[], "timeout_secs":"", "connection":{"route":{"mode":"direct"}}})
}
pub fn new_tunnel() -> Value {
    json!({"name":"", "listen_port":15432, "target_host":"", "target_port":5432, "allowed_ips":[], "connection":{"route":{"mode":"direct"}}})
}

fn clean_optional_sources(value: &Value) -> Result<Value, String> {
    let mut fields = value
        .as_object()
        .cloned()
        .ok_or("Signing must be an object")?;
    for name in ["username", "password", "session_token"] {
        if value[name].is_null() || value[name].as_str() == Some("") {
            fields.remove(name);
        }
    }
    Ok(Value::Object(fields))
}

fn ensure_secret(value: &Value, label: &str) -> Result<(), String> {
    if value.is_object() && value["secret"].as_str().is_none_or(str::is_empty) {
        return Err(format!("Choose a secret for {label}."));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
