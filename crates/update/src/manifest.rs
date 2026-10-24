use anyhow::{Context, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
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
    ensure!(
        !value.trim().is_empty(),
        "release signing key is not configured on this host"
    );
    let value = value.trim();
    let bytes = if let Some(pem) = value.strip_prefix("-----BEGIN PUBLIC KEY-----") {
        let body = pem
            .trim()
            .strip_suffix("-----END PUBLIC KEY-----")
            .context("invalid updater public key PEM")?;
        let body: String = body.chars().filter(|c| !c.is_ascii_whitespace()).collect();
        let der = STANDARD
            .decode(body)
            .context("invalid updater public key PEM encoding")?;
        const ED25519_SPKI: &[u8] = &[
            0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
        ];
        ensure!(
            der.len() == 44 && der.starts_with(ED25519_SPKI),
            "updater PEM must contain an Ed25519 public key"
        );
        der[12..].to_vec()
    } else {
        STANDARD
            .decode(value)
            .context("invalid updater public key encoding")?
    };
    bytes
        .try_into()
        .map_err(|_| anyhow::anyhow!("updater public key must contain 32 bytes"))
}
pub fn fingerprint(key: &str) -> anyhow::Result<String> {
    Ok(format!(
        "SHA256:{}",
        STANDARD.encode(Sha256::digest(public_key(key)?))
    ))
}
/// Verify the exact bounded bytes before parsing any release claims.
pub fn verify(bytes: &[u8], signature: &[u8], key: &str) -> anyhow::Result<Manifest> {
    ensure!(
        !bytes.is_empty() && bytes.len() <= MANIFEST_MAX_BYTES,
        "invalid release manifest size"
    );
    ensure!(signature.len() == 64, "invalid release signature length");
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, public_key(key)?)
        .verify(bytes, signature)
        .map_err(|_| anyhow::anyhow!("release signature verification failed"))?;
    let manifest: Manifest =
        serde_json::from_slice(bytes).context("invalid signed release manifest")?;
    manifest.ensure_valid()?;
    Ok(manifest)
}
impl Manifest {
    pub fn ensure_valid(&self) -> anyhow::Result<()> {
        ensure!(
            self.schema_version == 1,
            "unsupported release manifest schema"
        );
        let version = semver::Version::parse(&self.version).context("invalid release version")?;
        ensure!(
            version.pre.is_empty()
                && version.build.is_empty()
                && version.to_string() == self.version,
            "updater requires stable release versions"
        );
        ensure!(
            !self.artifacts.is_empty() && self.artifacts.len() <= 16,
            "invalid artifact count"
        );
        let mut seen = std::collections::HashSet::new();
        for artifact in &self.artifacts {
            ensure!(
                matches!(
                    artifact.component.as_str(),
                    "firemage" | "firemage-guest" | "firemage-hardware-kernel"
                ),
                "unknown release component"
            );
            ensure!(
                artifact.platform == "linux-x86_64",
                "unsupported release platform"
            );
            ensure!(
                seen.insert((&artifact.component, &artifact.platform)),
                "duplicate release artifact"
            );
            ensure!(
                artifact.name == format!("{}-linux-v{}-x86_64", artifact.component, self.version),
                "invalid release artifact name"
            );
            ensure!(
                artifact.size > 0 && artifact.size <= ARTIFACT_MAX_BYTES,
                "invalid artifact length"
            );
            ensure_digest(&artifact.sha256)?;
        }
        if let Some(notes) = &self.notes {
            ensure!(
                notes.name == "CHANGELOG.md" && notes.size <= NOTES_MAX_BYTES,
                "invalid release notes"
            );
            ensure_digest(&notes.sha256)?;
        }
        Ok(())
    }
    pub fn is_newer_than(&self, current: &str) -> anyhow::Result<bool> {
        Ok(semver::Version::parse(&self.version)? > semver::Version::parse(current)?)
    }
    pub fn host_artifact(&self) -> anyhow::Result<&Artifact> {
        ensure!(
            cfg!(all(target_os = "linux", target_arch = "x86_64")),
            "host platform does not support automatic updates"
        );
        self.artifacts
            .iter()
            .find(|a| a.component == "firemage" && a.platform == "linux-x86_64")
            .context("release has no compatible host artifact")
    }
}
pub fn ensure_digest(value: &str) -> anyhow::Result<()> {
    ensure!(
        value.len() == 64
            && value
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "invalid SHA-256 digest"
    );
    Ok(())
}
pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn ensure_content(bytes: &[u8], size: u64, sha256: &str) -> anyhow::Result<()> {
    ensure!(
        bytes.len() as u64 == size && digest(bytes) == sha256,
        "release content length or SHA-256 mismatch"
    );
    Ok(())
}
