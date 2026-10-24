pub const MAX_AGENT_MESSAGE: usize = 256 * 1024;
pub struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> anyhow::Result<Self> {
        anyhow::ensure!(
            bytes.len() <= MAX_AGENT_MESSAGE,
            "SSH agent message exceeds 256 KiB"
        );
        Ok(Self(bytes))
    }
    pub fn byte(&mut self) -> anyhow::Result<u8> {
        let (&byte, rest) = self
            .0
            .split_first()
            .ok_or_else(|| anyhow::anyhow!("truncated SSH agent message"))?;
        self.0 = rest;
        Ok(byte)
    }
    pub fn number(&mut self) -> anyhow::Result<u32> {
        anyhow::ensure!(self.0.len() >= 4, "truncated SSH agent message");
        let value = u32::from_be_bytes(self.0[..4].try_into()?);
        self.0 = &self.0[4..];
        Ok(value)
    }
    pub fn string(&mut self) -> anyhow::Result<&'a [u8]> {
        let len = self.number()? as usize;
        anyhow::ensure!(len <= self.0.len(), "truncated SSH agent string");
        let (value, rest) = self.0.split_at(len);
        self.0 = rest;
        Ok(value)
    }
    pub fn text(&mut self) -> anyhow::Result<&'a str> {
        std::str::from_utf8(self.string()?).map_err(|_| anyhow::anyhow!("invalid SSH agent text"))
    }
    pub fn ensure_end(&self) -> anyhow::Result<()> {
        anyhow::ensure!(self.0.is_empty(), "unexpected trailing SSH agent data");
        Ok(())
    }
}
pub fn write_string(out: &mut Vec<u8>, value: &[u8]) {
    out.extend_from_slice(&(value.len() as u32).to_be_bytes());
    out.extend_from_slice(value);
}
