//! An in-process HTTPS OCI Distribution v2 registry serving one single-layer image built from a
//! gzipped tar layer, with exact SHA-256 content digests and uncompressed `diff_id`.

use super::{Listener, http::read_head, server_config};
use anyhow::Context;
use firemage_test_host::tls::Authority;
use flate2::read::MultiGzDecoder;
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, TcpStream},
    path::Path,
    sync::{Arc, Mutex},
};

const MANIFEST_TYPE: &str = "application/vnd.oci.image.manifest.v1+json";
const CONFIG_TYPE: &str = "application/vnd.oci.image.config.v1+json";
const LAYER_TYPE: &str = "application/vnd.oci.image.layer.v1.tar+gzip";

struct ImageContent {
    repository: String,
    tag: String,
    manifest: Vec<u8>,
    manifest_digest: String,
    config: Vec<u8>,
    config_digest: String,
    layer: Vec<u8>,
    layer_digest: String,
    #[cfg(test)]
    diff_id: String,
}

/// HTTPS OCI registry on loopback backed by a private CA; stops when dropped.
pub struct OciRegistry {
    listener: Listener,
    ca_pem: String,
    content: Arc<ImageContent>,
    requests: Arc<Mutex<Vec<(String, String, u16)>>>,
}

impl OciRegistry {
    /// Reads a `.tar.gz` layer from `path` and serves it as `<repository>:<tag>`.
    pub fn from_tar_gz(repository: &str, tag: &str, path: &Path) -> anyhow::Result<Self> {
        let layer_gz =
            std::fs::read(path).with_context(|| format!("read OCI layer {}", path.display()))?;
        Self::start(repository, tag, layer_gz)
    }

    /// Serves `layer_gz` as a valid OCI image at `<repository>:<tag>` over HTTPS on loopback.
    pub fn start(repository: &str, tag: &str, layer_gz: Vec<u8>) -> anyhow::Result<Self> {
        let authority = Authority::new("oci-fixture-ca")?;
        let leaf = authority.issue(&["127.0.0.1", "localhost"], false)?;
        let tls = server_config(&leaf, None)?;
        let content = Arc::new(build_image(repository, tag, layer_gz)?);
        let requests = Arc::new(Mutex::new(Vec::new()));
        let (served, recorded) = (content.clone(), requests.clone());
        let listener = Listener::spawn((Ipv4Addr::LOCALHOST, 0).into(), move |stream| {
            let _ = serve_tls(stream, tls.clone(), &served, &recorded);
        })?;
        Ok(Self {
            listener,
            ca_pem: authority.certificate_pem(),
            content,
            requests,
        })
    }

    pub fn port(&self) -> u16 {
        self.listener.port()
    }

    /// Image reference suitable for `firemage` (`127.0.0.1:<port>/<repo>:<tag>`).
    pub fn reference(&self) -> String {
        format!(
            "127.0.0.1:{}/{}:{}",
            self.port(),
            self.content.repository,
            self.content.tag
        )
    }

    pub fn ca_pem(&self) -> &str {
        &self.ca_pem
    }

    #[cfg(test)]
    pub fn digests(&self) -> (&str, &str, &str, &str) {
        (
            &self.content.manifest_digest,
            &self.content.config_digest,
            &self.content.layer_digest,
            &self.content.diff_id,
        )
    }

    pub fn requests(&self) -> anyhow::Result<Vec<(String, String, u16)>> {
        self.requests
            .lock()
            .map(|log| log.clone())
            .map_err(|_| anyhow::anyhow!("OCI registry request log is poisoned"))
    }
}

