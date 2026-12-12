use crate::error::{Failure, Outcome};
use crate::jsonio::digest;
use crate::oracle::{Snapshot, encode, mismatch};
use base64::Engine;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

/// One stored object as the oracle sees it: its body file and lowercase `x-amz-meta-*` headers.
pub struct ObjectView {
    pub path: PathBuf,
    pub metadata: BTreeMap<String, String>,
}

const ENTRY: &str = "x-amz-meta-firemage-entry";
const REFERENCE: &str = "x-amz-meta-firemage-entry-ref";

/// The entry metadata an object carries inline, by digest reference, or the plain-file default.
fn entry(key: &str, item: &ObjectView, objects: &BTreeMap<String, ObjectView>) -> Outcome<Value> {
    if let Some(inline) = item.metadata.get(ENTRY) {
        let raw = base64::engine::general_purpose::STANDARD
            .decode(inline)
            .map_err(|_| Failure::failed(format!("invalid inline object metadata: {key}")))?;
        return Ok(serde_json::from_slice(&raw)?);
    }
    if let Some(sha) = item.metadata.get(REFERENCE) {
        let suffix = format!("/metadata/{sha}");
        let matches: Vec<&ObjectView> = objects
            .iter()
            .filter(|(name, _)| name.ends_with(&suffix))
            .map(|(_, view)| view)
            .collect();
        if matches.len() != 1 || &digest(&matches[0].path)? != sha {
            return Err(Failure::failed("invalid object metadata reference"));
        }
        return Ok(serde_json::from_slice(&fs::read(&matches[0].path)?)?);
    }
    Ok(json!({"kind": {"kind": "file"}, "mode": 0o644, "xattrs": {}}))
}

fn xattr_bytes(value: &Value) -> Outcome<Vec<u8>> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .map(|byte| byte.as_u64().and_then(|byte| u8::try_from(byte).ok()))
        .collect::<Option<Vec<u8>>>()
        .ok_or_else(|| Failure::failed("invalid object xattr bytes"))
}

/// Rebuilds the tree an object listing represents and compares it with `expected`; orphan uploads fail.
pub fn object_oracle(
    objects: &BTreeMap<String, ObjectView>,
    has_uploads: bool,
    expected: &Snapshot,
) -> Outcome<()> {
    let mut actual = Snapshot::new();
    for (key, item) in objects {
        if key.starts_with(".firemage-mount/") {
            continue;
        }
        let entry = entry(key, item, objects)?;
        let kind = entry["kind"]["kind"]
            .as_str()
            .ok_or_else(|| Failure::failed("object metadata lacks its kind"))?
            .to_owned();
        let mut xattrs = Map::new();
        for (name, value) in entry
            .get("xattrs")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            xattrs.insert(name.clone(), json!(encode(&xattr_bytes(value)?)));
        }
        let mut record = json!({"kind": kind, "mode": entry["mode"], "xattrs": xattrs});
        if kind == "file" {
            record["size"] = json!(fs::metadata(&item.path)?.len());
            record["sha256"] = json!(digest(&item.path)?);
        } else if kind == "symlink" {
            record["target"] = json!(encode(&fs::read(&item.path)?));
        }
        let name = key.trim_end_matches('/');
        actual.insert(encode(name.as_bytes()), record);
        let mut parent = name;
        while let Some((directory, _)) = parent.rsplit_once('/') {
            actual
                .entry(encode(directory.as_bytes()))
                .or_insert_with(|| json!({"kind": "directory", "mode": 0o755, "xattrs": {}}));
            parent = directory;
        }
    }
    if &actual != expected {
        return Err(Failure::failed(format!(
            "independent S3 body/metadata oracle: {}",
            mismatch(expected, &actual)
        )));
    }
    if has_uploads {
        return Err(Failure::failed("orphan multipart uploads remain"));
    }
    Ok(())
}
