use anyhow::{Result, ensure};
use tokio::io::{AsyncRead, AsyncReadExt};
use zbus::{
    message::Header,
    zvariant::{
        Endian, OwnedValue,
        serialized::{Context, Data},
    },
};

pub struct BusFrame {
    pub data: Data<'static, 'static>,
    body_offset: usize,
}
impl BusFrame {
    pub async fn read(stream: &mut (impl AsyncRead + Unpin)) -> Result<Self> {
        let mut header = [0u8; 16];
        stream.read_exact(&mut header[..1]).await?;
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            stream.read_exact(&mut header[1..]),
        )
        .await??;
        let endian = match header[0] {
            b'l' => Endian::Little,
            b'B' => Endian::Big,
            _ => anyhow::bail!("invalid D-Bus byte order"),
        };
        ensure!(header[3] == 1, "unsupported D-Bus version");
        let words = header.as_chunks::<4>().0;
        let decode = if endian == Endian::Little {
            u32::from_le_bytes
        } else {
            u32::from_be_bytes
        };
        let body = usize::try_from(decode(words[1]))?;
        let fields = usize::try_from(decode(words[3]))?;
        ensure!(
            fields <= 16 * 1024 && body <= 1024 * 1024,
            "D-Bus message exceeds limits"
        );
        let body_offset = (16 + fields + 7) & !7;
        let total = body_offset + body;
        ensure!(total <= 1024 * 1024, "D-Bus message exceeds limit");
        let mut bytes = Vec::from(header);
        bytes.resize(total, 0);
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            stream.read_exact(&mut bytes[16..]),
        )
        .await??;
        let frame = Self {
            data: Data::new(bytes, Context::new_dbus(endian, 0)),
            body_offset,
        };
        let header = frame.header()?;
        ensure!(
            header.unix_fds().unwrap_or(0) == 0 && !header.signature().to_string().contains('h'),
            "D-Bus file descriptor messages are unsupported"
        );
        let data = Data::new(
            &frame.data.bytes()[12..16 + fields],
            Context::new_dbus(endian, 12),
        );
        let (fields, _): (Vec<(u8, OwnedValue)>, _) = data.deserialize()?;
        let mut seen = std::collections::BTreeSet::new();
        ensure!(
            fields
                .iter()
                .all(|(key, _)| (1..=9).contains(key) && seen.insert(*key)),
            "duplicate or unknown D-Bus header field"
        );
        Ok(frame)
    }
    pub fn header(&self) -> Result<Header<'_>> {
        Ok(self.data.deserialize()?.0)
    }
    pub fn body(&self) -> Data<'_, '_> {
        self.data.slice(self.body_offset..)
    }
}
