use anyhow::{Result, ensure};

pub(crate) const MAX_PACKET: usize = 256 * 1024;
pub(crate) const MAX_HOST: usize = 16 * 1024;

pub(crate) struct Reader<'a>(pub(crate) &'a [u8]);
impl<'a> Reader<'a> {
    pub(crate) fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        ensure!(count <= self.0.len(), "truncated SSH message");
        let (value, rest) = self.0.split_at(count);
        self.0 = rest;
        Ok(value)
    }
    pub(crate) fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    pub(crate) fn uint(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into()?))
    }
    pub(crate) fn string(&mut self) -> Result<&'a [u8]> {
        let size = self.uint()? as usize;
        self.take(size)
    }
    pub(crate) fn end(self) -> Result<()> {
        ensure!(self.0.is_empty(), "trailing SSH message data");
        Ok(())
    }
}
pub(crate) fn string(output: &mut Vec<u8>, value: &[u8]) {
    output.extend_from_slice(&(value.len() as u32).to_be_bytes());
    output.extend_from_slice(value);
}
pub(crate) fn mpint(output: &mut Vec<u8>, bytes: &[u8]) {
    let start = bytes.iter().position(|b| *b != 0).unwrap_or(bytes.len());
    let bytes = &bytes[start..];
    let sign = bytes.first().is_some_and(|b| b & 0x80 != 0);
    output.extend_from_slice(&((bytes.len() + usize::from(sign)) as u32).to_be_bytes());
    if sign {
        output.push(0);
    }
    output.extend_from_slice(bytes);
}
pub(crate) fn positive(value: &[u8], max: usize) -> Result<&[u8]> {
    ensure!(
        !value.is_empty() && value.len() <= max + 1,
        "invalid SSH integer size"
    );
    ensure!(value[0] & 0x80 == 0, "negative SSH integer");
    if value[0] == 0 {
        ensure!(
            value.len() > 1 && value[1] & 0x80 != 0,
            "noncanonical SSH integer"
        );
        Ok(&value[1..])
    } else {
        ensure!(value.len() <= max, "SSH integer exceeds limit");
        Ok(value)
    }
}
