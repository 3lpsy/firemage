use std::io;

pub(super) const HEADER: usize = 16;
pub(super) const MAX_MESSAGES: usize = 1024;
pub(super) const MAX_BYTES: usize = 1024 * 1024;

pub(super) fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub(super) fn aligned(length: usize) -> usize {
    (length + 3) & !3
}

pub(super) fn attribute(message: &mut Vec<u8>, kind: u16, value: &[u8]) {
    let length = 4 + value.len();
    message.extend_from_slice(&(length as u16).to_ne_bytes());
    message.extend_from_slice(&kind.to_ne_bytes());
    message.extend_from_slice(value);
    message.resize(aligned(message.len()), 0);
}

pub(super) fn attributes(mut bytes: &[u8]) -> io::Result<Vec<(u16, &[u8])>> {
    let mut result = Vec::new();
    while !bytes.is_empty() {
        if bytes.len() < 4 {
            return Err(invalid("short network attribute"));
        }
        let length = u16::from_ne_bytes(bytes[..2].try_into().unwrap()) as usize;
        let kind = u16::from_ne_bytes(bytes[2..4].try_into().unwrap()) & 0x3fff;
        if length < 4 || aligned(length) > bytes.len() {
            return Err(invalid("invalid network attribute length"));
        }
        result.push((kind, &bytes[4..length]));
        bytes = &bytes[aligned(length)..];
    }
    Ok(result)
}

pub(super) fn value<'a>(attributes: &[(u16, &'a [u8])], kind: u16) -> io::Result<Option<&'a [u8]>> {
    let mut matches = attributes.iter().filter(|(key, _)| *key == kind);
    let result = matches.next().map(|(_, value)| *value);
    if matches.next().is_some() {
        return Err(invalid("duplicate network attribute"));
    }
    Ok(result)
}

pub(super) fn integer(bytes: &[u8]) -> io::Result<u32> {
    Ok(u32::from_ne_bytes(
        bytes
            .try_into()
            .map_err(|_| invalid("invalid network integer"))?,
    ))
}

pub(super) fn request(kind: u16, flags: u16, sequence: u32, payload: &[u8]) -> Vec<u8> {
    let mut message = Vec::with_capacity(HEADER + payload.len());
    message.extend_from_slice(&((HEADER + payload.len()) as u32).to_ne_bytes());
    message.extend_from_slice(&kind.to_ne_bytes());
    message.extend_from_slice(&flags.to_ne_bytes());
    message.extend_from_slice(&sequence.to_ne_bytes());
    message.extend_from_slice(&0u32.to_ne_bytes());
    message.extend_from_slice(payload);
    message
}

pub(super) struct Reply {
    sequence: u32,
    expected: Option<u16>,
    pub(super) messages: Vec<Vec<u8>>,
    received: usize,
}

impl Reply {
    pub(super) fn new(sequence: u32, expected: Option<u16>) -> Self {
        Self {
            sequence,
            expected,
            messages: Vec::new(),
            received: 0,
        }
    }

    pub(super) fn decode(&mut self, mut bytes: &[u8]) -> io::Result<bool> {
        self.received += bytes.len();
        if self.received > MAX_BYTES {
            return Err(invalid("network response exceeds size limit"));
        }
        let mut complete = false;
        while !bytes.is_empty() {
            if bytes.len() < HEADER {
                return Err(invalid("short network response"));
            }
            let length = integer(&bytes[..4])? as usize;
            if length < HEADER || aligned(length) > bytes.len() {
                return Err(invalid("invalid network response length"));
            }
            let current = &bytes[..length];
            bytes = &bytes[aligned(length)..];
            if integer(&current[8..12])? != self.sequence {
                continue;
            }
            let kind = u16::from_ne_bytes(current[4..6].try_into().unwrap());
            let flags = u16::from_ne_bytes(current[6..8].try_into().unwrap());
            if flags & 0x10 != 0 {
                return Err(invalid("network changed during inspection; retry setup"));
            }
            let payload = &current[HEADER..];
            match kind {
                1 => {} // NLMSG_NOOP
                2 | 3 => {
                    if kind == 2 || !payload.is_empty() {
                        let code = i32::from_ne_bytes(
                            payload
                                .get(..4)
                                .ok_or_else(|| invalid("short network acknowledgement"))?
                                .try_into()
                                .unwrap(),
                        );
                        if code != 0 {
                            let errno = code
                                .checked_neg()
                                .filter(|value| *value > 0)
                                .ok_or_else(|| invalid("invalid network error code"))?;
                            return Err(io::Error::from_raw_os_error(errno));
                        }
                    }
                    if kind == 3 || self.expected.is_none() {
                        complete = true;
                    }
                }
                4 => return Err(invalid("network response overrun")),
                _ if self.expected == Some(kind) => {
                    if complete || self.messages.len() >= MAX_MESSAGES {
                        return Err(invalid("invalid or oversized network dump"));
                    }
                    self.messages.push(payload.to_vec());
                }
                _ => return Err(invalid("unexpected network response type")),
            }
        }
        Ok(complete)
    }
}
