use crate::{
    curve::Curve,
    dh,
    framing::Transport,
    wire::{MAX_HOST, Reader, mpint, string},
};
use anyhow::{Result, ensure};
use sha2::{Digest, Sha256, Sha512};
use tokio::io::{AsyncRead, AsyncWrite};
use zeroize::Zeroizing;

pub(crate) struct Exchange {
    pub(crate) host: Vec<u8>,
    pub(crate) signature: Vec<u8>,
    pub(crate) secret: Zeroizing<Vec<u8>>,
    pub(crate) hash: Vec<u8>,
    pub(crate) sha512: bool,
}
impl Exchange {
    pub(crate) fn derive(&self, letter: u8, count: usize) -> Zeroizing<Vec<u8>> {
        let mut result = Zeroizing::new(Vec::new());
        while result.len() < count {
            let mut input = Zeroizing::new(self.secret.to_vec());
            input.extend_from_slice(&self.hash);
            if result.is_empty() {
                input.push(letter);
                input.extend_from_slice(&self.hash);
            } else {
                input.extend_from_slice(&result);
            }
            let block = Zeroizing::new(digest(self.sha512, &input));
            result.extend_from_slice(&block);
        }
        result.truncate(count);
        result
    }
}
fn digest(sha512: bool, input: &[u8]) -> Vec<u8> {
    if sha512 {
        Sha512::digest(input).to_vec()
    } else {
        Sha256::digest(input).to_vec()
    }
}
pub(crate) async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(
    transport: &mut Transport<S>,
    name: &'static str,
    mut transcript: Vec<u8>,
) -> Result<Exchange> {
    let is_group = name == "diffie-hellman-group-exchange-sha256";
    let mut group_fields = Vec::new();
    let (client, curve, dh_key) = if name.starts_with("diffie-hellman-") {
        let key = if is_group {
            let mut request = vec![34];
            for n in [2048u32, 3072, 8192] {
                request.extend_from_slice(&n.to_be_bytes());
            }
            transport.send_plain(&request).await?;
            let group = transport.expect(31).await?;
            let mut reader = Reader(&group[1..]);
            let p = reader.string()?;
            let g = reader.string()?;
            reader.end()?;
            let key = dh::group(p, g).await?;
            group_fields.extend_from_slice(&request[1..]);
            string(&mut group_fields, p);
            string(&mut group_fields, g);
            key
        } else {
            dh::fixed(name).await?
        };
        let mut public = Vec::new();
        mpint(&mut public, &key.public_key().to_vec());
        (public[4..].to_vec(), None, Some(key))
    } else {
        let (key, public) = Curve::generate(name == "mlkem768x25519-sha256")?;
        (public, Some(key), None)
    };
    let mut init = vec![if is_group { 32 } else { 30 }];
    string(&mut init, &client);
    transport.send_plain(&init).await?;
    let reply = transport.expect(if is_group { 33 } else { 31 }).await?;
    let mut reader = Reader(&reply[1..]);
    let host = reader.string()?.to_vec();
    ensure!(host.len() <= MAX_HOST, "SSH host key exceeds size limit");
    let remote = reader.string()?;
    let signature = reader.string()?.to_vec();
    reader.end()?;
    let secret = if let Some(key) = curve {
        key.shared(remote)?
    } else {
        let shared = dh::shared(
            dh_key.ok_or_else(|| anyhow::anyhow!("missing SSH exchange key"))?,
            remote,
        )
        .await?;
        let mut encoded = Zeroizing::new(Vec::new());
        mpint(&mut encoded, &shared);
        encoded
    };
    string(&mut transcript, &host);
    transcript.extend_from_slice(&group_fields);
    string(&mut transcript, &client);
    string(&mut transcript, remote);
    let mut transcript = Zeroizing::new(transcript);
    transcript.extend_from_slice(&secret);
    let sha512 = name.ends_with("sha512");
    let hash = digest(sha512, &transcript);
    Ok(Exchange {
        host,
        signature,
        secret,
        hash,
        sha512,
    })
}
