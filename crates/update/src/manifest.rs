use base64::{Engine, engine::general_purpose::STANDARD};
use firemage_errors::ExpectedContext;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const MANIFEST_MAX_BYTES: usize = 64 * 1024;
pub const NOTES_MAX_BYTES: u64 = 256 * 1024;
pub const ARTIFACT_MAX_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema_version: u32,
    pub version: String,
    pub artifacts: Vec<Artifact>,
    #[serde(default)]
    pub notes: Option<Notes>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub component: String,
    pub platform: String,
    pub name: String,
    pub size: u64,
    pub sha256: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Notes {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

pub fn public_key(value: &str) -> anyhow::Result<[u8; 32]> {
    if !(!value.trim().is_empty()) {
        return Err(firemage_errors::conflict!(
            "release signing key is not configured on this host"
        ));
    };
    let value = value.trim();
    let bytes = if let Some(pem) = value.strip_prefix("-----BEGIN PUBLIC KEY-----") {
        let body = pem
            .trim()
            .strip_suffix("-----END PUBLIC KEY-----")
            .expected(
                firemage_errors::Kind::Invalid,
                "invalid updater public key PEM",
            )?;
        let body: String = body.chars().filter(|c| !c.is_ascii_whitespace()).collect();
        let der = STANDARD.decode(body).expected(
            firemage_errors::Kind::Invalid,
            "invalid updater public key PEM encoding",
        )?;
        const ED25519_SPKI: &[u8] = &[
            0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
        ];
        if !(der.len() == 44 && der.starts_with(ED25519_SPKI)) {
            return Err(firemage_errors::invalid!(
                "updater PEM must contain an Ed25519 public key"
            ));
        };
        der[12..].to_vec()
    } else {
        STANDARD.decode(value).expected(
            firemage_errors::Kind::Invalid,
            "invalid updater public key encoding",
        )?
    };
    bytes
        .try_into()
        .map_err(|_| firemage_errors::invalid!("updater public key must contain 32 bytes"))
}
pub fn fingerprint(key: &str) -> anyhow::Result<String> {
    Ok(format!(
        "SHA256:{}",
        STANDARD.encode(Sha256::digest(public_key(key)?))
    ))
}
/// Verify the exact bounded bytes before parsing any release claims.
pub fn verify(bytes: &[u8], signature: &[u8], key: &str) -> anyhow::Result<Manifest> {
    if !(!bytes.is_empty() && bytes.len() <= MANIFEST_MAX_BYTES) {
        return Err(firemage_errors::upstream!("invalid release manifest size"));
    };
    if !(signature.len() == 64) {
        return Err(firemage_errors::upstream!(
            "invalid release signature length"
        ));
    };
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, public_key(key)?)
        .verify(bytes, signature)
        .map_err(|_| firemage_errors::upstream!("release signature verification failed"))?;
    let manifest: Manifest = serde_json::from_slice(bytes).expected(
        firemage_errors::Kind::Upstream,
        "invalid signed release manifest",
    )?;
    manifest.ensure_valid()?;
    Ok(manifest)
}
impl Manifest {
    pub fn ensure_valid(&self) -> anyhow::Result<()> {
        if !(self.schema_version == 1) {
            return Err(firemage_errors::upstream!(
                "unsupported release manifest schema"
            ));
        };
        ensure_release_version(&self.version)?;
        if !(!self.artifacts.is_empty() && self.artifacts.len() <= 16) {
            return Err(firemage_errors::upstream!("invalid artifact count"));
        };
        let mut seen = std::collections::HashSet::new();
        for artifact in &self.artifacts {
            if !(matches!(
                artifact.component.as_str(),
                "firemage" | "firemage-guest" | "firemage-hardware-kernel"
            )) {
                return Err(firemage_errors::upstream!("unknown release component"));
            };
            if !(artifact.platform == "linux-x86_64") {
                return Err(firemage_errors::upstream!("unsupported release platform"));
            };
            if !(seen.insert((&artifact.component, &artifact.platform))) {
                return Err(firemage_errors::upstream!("duplicate release artifact"));
            };
            if !(artifact.name == format!("{}-linux-v{}-x86_64", artifact.component, self.version))
            {
                return Err(firemage_errors::upstream!("invalid release artifact name"));
            };
            if !(artifact.size > 0 && artifact.size <= ARTIFACT_MAX_BYTES) {
                return Err(firemage_errors::upstream!("invalid artifact length"));
            };
            ensure_digest(&artifact.sha256)?;
        }
        if let Some(notes) = &self.notes {
            if !(notes.name == "CHANGELOG.md" && notes.size <= NOTES_MAX_BYTES) {
                return Err(firemage_errors::upstream!("invalid release notes"));
            };
            ensure_digest(&notes.sha256)?;
        }
        Ok(())
    }
    pub fn ensure_version(&self, version: &str) -> anyhow::Result<()> {
        if !(self.version == version) {
            return Err(firemage_errors::upstream!(
                "signed manifest version differs from the requested release"
            ));
        };
        Ok(())
    }
    pub fn is_newer_than(&self, current: &str) -> anyhow::Result<bool> {
        Ok(semver::Version::parse(&self.version)? > semver::Version::parse(current)?)
    }
    pub fn host_artifact(&self) -> anyhow::Result<&Artifact> {
        if !(cfg!(all(target_os = "linux", target_arch = "x86_64"))) {
            return Err(firemage_errors::conflict!(
                "host platform does not support automatic updates"
            ));
        };
        self.artifacts
            .iter()
            .find(|a| a.component == "firemage" && a.platform == "linux-x86_64")
            .expected(
                firemage_errors::Kind::Upstream,
                "release has no compatible host artifact",
            )
    }
}
pub fn ensure_digest(value: &str) -> anyhow::Result<()> {
    if !(value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
    {
        return Err(firemage_errors::invalid!("invalid SHA-256 digest"));
    };
    Ok(())
}
pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn ensure_content(bytes: &[u8], size: u64, sha256: &str) -> anyhow::Result<()> {
    if !(bytes.len() as u64 == size && digest(bytes) == sha256) {
        return Err(firemage_errors::upstream!(
            "release content length or SHA-256 mismatch"
        ));
    };
    Ok(())
}

pub fn ensure_release_version(value: &str) -> anyhow::Result<()> {
    let version = semver::Version::parse(value)
        .expected(firemage_errors::Kind::Invalid, "invalid release version")?;
    if !(version.pre.is_empty() && version.build.is_empty() && version.to_string() == value) {
        return Err(firemage_errors::invalid!(
            "updater requires stable release versions"
        ));
    };
    Ok(())
}
