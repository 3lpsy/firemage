use crate::plist::{self, Value};
use anyhow::{Result, ensure};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const MAX_REQUEST: usize = 64 * 1024;
pub const MAX_REPLY: usize = 1024 * 1024;
pub struct Frame {
    pub tag: u32,
    pub value: Value,
}
impl Frame {
    pub async fn read(reader: &mut (impl AsyncRead + Unpin), maximum: usize) -> Result<Self> {
        ensure!(
            (16..=MAX_REPLY).contains(&maximum),
            "invalid usbmuxd frame bound"
        );
        let mut header = [0; 16];
        reader.read_exact(&mut header).await?;
        let word = |offset| u32::from_le_bytes(header[offset..offset + 4].try_into().unwrap());
        let length = usize::try_from(word(0))?;
        ensure!(
            length >= 16 && length <= maximum && word(4) == 1 && word(8) == 8,
            "unsupported usbmuxd frame"
        );
        let mut body = vec![0; length - 16];
        reader.read_exact(&mut body).await?;
        Ok(Self {
            tag: word(12),
            value: plist::parse(&body)?,
        })
    }
    pub async fn write(&self, writer: &mut (impl AsyncWrite + Unpin)) -> Result<()> {
        let body = self.value.xml();
        ensure!(
            body.len() + 16 <= MAX_REPLY,
            "usbmuxd response exceeds limit"
        );
        for word in [(body.len() + 16) as u32, 1, 8, self.tag] {
            writer.write_all(&word.to_le_bytes()).await?;
        }
        writer.write_all(&body).await?;
        writer.flush().await?;
        Ok(())
    }
    pub fn result(tag: u32, number: u32) -> Self {
        Self {
            tag,
            value: Value::dict([
                ("MessageType", Value::String("Result".into())),
                ("Number", Value::Integer(number.into())),
            ]),
        }
    }
}
