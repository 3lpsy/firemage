//! The RUM contract's pinned files and the browser SDK pin both bundle builds must agree on.
use crate::tree::Tree;
use sha2::{Digest, Sha256};
use std::io;
use toml::{Table, Value};

/// RUM contract v3 with Firemage's `/v1/` routes; a deliberate change updates every copy and these hashes together.
pub const CONTRACT: &[(&str, &str)] = &[
    (
        "webui/provider-rum/src/rum.js",
        "98299839fc1a82767bdddfc89989f098c9b2c00a7e58a288dc390bc84b277c80",
    ),
    (
        "webui/provider-rum/tests/rum.test.mjs",
        "4b7b2485af8fbffe3ae55d27200873054b0bae6c4b36219efa5b095b30804779",
    ),
    (
        "webui/provider-rum/rum-sdk.toml",
        "e8471d8af2ecfb71d8fe9d3133cf52e0f2d56fde6a27fd34b412c1bbacfb1a3e",
    ),
    (
        "webui/provider-rum/fetch-rum-sdk.sh",
        "b6b6e179508503cfe624f2331e730fcb0c0fc741fae52dc69a8f1d6974d8074f",
    ),
];
pub const SDK_PIN: &str = "webui/provider-rum/rum-sdk.toml";
pub const BUNDLE_SPEC: &str = "ci/internal/native/web-bundle.toml";
const BUNDLE_NAME: &str = "openobserve-rum.js";
const BUNDLE_SIZE: u64 = 177_962;
const BUNDLE_SHA256: &str = "72c8f7bb523c4c5d00273dd0817e583d53b813178c65f4afa8d524d31b2bfb81";

pub fn sha256(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    Sha256::digest(bytes)
        .iter()
        .fold(String::new(), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}

/// Contract files whose bytes differ from their pin.
pub fn changed_contract_files(tree: &Tree) -> io::Result<Vec<&'static str>> {
    let mut changed = Vec::new();
    for (path, pin) in CONTRACT {
        if sha256(&tree.read(path)?) != *pin {
            changed.push(*path);
        }
    }
    Ok(changed)
}

/// Tracked copies of the SDK bundle, by name or by its exact bytes.
pub fn tracked_bundles(tree: &Tree) -> io::Result<Vec<String>> {
    let mut found = Vec::new();
    for path in tree.files() {
        let named = path.rsplit('/').next() == Some(BUNDLE_NAME);
        if named || (tree.size(path)? == BUNDLE_SIZE && sha256(&tree.read(path)?) == BUNDLE_SHA256)
        {
            found.push(path.clone());
        }
    }
    Ok(found)
}

/// The SDK as `webui/provider-rum/rum-sdk.toml` pins it for the local build.
#[derive(Debug, PartialEq, Eq)]
pub struct SdkPin {
    pub package: String,
    pub version: String,
    pub tarball_sha256: String,
    pub bundle_sha256: String,
    pub license_sha256: String,
}

impl SdkPin {
    pub fn local(text: &str) -> Result<Self, String> {
        let document = parse(text)?;
        let field =
            |key: &str| string(document.get(key)).ok_or(format!("rum-sdk.toml lacks {key}"));
        Ok(Self {
            package: field("package")?,
            version: field("version")?,
            tarball_sha256: field("tarball_sha256")?,
            bundle_sha256: field("bundle_sha256")?,
            license_sha256: field("license_sha256")?,
        })
    }

    /// The same pin as the forge-ci bundle spec declares it, at the paths the UI loads.
    pub fn bundled(text: &str, package: &str) -> Result<Self, String> {
        let document = parse(text)?;
        let entries = document
            .get("packages")
            .and_then(Value::as_array)
            .ok_or("web-bundle.toml declares no [[packages]]")?;
        let mut matching = entries
            .iter()
            .filter(|e| e.get("package").and_then(Value::as_str) == Some(package));
        let (Some(entry), None) = (matching.next(), matching.next()) else {
            return Err(format!("web-bundle.toml must pin {package} exactly once"));
        };
        let file = |source: &str, destination: &str| {
            let file = entry.get("files").and_then(|files| files.get(source));
            let field = |key: &str| file.and_then(|file| file.get(key));
            if field("destination").and_then(Value::as_str) != Some(destination) {
                return Err(format!(
                    "web-bundle.toml must place {source} at {destination}"
                ));
            }
            digest(field("sha256")).ok_or(format!("web-bundle.toml lacks {source}'s sha256"))
        };
        Ok(Self {
            package: package.to_owned(),
            version: string(entry.get("version")).ok_or("web-bundle.toml lacks the SDK version")?,
            tarball_sha256: digest(entry.get("tarball_sha256"))
                .ok_or("web-bundle.toml lacks tarball_sha256")?,
            bundle_sha256: file(
                "bundle/openobserve-rum.js",
                "assets/vendor/openobserve-rum.js",
            )?,
            license_sha256: file("LICENSE", "assets/vendor/openobserve-rum-LICENSE")?,
        })
    }
}

fn parse(text: &str) -> Result<Table, String> {
    text.parse()
        .map_err(|error| format!("invalid TOML: {error}"))
}

fn string(value: Option<&Value>) -> Option<String> {
    value?.as_str().map(str::to_owned)
}

fn digest(value: Option<&Value>) -> Option<String> {
    value?.as_str()?.strip_prefix("sha256:").map(str::to_owned)
}
