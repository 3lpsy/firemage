use super::ustar::Archive;
use std::collections::BTreeMap;

use anyhow::{Result, ensure};
use bytes::Bytes;
use serde::{Deserialize, Deserializer, de};
use sha2::{Digest, Sha256};

const MAX_FILES: usize = 4096;
const MAX_BYTES: usize = 128 << 20;
const MAX_MANIFEST: usize = 1 << 20;
// Bounded header, padding and manifest overhead for forge-ci web-bundle-v1.
pub(crate) const MAX_ARCHIVE: usize = 144 << 20;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    version: String,
    build_key: String,
    #[serde(deserialize_with = "inventory")]
    files: BTreeMap<String, Asset>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Asset {
    size: u64,
    sha256: String,
}

fn inventory<'de, D: Deserializer<'de>>(source: D) -> Result<BTreeMap<String, Asset>, D::Error> {
    struct Inventory;
    impl<'de> de::Visitor<'de> for Inventory {
        type Value = BTreeMap<String, Asset>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a bounded inventory of unique web asset paths")
        }

        fn visit_map<M: de::MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
            let mut files = BTreeMap::new();
            while let Some((name, asset)) = map.next_entry()? {
                if files.len() == MAX_FILES || files.insert(name, asset).is_some() {
                    return Err(de::Error::custom("duplicate or excessive web assets"));
                }
            }
            Ok(files)
        }
    }
    source.deserialize_map(Inventory)
}

fn is_asset(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 240
        && !path.contains(['\\', '\0'])
        && path.rsplit('/').next().is_some_and(|s| s.len() <= 100)
        && path.split('/').all(|part| {
            !matches!(
                part,
                "" | "."
                    | ".."
                    | ".git"
                    | ".forgejo"
                    | ".cargo"
                    | "Cargo.toml"
                    | "Cargo.lock"
                    | "build.rs"
            ) && !part.starts_with(".wh.")
                && !part.ends_with(".rs")
                && !part.chars().any(char::is_control)
        })
}

pub(crate) fn decode(bytes: Bytes, version: &str) -> Result<BTreeMap<String, crate::WebAsset>> {
    ensure!(bytes.len() <= MAX_ARCHIVE, "web bundle is too large");
    let mut archive = Archive::new(bytes);
    let manifest: Manifest = serde_json::from_slice(&archive.file("bundle.json", MAX_MANIFEST)?)?;
    ensure!(
        manifest.schema == 2
            && manifest.version == version
            && manifest
                .build_key
                .strip_prefix("sha256:")
                .is_some_and(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))
            && manifest.files.contains_key("index.html"),
        "unsupported web bundle manifest"
    );
    let mut public = BTreeMap::new();
    let mut total = 0u64;
    for (name, info) in manifest.files {
        ensure!(is_asset(&name), "invalid public asset path");
        total = total
            .checked_add(info.size)
            .filter(|v| *v <= MAX_BYTES as u64)
            .ok_or_else(|| anyhow::anyhow!("web bundle is too large"))?;
        let asset = archive.file(&format!("files/{name}"), usize::try_from(info.size)?)?;
        ensure!(asset.len() as u64 == info.size, "wrong web asset size");
        ensure!(
            format!("sha256:{}", hex::encode(Sha256::digest(&asset))) == info.sha256,
            "web asset checksum mismatch"
        );
        public.insert(
            name,
            crate::WebAsset {
                body: asset,
                etag: format!("\"{}\"", &info.sha256[7..]),
            },
        );
    }
    archive.finish()?;
    Ok(public)
}
