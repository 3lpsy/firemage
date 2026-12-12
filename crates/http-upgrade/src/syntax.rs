use anyhow::{Result, ensure};
use hyper::header::HeaderMap;

pub(super) fn is_token(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}
pub(super) fn single<'a>(headers: &'a HeaderMap, name: &str) -> Result<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values
        .next()
        .ok_or_else(|| anyhow::anyhow!("missing WebSocket handshake header"))?
        .to_str()?;
    ensure!(
        values.next().is_none(),
        "duplicate WebSocket handshake header"
    );
    Ok(value)
}
pub(super) fn tokens(headers: &HeaderMap, name: &str) -> Result<Vec<String>> {
    let mut output = Vec::new();
    for value in headers.get_all(name) {
        for token in value.to_str()?.split(',').map(str::trim) {
            ensure!(is_token(token), "invalid WebSocket token list");
            ensure!(
                !output.iter().any(|v| v == token),
                "duplicate WebSocket token"
            );
            output.push(token.to_owned());
        }
    }
    Ok(output)
}
// Delimiters within quoted extension parameters are data, not list boundaries.
pub(super) fn extensions(headers: &HeaderMap) -> Result<Vec<String>> {
    let mut output = Vec::new();
    for value in headers.get_all("sec-websocket-extensions") {
        let value = value.to_str()?;
        let mut quoted = false;
        let mut escaped = false;
        let mut start = 0;
        let mut items = Vec::new();
        for (index, b) in value.bytes().enumerate() {
            if escaped {
                ensure!(
                    b == b'\t' || (32..=126).contains(&b),
                    "invalid extension escape"
                );
                escaped = false;
                continue;
            }
            if quoted && b == b'\\' {
                escaped = true;
                continue;
            }
            if b == b'"' {
                quoted = !quoted;
            }
            if b == b',' && !quoted {
                items.push(&value[start..index]);
                start = index + 1;
            }
        }
        ensure!(!quoted && !escaped, "invalid extension quote");
        items.push(&value[start..]);
        for item in items {
            let (name, params) = item
                .split_once(';')
                .map_or((item, None), |(name, rest)| (name, Some(rest)));
            let name = name.trim();
            ensure!(is_token(name), "invalid extension name");
            if let Some(params) = params {
                validate_params(params)?;
            }
            output.push(name.to_owned());
        }
    }
    Ok(output)
}
fn validate_params(mut text: &str) -> Result<()> {
    let mut names = Vec::new();
    loop {
        text = text.trim_start();
        let end = text.find(['=', ';', ' ', '\t']).unwrap_or(text.len());
        let name = &text[..end];
        ensure!(
            is_token(name) && !names.contains(&name),
            "invalid extension parameter"
        );
        names.push(name);
        text = text[end..].trim_start();
        if let Some(rest) = text.strip_prefix('=') {
            text = rest.trim_start();
            if let Some(rest) = text.strip_prefix('"') {
                let mut escaped = false;
                let mut end = None;
                let mut decoded = String::new();
                for (index, b) in rest.bytes().enumerate() {
                    if escaped {
                        ensure!(
                            b == b'\t' || (32..=126).contains(&b),
                            "invalid extension value"
                        );
                        decoded.push(b as char);
                        escaped = false;
                    } else if b == b'\\' {
                        escaped = true;
                    } else if b == b'"' {
                        end = Some(index);
                        break;
                    } else {
                        decoded.push(b as char);
                    }
                }
                ensure!(is_token(&decoded), "invalid quoted extension token");
                text = &rest[end.ok_or_else(|| anyhow::anyhow!("invalid extension quote"))? + 1..];
            } else {
                let end = text.find([';', ' ', '\t']).unwrap_or(text.len());
                ensure!(is_token(&text[..end]), "invalid extension value");
                text = &text[end..];
            }
        }
        text = text.trim_start();
        if text.is_empty() {
            return Ok(());
        }
        text = text
            .strip_prefix(';')
            .ok_or_else(|| anyhow::anyhow!("invalid extension separator"))?;
    }
}
