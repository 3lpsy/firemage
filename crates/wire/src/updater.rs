use serde::{Deserialize, Serialize};

#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HostUpdateCheck {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostUpdateInstall {
    pub release_id: String,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct HostUpdateStatus {
    pub available: bool,
    pub current_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub releases_url: Option<String>,
    #[serde(default)]
    pub blocked: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_update: Option<HostUpdateJournal>,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct HostUpdateJournal {
    pub version: String,
    pub phase: String,
    pub message: String,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct HostUpdateAccepted {
    pub status: String,
    pub version: String,
}

pub fn ensure_release_version(version: &str) -> anyhow::Result<()> {
    let parts: Vec<_> = version.split('.').collect();
    firemage_errors::ensure_valid!(
        version.len() <= 64
            && parts.len() == 3
            && parts.iter().all(|part| {
                !part.is_empty()
                    && part.bytes().all(|b| b.is_ascii_digit())
                    && (part.len() == 1 || !part.starts_with('0'))
                    && part.parse::<u64>().is_ok()
            }),
        "host updates require an exact stable major.minor.patch version"
    );
    Ok(())
}

#[cfg(test)]
mod tests;
