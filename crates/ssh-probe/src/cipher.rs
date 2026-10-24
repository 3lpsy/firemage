use crate::{
    exchange::Exchange,
    framing::{ensure_length, payload},
};
use anyhow::{Result, anyhow, ensure};
use openssl::symm::{Cipher, Crypter, Mode};
use ring::{aead, hmac};
use tokio::io::{AsyncRead, AsyncReadExt};

pub(crate) enum Opening {
    Chacha(aead::chacha20_poly1305_openssh::OpeningKey),
    Gcm {
        key: Box<aead::LessSafeKey>,
        nonce: [u8; 12],
    },
    Ctr {
        cipher: Crypter,
        mac: hmac::Key,
        tag_len: usize,
        etm: bool,
    },
}
impl Opening {
    pub(crate) fn new(cipher: &str, mac: &str, exchange: &Exchange) -> Result<Self> {
        if cipher == "chacha20-poly1305@openssh.com" {
            let bytes = exchange.derive(b'D', 64);
            return Ok(Self::Chacha(
                aead::chacha20_poly1305_openssh::OpeningKey::new(bytes.as_slice().try_into()?),
            ));
        }
        if cipher == "aes256-gcm@openssh.com" {
            let bytes = exchange.derive(b'D', 32);
            let iv = exchange.derive(b'B', 12);
            let key = aead::UnboundKey::new(&aead::AES_256_GCM, &bytes)
                .map_err(|_| anyhow!("SSH GCM key initialization failed"))?;
            return Ok(Self::Gcm {
                key: Box::new(aead::LessSafeKey::new(key)),
                nonce: iv.as_slice().try_into()?,
            });
        }
        let cipher = match cipher {
            "aes256-ctr" => Cipher::aes_256_ctr(),
            "aes192-ctr" => Cipher::aes_192_ctr(),
            "aes128-ctr" => Cipher::aes_128_ctr(),
            _ => anyhow::bail!("unsupported SSH cipher"),
        };
        let (algorithm, tag_len) = match mac {
            "hmac-sha2-512" | "hmac-sha2-512-etm@openssh.com" => (hmac::HMAC_SHA512, 64),
            "hmac-sha2-256" | "hmac-sha2-256-etm@openssh.com" => (hmac::HMAC_SHA256, 32),
            _ => anyhow::bail!("unsupported SSH MAC"),
        };
        let key = exchange.derive(b'D', cipher.key_len());
        let iv = exchange.derive(b'B', 16);
        let mut cipher = Crypter::new(cipher, Mode::Decrypt, &key, Some(&iv))?;
        cipher.pad(false);
        let mac_key = exchange.derive(b'F', tag_len);
        Ok(Self::Ctr {
            cipher,
            mac: hmac::Key::new(algorithm, &mac_key),
            tag_len,
            etm: mac.contains("-etm@"),
        })
    }
    pub(crate) async fn read<S: AsyncRead + Unpin>(
        &mut self,
        io: &mut S,
        sequence: u32,
    ) -> Result<Vec<u8>> {
        match self {
            Self::Chacha(key) => {
                let mut header = [0; 4];
                io.read_exact(&mut header).await?;
                let length =
                    u32::from_be_bytes(key.decrypt_packet_length(sequence, header)) as usize;
                ensure_length(length)?;
                ensure!(
                    length.is_multiple_of(8),
                    "invalid SSH ChaCha20 packet alignment"
                );
                let mut packet = vec![0; length + 4];
                packet[..4].copy_from_slice(&header);
                io.read_exact(&mut packet[4..]).await?;
                let mut tag = [0; 16];
                io.read_exact(&mut tag).await?;
                let plain = key
                    .open_in_place(sequence, &mut packet, &tag)
                    .map_err(|_| anyhow!("SSH packet authentication failed"))?;
                payload(plain)
            }
            Self::Gcm { key, nonce } => {
                let length = io.read_u32().await? as usize;
                ensure_length(length)?;
                ensure!(
                    length.is_multiple_of(16),
                    "invalid SSH GCM packet alignment"
                );
                let mut packet = vec![0; length + 16];
                io.read_exact(&mut packet).await?;
                let invocation = u64::from_be_bytes(nonce[4..].try_into()?);
                let next = invocation
                    .checked_add(1)
                    .ok_or_else(|| anyhow!("SSH GCM nonce exhausted"))?;
                let plain = key
                    .open_in_place(
                        aead::Nonce::assume_unique_for_key(*nonce),
                        aead::Aad::from((length as u32).to_be_bytes()),
                        &mut packet,
                    )
                    .map_err(|_| anyhow!("SSH packet authentication failed"))?;
                nonce[4..].copy_from_slice(&next.to_be_bytes());
                payload(plain)
            }
            Self::Ctr {
                cipher,
                mac,
                tag_len,
                etm,
            } => {
                let mut first = vec![0; if *etm { 4 } else { 16 }];
                io.read_exact(&mut first).await?;
                if !*etm {
                    first = decrypt(cipher, &first)?;
                }
                let length = u32::from_be_bytes(first[..4].try_into()?) as usize;
                ensure_length(length)?;
                ensure!(
                    (length + if *etm { 0 } else { 4 }).is_multiple_of(16),
                    "invalid SSH CTR packet alignment"
                );
                ensure!(length + 4 >= first.len(), "truncated SSH CTR packet");
                let mut rest = vec![0; length + 4 - first.len()];
                io.read_exact(&mut rest).await?;
                if !*etm {
                    rest = decrypt(cipher, &rest)?;
                }
                first.extend_from_slice(&rest);
                let mut tag = vec![0; *tag_len];
                io.read_exact(&mut tag).await?;
                let mut authenticated = sequence.to_be_bytes().to_vec();
                authenticated.extend_from_slice(&first);
                hmac::verify(mac, &authenticated, &tag)
                    .map_err(|_| anyhow!("SSH packet authentication failed"))?;
                if *etm {
                    payload(&decrypt(cipher, &first[4..])?)
                } else {
                    payload(&first[4..])
                }
            }
        }
    }
}
fn decrypt(cipher: &mut Crypter, input: &[u8]) -> Result<Vec<u8>> {
    let mut out = vec![0; input.len() + 16];
    let count = cipher.update(input, &mut out)?;
    ensure!(
        count == input.len(),
        "SSH CTR cipher returned an incomplete block"
    );
    out.truncate(count);
    Ok(out)
}
