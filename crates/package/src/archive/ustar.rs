use anyhow::{Context, Result, ensure};
use bytes::Bytes;

const BLOCK: usize = 512;

/// The packager emits only ordinary ustar files. Slices keep their bodies in the verified archive.
pub(super) struct Archive {
    remaining: Bytes,
}

impl Archive {
    pub(super) fn new(bytes: Bytes) -> Self {
        Self { remaining: bytes }
    }

    pub(super) fn file(&mut self, name: &str, limit: usize) -> Result<Bytes> {
        ensure!(
            self.remaining.len() >= BLOCK,
            "incomplete web bundle header"
        );
        let header = self.remaining.split_to(BLOCK);
        ensure!(
            &header[257..265] == b"ustar\x0000"
                && header[156] == b'0'
                && header[157..257].iter().all(|b| *b == 0),
            "unexpected web bundle entry type"
        );
        let checksum = header
            .iter()
            .enumerate()
            .map(|(index, b)| {
                usize::from(if (148..156).contains(&index) {
                    b' '
                } else {
                    *b
                })
            })
            .sum::<usize>();
        ensure!(
            checksum == octal(&header[148..156])?,
            "invalid web bundle header checksum"
        );

        let prefix = string(&header[345..500])?;
        let basename = string(&header[..100])?;
        let path = if prefix.is_empty() {
            basename.to_owned()
        } else {
            format!("{prefix}/{basename}")
        };
        ensure!(path == name, "unexpected web bundle path");
        let size = octal(&header[124..136])?;
        ensure!(size <= limit, "web bundle entry exceeds its limit");
        let padded = size
            .checked_next_multiple_of(BLOCK)
            .context("web bundle entry overflow")?;
        ensure!(
            padded <= self.remaining.len(),
            "incomplete web bundle entry"
        );
        let block = self.remaining.split_to(padded);
        ensure!(
            block[size..].iter().all(|b| *b == 0),
            "invalid web bundle padding"
        );
        Ok(block.slice(..size))
    }

    pub(super) fn finish(self) -> Result<()> {
        ensure!(
            self.remaining.len() == 2 * BLOCK && self.remaining.iter().all(|b| *b == 0),
            "invalid web bundle end"
        );
        Ok(())
    }
}

fn string(field: &[u8]) -> Result<&str> {
    let length = field.iter().position(|b| *b == 0).unwrap_or(field.len());
    ensure!(
        field[length..].iter().all(|b| *b == 0),
        "invalid web bundle header field"
    );
    Ok(std::str::from_utf8(&field[..length])?)
}

fn octal(field: &[u8]) -> Result<usize> {
    let text = std::str::from_utf8(field)?.trim_matches(['\0', ' ']);
    ensure!(
        !text.is_empty() && text.bytes().all(|c| matches!(c, b'0'..=b'7')),
        "invalid web bundle length"
    );
    Ok(usize::from_str_radix(text, 8)?)
}
