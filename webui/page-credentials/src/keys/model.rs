use serde_json::{Value, json};

#[derive(Clone, PartialEq)]
pub struct KeyDraft {
    pub alias: String,
    pub description: String,
    pub purpose: String,
    pub source: String,
    pub algorithm: String,
    pub csr_subject: String,
    pub key: String,
    pub secret: String,
    pub certificate: String,
    pub certificate_asset: String,
    pub passphrase: String,
    pub manual: bool,
}
impl Default for KeyDraft {
    fn default() -> Self {
        Self {
            alias: String::new(),
            description: String::new(),
            purpose: "ssh_auth".into(),
            source: "upload".into(),
            algorithm: "ed25519".into(),
            csr_subject: String::new(),
            key: String::new(),
            secret: String::new(),
            certificate: String::new(),
            certificate_asset: String::new(),
            passphrase: String::new(),
            manual: false,
        }
    }
}
impl KeyDraft {
    pub fn new(row: Option<&firemage_wire::ManagedIdentity>) -> Self {
        let Some(row) = row else {
            return Self::default();
        };
        Self {
            alias: row.alias.clone(),
            description: row.description.clone(),
            purpose: row.purpose.as_str().to_owned(),
            manual: row.active.unlock_mode == firemage_wire::UnlockMode::Manual,
            ..Self::default()
        }
    }

    pub fn payload(&self) -> Result<Value, String> {
        let source = match self.source.as_str() {
            "generate" => {
                json!({"kind":"generate", "algorithm": self.algorithm, "csr_subject": (!self.csr_subject.is_empty()).then_some(&self.csr_subject)})
            }
            "secret" => json!({"kind":"secret", "name":self.secret}),
            _ => json!({"kind":"upload", "private_key_base64":self.key}),
        };
        let body = json!({"alias": self.alias, "description": self.description, "purpose": self.purpose,
            "unlock_mode": if self.manual && self.source != "generate" { "manual" } else { "managed" }, "source": source,
            "passphrase": (!self.passphrase.is_empty()).then_some(&self.passphrase),
            "certificate_base64": (!self.certificate.is_empty()).then_some(&self.certificate),
            "certificate_asset_id": (!self.certificate_asset.is_empty()).then_some(&self.certificate_asset),
        });
        let input: firemage_wire::IdentityImport =
            serde_json::from_value(body.clone()).map_err(|error| error.to_string())?;
        input.validate().map_err(|error| error.to_string())?;
        Ok(body)
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
