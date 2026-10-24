use anyhow::{Result, anyhow, ensure};
use openssl::{
    bn::{BigNum, BigNumContext, BigNumRef},
    dh::Dh,
    pkey::Private,
};
use std::sync::{Arc, OnceLock};
use zeroize::Zeroizing;

async fn bounded<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    static WORK: OnceLock<Arc<tokio::sync::Semaphore>> = OnceLock::new();
    let permit = WORK
        .get_or_init(|| Arc::new(tokio::sync::Semaphore::new(4)))
        .clone()
        .try_acquire_owned()
        .map_err(|_| anyhow!("SSH key exchanges are busy; retry shortly"))?;
    tokio::task::spawn_blocking(move || {
        // Cancellation of the caller must not release capacity while OpenSSL still runs.
        let _permit = permit;
        work()
    })
    .await?
}
pub(crate) async fn fixed(name: &'static str) -> Result<Dh<Private>> {
    bounded(move || {
        let p = match name {
            "diffie-hellman-group14-sha256" => BigNum::get_rfc3526_prime_2048()?,
            "diffie-hellman-group15-sha512" => BigNum::get_rfc3526_prime_3072()?,
            "diffie-hellman-group16-sha512" => BigNum::get_rfc3526_prime_4096()?,
            "diffie-hellman-group17-sha512" => BigNum::get_rfc3526_prime_6144()?,
            "diffie-hellman-group18-sha512" => BigNum::get_rfc3526_prime_8192()?,
            _ => anyhow::bail!("unsupported SSH DH group"),
        };
        Ok(Dh::from_pqg(p, None, BigNum::from_u32(2)?)?.generate_key()?)
    })
    .await
}
pub(crate) async fn group(prime: &[u8], generator: &[u8]) -> Result<Dh<Private>> {
    let prime = crate::wire::positive(prime, 1024)?.to_vec();
    let generator = crate::wire::positive(generator, 1024)?.to_vec();
    let bits = prime.len() * 8 - prime[0].leading_zeros() as usize;
    ensure!(
        (2048..=8192).contains(&bits),
        "SSH DH group size exceeds bounds"
    );
    bounded(move || {
        let p = BigNum::from_slice(&prime)?;
        let g = BigNum::from_slice(&generator)?;
        ensure_range(&g, &p)?;
        let group = Dh::from_pqg(p, None, g)?;
        ensure!(group.check_key()?, "SSH DH group failed parameter checks");
        Ok(group.generate_key()?)
    })
    .await
}
fn ensure_range(value: &BigNumRef, prime: &BigNumRef) -> Result<()> {
    let mut last = prime.to_owned()?;
    last.sub_word(1)?;
    ensure!(
        value > BigNum::from_u32(1)?.as_ref() && value < last.as_ref(),
        "SSH DH public value is outside its group"
    );
    Ok(())
}
pub(crate) async fn shared(key: Dh<Private>, remote: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let remote = crate::wire::positive(remote, 1024)?.to_vec();
    bounded(move || {
        let public = BigNum::from_slice(&remote)?;
        ensure_range(&public, key.prime_p())?;
        // The binding's compute_key keeps a group-size buffer when OpenSSL strips leading
        // zeros, shifting one secret in 256; exponentiating directly yields the exact bytes.
        let mut secret_number = BigNum::new()?;
        let mut context = BigNumContext::new()?;
        secret_number.mod_exp(&public, key.private_key(), key.prime_p(), &mut context)?;
        let valid = ensure_range(&secret_number, key.prime_p());
        let secret = Zeroizing::new(secret_number.to_vec());
        secret_number.clear();
        valid?;
        Ok(secret)
    })
    .await
}
