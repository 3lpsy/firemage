use crate::wire::{MAX_PACKET, Reader};
use anyhow::{Result, anyhow, ensure};
use ring::rand::{SecureRandom, SystemRandom};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};

pub(crate) const CLIENT_ID: &[u8] = b"SSH-2.0-Firemage_Probe";
pub(crate) struct Transport<S> {
    pub(crate) io: BufReader<S>,
    pub(crate) sequence: u32,
    pub(crate) strict: bool,
}
impl<S: AsyncRead + AsyncWrite + Unpin> Transport<S> {
    pub(crate) fn new(io: S) -> Self {
        Self {
            io: BufReader::new(io),
            sequence: 0,
            strict: false,
        }
    }
    pub(crate) async fn identify(&mut self) -> Result<Vec<u8>> {
        self.io.write_all(CLIENT_ID).await?;
        self.io.write_all(b"\r\n").await?;
        self.io.flush().await?;
        let mut total = 0;
        loop {
            let mut line = Vec::new();
            loop {
                let available = self.io.fill_buf().await?;
                ensure!(
                    !available.is_empty(),
                    "SSH server closed before identification"
                );
                let count = available
                    .iter()
                    .position(|b| *b == b'\n')
                    .map_or(available.len(), |n| n + 1);
                ensure!(
                    line.len() + count <= 255,
                    "SSH identification line exceeds limit"
                );
                line.extend_from_slice(&available[..count]);
                self.io.consume(count);
                if line.last() == Some(&b'\n') {
                    break;
                }
            }
            total += line.len();
            ensure!(
                total <= 8192,
                "SSH server identification preamble exceeds limit"
            );
            if line.starts_with(b"SSH-") {
                ensure!(
                    line.starts_with(b"SSH-2.0-") || line.starts_with(b"SSH-1.99-"),
                    "SSH server does not support version 2"
                );
                line.pop();
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                ensure_identification(&line)?;
                return Ok(line);
            }
        }
    }
    pub(crate) async fn send_plain(&mut self, payload: &[u8]) -> Result<()> {
        ensure!(
            payload.len() < MAX_PACKET - 256,
            "SSH outgoing packet exceeds limit"
        );
        let mut padding = 8 - (payload.len() + 5) % 8;
        if padding < 4 {
            padding += 8;
        }
        let mut packet = Vec::with_capacity(payload.len() + padding + 5);
        packet.extend_from_slice(&((payload.len() + padding + 1) as u32).to_be_bytes());
        packet.push(padding as u8);
        packet.extend_from_slice(payload);
        let start = packet.len();
        packet.resize(start + padding, 0);
        SystemRandom::new()
            .fill(&mut packet[start..])
            .map_err(|_| anyhow!("SSH random source failed"))?;
        self.io.write_all(&packet).await?;
        self.io.flush().await?;
        Ok(())
    }
    pub(crate) async fn read_plain(&mut self) -> Result<Vec<u8>> {
        let length = self.io.read_u32().await? as usize;
        ensure_length(length)?;
        ensure!(
            (length + 4).is_multiple_of(8),
            "invalid SSH packet alignment"
        );
        let mut packet = vec![0; length];
        self.io.read_exact(&mut packet).await?;
        self.advance()?;
        payload(&packet)
    }
    pub(crate) async fn expect(&mut self, kind: u8) -> Result<Vec<u8>> {
        loop {
            let packet = self.read_plain().await?;
            if packet[0] == kind {
                return Ok(packet);
            }
            ensure!(
                !self.strict && is_noise(&packet)?,
                "unexpected SSH key exchange message"
            );
        }
    }
    pub(crate) fn advance(&mut self) -> Result<()> {
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or_else(|| anyhow!("SSH packet sequence exhausted"))?;
        Ok(())
    }
}
pub(crate) fn ensure_identification(line: &[u8]) -> Result<()> {
    let rest = line
        .strip_prefix(b"SSH-2.0-")
        .or_else(|| line.strip_prefix(b"SSH-1.99-"))
        .ok_or_else(|| anyhow!("SSH server does not support version 2"))?;
    let text = std::str::from_utf8(rest)?;
    let software = text.split(' ').next().unwrap_or("");
    ensure!(
        !software.is_empty() && software.bytes().all(|b| (33..=126).contains(&b)),
        "invalid SSH software identification"
    );
    ensure!(
        !text.chars().any(char::is_control),
        "invalid SSH identification comment"
    );
    Ok(())
}
pub(crate) fn ensure_length(length: usize) -> Result<()> {
    ensure!(
        (6..=MAX_PACKET - 4).contains(&length),
        "SSH packet length exceeds bounds"
    );
    Ok(())
}
pub(crate) fn payload(packet: &[u8]) -> Result<Vec<u8>> {
    let padding = *packet.first().ok_or_else(|| anyhow!("empty SSH packet"))? as usize;
    ensure!(
        padding >= 4 && padding + 1 < packet.len(),
        "invalid SSH packet padding"
    );
    Ok(packet[1..packet.len() - padding].to_vec())
}
pub(crate) fn is_noise(packet: &[u8]) -> Result<bool> {
    let mut reader = Reader(packet);
    match reader.byte()? {
        2 => {
            reader.string()?;
        }
        4 => {
            reader.byte()?;
            reader.string()?;
            reader.string()?;
        }
        _ => return Ok(false),
    }
    reader.end()?;
    Ok(true)
}
