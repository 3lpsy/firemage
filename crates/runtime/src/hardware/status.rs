pub(super) fn combined(
    services: anyhow::Result<Option<&str>>,
    retired: anyhow::Result<()>,
    raw: anyhow::Result<()>,
) -> Option<String> {
    let mut reasons = Vec::new();
    match services {
        Ok(Some(reason)) => reasons.push(reason.to_owned()),
        Err(error) => reasons.push(error.to_string()),
        Ok(None) => {}
    }
    for result in [retired, raw] {
        if let Err(error) = result {
            reasons.push(error.to_string());
        }
    }
    reasons.dedup();
    (!reasons.is_empty()).then(|| {
        reasons
            .join("; ")
            .chars()
            .filter(|c| !c.is_control())
            .scan(0, |size, c| {
                *size += c.len_utf8();
                (*size <= 256).then_some(c)
            })
            .collect()
    })
}

#[cfg(test)]
#[path = "tests/status_tests.rs"]
mod tests;
