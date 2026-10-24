use flate2::{Decompress, FlushDecompress, Status};

/// Checks every expanded object and delta target before libgit2 can allocate their contents.
pub(crate) fn validate_response(
    response: &[u8],
    operation: &crate::transport::Operation,
) -> anyhow::Result<()> {
    let mut input = response;
    let mut pack = Vec::new();
    while !input.is_empty() {
        anyhow::ensure!(input.len() >= 4, "truncated Git packet");
        let length = usize::from_str_radix(std::str::from_utf8(&input[..4])?, 16)?;
        input = &input[4..];
        if length == 0 {
            continue;
        }
        anyhow::ensure!(
            (4..=65520).contains(&length) && input.len() >= length - 4,
            "invalid Git packet length"
        );
        let (packet, rest) = input.split_at(length - 4);
        input = rest;
        if packet.first() == Some(&1) {
            pack.extend_from_slice(&packet[1..]);
        }
    }
    if pack.is_empty() {
        return Ok(());
    }
    validate_pack(&pack, operation)
}
fn number(input: &[u8], offset: &mut usize) -> anyhow::Result<u64> {
    let mut value = 0u64;
    for shift in (0..63).step_by(7) {
        let byte = *input
            .get(*offset)
            .ok_or_else(|| anyhow::anyhow!("truncated Git delta"))?;
        *offset += 1;
        value |= u64::from(byte & 127) << shift;
        if byte & 128 == 0 {
            return Ok(value);
        }
    }
    anyhow::bail!("Git delta size overflow")
}
fn validate_pack(pack: &[u8], operation: &crate::transport::Operation) -> anyhow::Result<()> {
    let maximum = operation.context.maximum_bytes;
    anyhow::ensure!(
        pack.len() >= 32 && &pack[..4] == b"PACK",
        "invalid Git pack"
    );
    let version = u32::from_be_bytes(pack[4..8].try_into()?);
    let count = u32::from_be_bytes(pack[8..12].try_into()?);
    anyhow::ensure!(
        matches!(version, 2 | 3) && count <= 100_000,
        "Git pack version or object limit"
    );
    let mut offset = 12usize;
    let mut total = 0u64;
    for _ in 0..count {
        operation.ensure_active()?;
        let first = *pack
            .get(offset)
            .ok_or_else(|| anyhow::anyhow!("truncated Git pack"))?;
        offset += 1;
        let kind = (first >> 4) & 7;
        let mut size = u64::from(first & 15);
        let mut shift = 4;
        let mut byte = first;
        while byte & 128 != 0 {
            anyhow::ensure!(shift < 63, "Git object size overflow");
            byte = *pack
                .get(offset)
                .ok_or_else(|| anyhow::anyhow!("truncated Git object"))?;
            offset += 1;
            size |= u64::from(byte & 127) << shift;
            shift += 7;
        }
        anyhow::ensure!(
            size <= maximum && matches!(kind, 1..=4 | 6 | 7),
            "Git object exceeds asset limit"
        );
        if kind == 7 {
            offset = offset
                .checked_add(20)
                .ok_or_else(|| anyhow::anyhow!("Git pack offset overflow"))?;
        }
        if kind == 6 {
            for n in 0..10 {
                byte = *pack
                    .get(offset)
                    .ok_or_else(|| anyhow::anyhow!("truncated Git delta offset"))?;
                offset += 1;
                if byte & 128 == 0 {
                    break;
                }
                anyhow::ensure!(n < 9, "Git delta offset overflow");
            }
        }
        let mut inflater = Decompress::new(true);
        let mut prefix = Vec::new();
        loop {
            anyhow::ensure!(
                std::time::Instant::now() < operation.deadline,
                "Git pack deadline exceeded"
            );
            if inflater.total_out().is_multiple_of(1024 * 1024) {
                operation.ensure_active()?;
            }
            // The inflater may hold the whole object once the input ends; only a pass that makes no
            // progress below proves truncation.
            anyhow::ensure!(offset <= pack.len() - 20, "truncated compressed Git object");
            let mut buffer = [0u8; 8192];
            let before_in = inflater.total_in();
            let before_out = inflater.total_out();
            let status = inflater.decompress(
                &pack[offset..pack.len() - 20],
                &mut buffer,
                FlushDecompress::None,
            )?;
            offset += (inflater.total_in() - before_in) as usize;
            let produced = (inflater.total_out() - before_out) as usize;
            anyhow::ensure!(
                inflater.total_out() <= size,
                "Git object exceeds declared size"
            );
            if prefix.len() < 32 {
                prefix.extend_from_slice(&buffer[..produced.min(32 - prefix.len())]);
            }
            if status == Status::StreamEnd {
                break;
            }
            anyhow::ensure!(
                inflater.total_in() > before_in || produced > 0,
                "invalid compressed Git object"
            );
        }
        anyhow::ensure!(inflater.total_out() == size, "Git object size mismatch");
        if matches!(kind, 6 | 7) {
            let mut cursor = 0;
            let base = number(&prefix, &mut cursor)?;
            let result = number(&prefix, &mut cursor)?;
            anyhow::ensure!(
                base <= maximum && result <= maximum,
                "Git delta exceeds asset limit"
            );
            total = total.saturating_add(result).saturating_add(size);
        } else {
            total = total.saturating_add(size);
        }
        anyhow::ensure!(total <= maximum, "expanded Git pack exceeds asset limit");
    }
    let aggregate = operation
        .pack_expanded
        .fetch_add(total, std::sync::atomic::Ordering::Relaxed)
        .saturating_add(total);
    anyhow::ensure!(
        aggregate <= maximum,
        "expanded Git objects exceed asset limit"
    );
    anyhow::ensure!(
        offset == pack.len() - 20,
        "invalid Git pack trailing content"
    );
    Ok(())
}
