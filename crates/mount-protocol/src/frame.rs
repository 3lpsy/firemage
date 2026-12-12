use crate::{MAX_CHUNK, MAX_CONTROL};
use serde::{Serialize, de::DeserializeOwned};
use std::io::{self, Read, Write};

pub(crate) enum Frame {
    Control(Vec<u8>),
    Chunk(Vec<u8>),
    End,
}

pub(crate) fn write_frame(
    writer: &mut impl Write,
    id: u64,
    epoch: u64,
    frame: Frame,
    max_frame: usize,
) -> io::Result<()> {
    let (kind, data) = match frame {
        Frame::Control(data) => (0u8, data),
        Frame::Chunk(data) => (1, data),
        Frame::End => (2, Vec::new()),
    };
    write_payload(writer, id, epoch, kind, &data, max_frame)
}

fn write_payload(
    writer: &mut impl Write,
    id: u64,
    epoch: u64,
    kind: u8,
    data: &[u8],
    max_frame: usize,
) -> io::Result<()> {
    let maximum = if kind == 0 { MAX_CONTROL } else { MAX_CHUNK };
    if data.len() > maximum.min(max_frame) {
        return Err(io::Error::other("mount frame exceeds limit"));
    }
    let mut header = [0; 21];
    header[0] = kind;
    header[1..9].copy_from_slice(&id.to_be_bytes());
    header[9..17].copy_from_slice(&epoch.to_be_bytes());
    header[17..].copy_from_slice(&(data.len() as u32).to_be_bytes());
    writer.write_all(&header)?;
    writer.write_all(data)?;
    writer.flush()
}

pub(crate) fn read_frame(
    reader: &mut impl Read,
    max_frame: usize,
) -> io::Result<(u64, u64, Frame)> {
    read_frame_reusing(reader, max_frame, Vec::new())
}

fn read_frame_reusing(
    reader: &mut impl Read,
    max_frame: usize,
    buffer: Vec<u8>,
) -> io::Result<(u64, u64, Frame)> {
    let mut header = [0u8; 21];
    reader.read_exact(&mut header)?;
    read_body(reader, max_frame, header, buffer)
}

pub(crate) fn read_after_first(
    reader: &mut impl Read,
    max_frame: usize,
    first: u8,
) -> io::Result<(u64, u64, Frame)> {
    let mut header = [0u8; 21];
    header[0] = first;
    reader.read_exact(&mut header[1..])?;
    read_body(reader, max_frame, header, Vec::new())
}

fn read_body(
    reader: &mut impl Read,
    max_frame: usize,
    header: [u8; 21],
    mut data: Vec<u8>,
) -> io::Result<(u64, u64, Frame)> {
    let id = u64::from_be_bytes(header[1..9].try_into().map_err(io::Error::other)?);
    let epoch = u64::from_be_bytes(header[9..17].try_into().map_err(io::Error::other)?);
    let len = u32::from_be_bytes(header[17..21].try_into().map_err(io::Error::other)?) as usize;
    let limit = match header[0] {
        0 => MAX_CONTROL,
        1 => MAX_CHUNK,
        2 => 0,
        _ => return Err(io::Error::other("unknown mount frame")),
    };
    if len > limit.min(max_frame) {
        return Err(io::Error::other("mount frame exceeds limit"));
    }
    data.resize(len, 0);
    reader.read_exact(&mut data)?;
    let frame = match header[0] {
        0 => Frame::Control(data),
        1 => Frame::Chunk(data),
        _ => Frame::End,
    };
    Ok((id, epoch, frame))
}

pub(crate) fn send<T: Serialize>(
    writer: &mut impl Write,
    id: u64,
    epoch: u64,
    value: &T,
    max_frame: usize,
) -> io::Result<()> {
    let data = serde_json::to_vec(value).map_err(io::Error::other)?;
    write_frame(writer, id, epoch, Frame::Control(data), max_frame)
}

pub(crate) fn receive<T: DeserializeOwned>(
    reader: &mut impl Read,
    id: u64,
    epoch: u64,
    max_frame: usize,
) -> io::Result<T> {
    let (got_id, got_epoch, frame) = read_frame(reader, max_frame)?;
    if id != got_id || epoch != got_epoch {
        return Err(io::Error::other("stale or unexpected mount response"));
    }
    match frame {
        Frame::Control(data) => serde_json::from_slice(&data).map_err(io::Error::other),
        _ => Err(io::Error::other("expected mount control frame")),
    }
}

pub(crate) struct ChunkWriter<'a, T> {
    pub stream: &'a mut T,
    pub id: u64,
    pub epoch: u64,
    pub written: u64,
    pub limit: u64,
    pub max_frame: usize,
}
impl<T: Write> Write for ChunkWriter<'_, T> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let len = bytes.len().min(MAX_CHUNK).min(self.max_frame);
        if self
            .written
            .checked_add(len as u64)
            .is_none_or(|v| v > self.limit)
        {
            return Err(io::Error::other("mount transfer exceeds limit"));
        }
        write_payload(
            self.stream,
            self.id,
            self.epoch,
            1,
            &bytes[..len],
            self.max_frame,
        )?;
        self.written += len as u64;
        Ok(len)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

pub(crate) struct ChunkReader<'a, T> {
    pub stream: &'a mut T,
    pub id: u64,
    pub epoch: u64,
    pub pending: io::Cursor<Vec<u8>>,
    pub read: u64,
    pub limit: u64,
    pub max_frame: usize,
    pub ended: bool,
}
impl<T: Read> Read for ChunkReader<'_, T> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        if self.pending.position() < self.pending.get_ref().len() as u64 {
            return self.pending.read(out);
        }
        if self.ended {
            return Ok(0);
        }
        let buffer = std::mem::take(&mut self.pending).into_inner();
        let (id, epoch, frame) = read_frame_reusing(self.stream, self.max_frame, buffer)?;
        if id != self.id || epoch != self.epoch {
            return Err(io::Error::other("stale mount transfer"));
        }
        match frame {
            Frame::End => {
                self.ended = true;
                Ok(0)
            }
            Frame::Chunk(data) => {
                if data.is_empty()
                    || self
                        .read
                        .checked_add(data.len() as u64)
                        .is_none_or(|v| v > self.limit)
                {
                    return Err(io::Error::other("invalid mount chunk length"));
                }
                self.read += data.len() as u64;
                self.pending = io::Cursor::new(data);
                self.pending.read(out)
            }
            _ => Err(io::Error::other("unexpected mount transfer frame")),
        }
    }
}
