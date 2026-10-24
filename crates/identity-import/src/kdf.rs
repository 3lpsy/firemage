use crate::der::{Value, root};
use openssl::{
    hash::MessageDigest,
    pkcs5,
    symm::{Cipher, decrypt},
};
use zeroize::Zeroizing;

const PBES2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 5, 13];
const PBKDF2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 5, 12];
#[derive(Default)]
pub(crate) struct Budget {
    iterations: u64,
}
impl Budget {
    pub(crate) fn add(&mut self, count: u64) -> anyhow::Result<()> {
        anyhow::ensure!(
            (1..=600_000).contains(&count),
            "key protection exceeds the PBKDF2 limit of 600000 iterations; re-export with a lower work factor"
        );
        self.iterations = self
            .iterations
            .checked_add(count * 2)
            .ok_or_else(|| anyhow::anyhow!("key protection work limit exceeded"))?;
        anyhow::ensure!(
            self.iterations <= 2_000_000,
            "combined key protection work exceeds the import limit"
        );
        Ok(())
    }
}
pub(crate) struct Parameters<'a> {
    salt: &'a [u8],
    iterations: usize,
    digest: MessageDigest,
    cipher: Cipher,
    iv: &'a [u8],
}
pub(crate) fn parameters<'a>(
    algorithm: Value<'a>,
    budget: &mut Budget,
) -> anyhow::Result<Parameters<'a>> {
    let algorithm = algorithm.children()?;
    anyhow::ensure!(
        algorithm.len() == 2 && algorithm[0].is_oid(PBES2),
        "unsupported key encryption; re-export as PBES2 with PBKDF2 and AES-CBC"
    );
    let pbes = algorithm[1].children()?;
    anyhow::ensure!(pbes.len() == 2, "invalid PBES2 parameters");
    let kdf = pbes[0].children()?;
    anyhow::ensure!(
        kdf.len() == 2 && kdf[0].is_oid(PBKDF2),
        "unsupported key derivation; re-export with PBKDF2"
    );
    let args = kdf[1].children()?;
    anyhow::ensure!(
        (2..=4).contains(&args.len())
            && args[0].tag == 4
            && (8..=64).contains(&args[0].bytes.len()),
        "unsupported PBKDF2 salt or parameters"
    );
    let iterations = args[1].integer()?;
    budget.add(iterations)?;
    let prf_index = if args.get(2).is_some_and(|value| value.tag == 2) {
        3
    } else {
        2
    };
    let digest = if let Some(prf) = args.get(prf_index) {
        let prf = prf.children()?;
        anyhow::ensure!(!prf.is_empty() && prf.len() <= 2, "invalid PBKDF2 PRF");
        match prf[0].bytes {
            [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 2, 9] => MessageDigest::sha256(),
            [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 2, 10] => MessageDigest::sha384(),
            [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 2, 11] => MessageDigest::sha512(),
            _ => anyhow::bail!("unsupported PBKDF2 digest; re-export with SHA-256 or stronger"),
        }
    } else {
        anyhow::bail!("PBKDF2 using SHA-1 is not supported; re-export with SHA-256");
    };
    let encryption = pbes[1].children()?;
    anyhow::ensure!(
        encryption.len() == 2 && encryption[0].tag == 6 && encryption[1].tag == 4,
        "invalid encryption parameters"
    );
    let cipher = match encryption[0].bytes {
        [0x60, 0x86, 0x48, 1, 0x65, 3, 4, 1, 2] => Cipher::aes_128_cbc(),
        [0x60, 0x86, 0x48, 1, 0x65, 3, 4, 1, 22] => Cipher::aes_192_cbc(),
        [0x60, 0x86, 0x48, 1, 0x65, 3, 4, 1, 42] => Cipher::aes_256_cbc(),
        _ => anyhow::bail!("unsupported key cipher; re-export using AES-CBC"),
    };
    anyhow::ensure!(
        encryption[1].bytes.len() == 16,
        "invalid AES initialization vector"
    );
    if prf_index == 3 {
        anyhow::ensure!(
            args[2].integer()? == cipher.key_len() as u64,
            "PBKDF2 key length does not match its cipher"
        );
    }
    Ok(Parameters {
        salt: args[0].bytes,
        iterations: iterations as usize,
        digest,
        cipher,
        iv: encryption[1].bytes,
    })
}
pub(crate) fn encrypted_pkcs8(bytes: &[u8], budget: &mut Budget) -> anyhow::Result<()> {
    let values = root(bytes)?.children()?;
    anyhow::ensure!(
        values.len() == 2 && values[1].tag == 4,
        "invalid encrypted PKCS#8 container"
    );
    parameters(values[0], budget)?;
    Ok(())
}
pub(crate) fn decrypt_safe(
    algorithm: Value<'_>,
    encrypted: &[u8],
    password: &[u8],
    budget: &mut Budget,
) -> anyhow::Result<Zeroizing<Vec<u8>>> {
    let parameters = parameters(algorithm, budget)?;
    let mut key = Zeroizing::new(vec![0u8; parameters.cipher.key_len()]);
    pkcs5::pbkdf2_hmac(
        password,
        parameters.salt,
        parameters.iterations,
        parameters.digest,
        &mut key,
    )
    .map_err(|_| anyhow::anyhow!("key derivation failed"))?;
    Ok(Zeroizing::new(
        decrypt(parameters.cipher, &key, Some(parameters.iv), encrypted)
            .map_err(|_| anyhow::anyhow!("incorrect passphrase or invalid encrypted bundle"))?,
    ))
}

pub(crate) use crate::kdf_pfx::pkcs12;
