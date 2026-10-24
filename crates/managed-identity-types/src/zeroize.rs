use crate::{IdentityCertificateUpdate, IdentityImport, IdentityImportSource, IdentityUnlock};
use zeroize::Zeroize;
fn clear(value: &mut firemage_redact::Secret<String>) {
    let mut text = std::mem::take(value).into_inner();
    text.zeroize();
}
impl Drop for IdentityImportSource {
    fn drop(&mut self) {
        if let Self::Upload { private_key_base64 } = self {
            clear(private_key_base64);
        }
    }
}
impl Drop for IdentityImport {
    fn drop(&mut self) {
        if let Some(value) = &mut self.passphrase {
            clear(value);
        }
    }
}
impl Drop for IdentityUnlock {
    fn drop(&mut self) {
        clear(&mut self.passphrase);
    }
}
impl Drop for IdentityCertificateUpdate {
    fn drop(&mut self) {
        if let Some(value) = &mut self.passphrase {
            clear(value);
        }
    }
}
