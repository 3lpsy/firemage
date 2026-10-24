use ssh_key::Error;
use zeroize::Zeroizing;

// OpenSSH writes an mpint; ssh-key 0.6 expects the curve's full scalar width.
pub(crate) fn normalize(value: &[u8], width: usize) -> Result<Zeroizing<Vec<u8>>, Error> {
    if !matches!(width, 32 | 48 | 66) || value.is_empty() || value.len() > width + 1 {
        return Err(Error::FormatEncoding);
    }
    let magnitude = if value.len() == width + 1 {
        if value[0] != 0 || value[1] < 0x80 {
            return Err(Error::FormatEncoding);
        }
        &value[1..]
    } else {
        if value[0] >= 0x80 {
            return Err(Error::FormatEncoding);
        }
        // Retain exact-width zero padding emitted by ssh-key's existing encoder.
        if value.len() != width && value[0] == 0 && (value.len() == 1 || value[1] < 0x80) {
            return Err(Error::FormatEncoding);
        }
        value
    };
    if magnitude.iter().all(|byte| *byte == 0) {
        return Err(Error::FormatEncoding);
    }
    let prefix = usize::from(magnitude.len() == width && magnitude[0] >= 0x80);
    let mut normalized = Zeroizing::new(vec![0; width + prefix]);
    let offset = normalized.len() - magnitude.len();
    normalized[offset..].copy_from_slice(magnitude);
    Ok(normalized)
}