fn build_image(repository: &str, tag: &str, layer: Vec<u8>) -> anyhow::Result<ImageContent> {
    let layer_digest = sha256_digest(&layer);
    let diff_id = gunzip_sha256(&layer)?;
    let arch = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => anyhow::bail!("unsupported host architecture for OCI fixture: {other}"),
    };
    let config = serde_json::to_vec(&json!({
        "architecture": arch,
        "os": "linux",
        "config": {
            "Cmd": ["/bin/sh"],
            "Env": ["PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"],
            "WorkingDir": "/"
        },
        "rootfs": {"type": "layers", "diff_ids": [diff_id]}
    }))?;
    let config_digest = sha256_digest(&config);
    let manifest = serde_json::to_vec(&json!({
        "schemaVersion": 2,
        "mediaType": MANIFEST_TYPE,
        "config": {"mediaType": CONFIG_TYPE, "digest": config_digest, "size": config.len()},
        "layers": [{"mediaType": LAYER_TYPE, "digest": layer_digest, "size": layer.len()}]
    }))?;
    let manifest_digest = sha256_digest(&manifest);
    Ok(ImageContent {
        repository: repository.to_owned(),
        tag: tag.to_owned(),
        manifest,
        manifest_digest,
        config,
        config_digest,
        layer,
        layer_digest,
        #[cfg(test)]
        diff_id,
    })
}

fn sha256_digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn gunzip_sha256(layer_gz: &[u8]) -> anyhow::Result<String> {
    let mut decoder = MultiGzDecoder::new(layer_gz);
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = decoder
            .read(&mut buffer)
            .context("decompress OCI layer for diff_id")?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("sha256:{:x}", hasher.finalize()))
}

fn route<'a>(
    image: &'a ImageContent,
    method: &str,
    path: &str,
) -> (u16, &'static str, Option<&'a str>, &'a [u8]) {
    if !matches!(method, "GET" | "HEAD") {
        return (405, "text/plain", None, b"method not allowed");
    }
    if path == "/v2/" {
        return (200, "application/json", None, b"{}");
    }
    let base = format!("/v2/{}", image.repository);
    let Some(rest) = path.strip_prefix(&base) else {
        return (404, "application/json", None, b"{}");
    };
    if let Some(reference) = rest.strip_prefix("/manifests/")
        && (reference == image.tag || reference == image.manifest_digest)
    {
        return (
            200,
            MANIFEST_TYPE,
            Some(&image.manifest_digest),
            &image.manifest,
        );
    }
    if let Some(digest) = rest.strip_prefix("/blobs/") {
        if digest == image.config_digest {
            return (200, CONFIG_TYPE, Some(&image.config_digest), &image.config);
        }
        if digest == image.layer_digest {
            return (200, LAYER_TYPE, Some(&image.layer_digest), &image.layer);
        }
    }
    (404, "application/json", None, b"{}")
}

fn serve_tls(
    stream: TcpStream,
    config: Arc<ServerConfig>,
    image: &ImageContent,
    recorded: &Mutex<Vec<(String, String, u16)>>,
) -> Option<()> {
    let mut connection = StreamOwned::new(ServerConnection::new(config).ok()?, stream);
    while connection.conn.is_handshaking() {
        connection.conn.complete_io(&mut connection.sock).ok()?;
    }
    let head = read_head(&mut connection)?;
    let mut first = head.split("\r\n").next()?.split_whitespace();
    let method = first.next()?;
    let path = first.next()?.split('?').next()?;
    let (status, content_type, digest, body) = route(image, method, path);
    recorded
        .lock()
        .ok()?
        .push((method.to_owned(), path.to_owned(), status));
    let digest_header = digest.map_or_else(String::new, |digest| {
        format!("Docker-Content-Digest: {digest}\r\n")
    });
    let header = format!(
        "HTTP/1.1 {status} Fixture\r\nDocker-Distribution-Api-Version: registry/2.0\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n{digest_header}Connection: close\r\n\r\n",
        body.len()
    );
    connection.write_all(header.as_bytes()).ok()?;
    if method != "HEAD" {
        connection.write_all(body).ok()?;
    }
    connection.flush().ok()?;
    connection.conn.send_close_notify();
    let _ = connection.conn.complete_io(&mut connection.sock);
    Some(())
}
