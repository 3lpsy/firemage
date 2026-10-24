use super::fixtures::digest;
use serde_json::json;

/// Layers that each add `/etc/layer-<n>`, a config whose diff IDs match, and a manifest,
/// optionally wrapped in an index for this host.
pub(super) struct TestImage {
    pub manifest: Vec<u8>,
    pub config: Vec<u8>,
    pub layers: Vec<Layer>,
    pub index: Option<Vec<u8>>,
}

#[derive(Clone)]
pub(super) struct Layer {
    pub blob: Vec<u8>,
    diff_id: String,
    media_type: &'static str,
}

/// An uncompressed layer adding `/etc/layer-<index>`.
pub(super) fn layer(index: usize, data: &[u8]) -> Layer {
    let mut builder = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_uid(rustix::process::geteuid().as_raw().into());
    header.set_gid(rustix::process::getegid().as_raw().into());
    header.set_size(data.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    builder
        .append_data(&mut header, format!("etc/layer-{index}"), data)
        .unwrap();
    let blob = builder.into_inner().unwrap();
    Layer {
        diff_id: digest(&blob),
        blob,
        media_type: "application/vnd.oci.image.layer.v1.tar",
    }
}

/// The same layer gzip-compressed.
pub(super) fn gzip_layer(index: usize, data: &[u8]) -> Layer {
    use std::io::Write;
    let tar = layer(index, data);
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(&tar.blob).unwrap();
    Layer {
        blob: encoder.finish().unwrap(),
        diff_id: tar.diff_id,
        media_type: "application/vnd.oci.image.layer.v1.tar+gzip",
    }
}

impl TestImage {
    pub fn new(layers: Vec<Layer>, index: bool) -> Self {
        let config = serde_json::to_vec(&json!({
            "architecture": super::super::architecture().unwrap(), "os": "linux",
            "rootfs": {"type": "layers", "diff_ids": layers.iter().map(|l| &l.diff_id).collect::<Vec<_>>()},
            "config": {"Cmd": ["/bin/sh"]}}))
        .unwrap();
        let descriptors: Vec<_> = layers
            .iter()
            .map(|layer| {
                json!({"mediaType": layer.media_type,
                "size": layer.blob.len(), "digest": digest(&layer.blob)})
            })
            .collect();
        let manifest = serde_json::to_vec(&json!({"schemaVersion": 2,
            "config": {"mediaType": "application/vnd.oci.image.config.v1+json",
                "size": config.len(), "digest": digest(&config)},
            "layers": descriptors}))
        .unwrap();
        let index = index.then(|| {
            serde_json::to_vec(&json!({"schemaVersion": 2, "manifests": [
                {"mediaType": "application/vnd.oci.image.manifest.v1+json",
                 "digest": digest(&manifest), "size": manifest.len(),
                 "platform": {"os": "linux", "architecture": super::super::architecture().unwrap()}}]}))
            .unwrap()
        });
        Self {
            manifest,
            config,
            layers,
            index,
        }
    }
    pub fn root(&self) -> &[u8] {
        self.index.as_deref().unwrap_or(&self.manifest)
    }
    pub fn pin(&self) -> String {
        format!("@{}", digest(self.root()))
    }
}
