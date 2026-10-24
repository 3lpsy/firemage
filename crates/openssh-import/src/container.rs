use ssh_encoding::{Decode, Encode, Reader};
use ssh_key::{Cipher, Error, Kdf, PrivateKey, private::KeypairData};
use zeroize::Zeroizing;

const MAGIC: &[u8] = b"openssh-key-v1\0";

pub(crate) struct Envelope<'a> {
    pub cipher: Cipher,
    pub kdf: Kdf,
    pub private: &'a [u8],
    pub tag: Option<[u8; 16]>,
    public: &'a [u8],
}

impl<'a> Envelope<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        let mut reader = bytes.strip_prefix(MAGIC).ok_or(Error::FormatEncoding)?;
        let cipher = Cipher::decode(&mut reader)?;
        let kdf = Kdf::decode(&mut reader)?;
        if u32::decode(&mut reader)? != 1 {
            return Err(Error::FormatEncoding);
        }
        let public = string(&mut reader)?;
        let private = string(&mut reader)?;
        let tag = if cipher.has_tag() {
            let mut tag = [0; 16];
            reader.read(&mut tag)?;
            Some(tag)
        } else {
            None
        };
        if !reader.is_empty() {
            return Err(Error::FormatEncoding);
        }
        Ok(Self {
            cipher,
            kdf,
            public,
            private,
            tag,
        })
    }

    pub fn decode(&self, plain: &[u8]) -> Result<PrivateKey, Error> {
        let normalized = normalize(plain, self.cipher.block_size())?;
        let mut encoded = Zeroizing::new(Vec::with_capacity(plain.len() + self.public.len() + 128));
        encoded.extend_from_slice(MAGIC);
        Cipher::None.encode(&mut *encoded)?;
        Kdf::None.encode(&mut *encoded)?;
        1u32.encode(&mut *encoded)?;
        self.public.encode(&mut *encoded)?;
        normalized.as_slice().encode(&mut *encoded)?;
        PrivateKey::from_bytes(&encoded)
    }
}

fn normalize(plain: &[u8], block_size: usize) -> Result<Zeroizing<Vec<u8>>, Error> {
    if plain.len().checked_rem(block_size) != Some(0) {
        return Err(Error::FormatEncoding);
    }
    let mut reader = plain;
    if u32::decode(&mut reader)? != u32::decode(&mut reader)? {
        return Err(Error::Crypto);
    }
    let key_start = reader;
    let algorithm = string(&mut reader)?;
    let width = match algorithm {
        b"ecdsa-sha2-nistp256" => Some(32),
        b"ecdsa-sha2-nistp384" => Some(48),
        b"ecdsa-sha2-nistp521" => Some(66),
        _ => None,
    };
    let mut normalized = Zeroizing::new(Vec::with_capacity(plain.len() + 72));
    if let Some(width) = width {
        string(&mut reader)?; // Curve and public point remain unchanged for upstream validation.
        string(&mut reader)?;
        let scalar_start = plain.len() - reader.len();
        let scalar = super::scalar::normalize(string(&mut reader)?, width)?;
        normalized.extend_from_slice(&plain[..scalar_start]);
        scalar.as_slice().encode(&mut *normalized)?;
    } else {
        reader = key_start;
        KeypairData::decode(&mut reader)?;
        normalized.extend_from_slice(&plain[..plain.len() - reader.len()]);
    }
    let comment_start = reader;
    string(&mut reader)?;
    normalized.extend_from_slice(&comment_start[..comment_start.len() - reader.len()]);
    // Check the original padding before replacing it for the unencrypted container's block size.
    if reader.len() >= block_size || reader.iter().enumerate().any(|(i, b)| *b as usize != i + 1) {
        return Err(Error::FormatEncoding);
    }
    let padding = (8 - normalized.len() % 8) % 8;
    normalized.extend((1..=padding).map(|value| value as u8));
    Ok(normalized)
}

fn string<'a>(reader: &mut &'a [u8]) -> Result<&'a [u8], Error> {
    let length = u32::decode(reader)? as usize;
    let (value, rest) = reader
        .split_at_checked(length)
        .ok_or(Error::FormatEncoding)?;
    *reader = rest;
    Ok(value)
}
