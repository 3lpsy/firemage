/// Formats a numeric host for an authority while preserving DNS names and draft text.
pub fn authority_host(host: &str) -> String {
    let literal = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host);
    match literal.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V6(address)) => address
            .to_ipv4_mapped()
            .map_or_else(|| format!("[{address}]"), |address| address.to_string()),
        Ok(address) => address.to_string(),
        Err(_) => host.to_owned(),
    }
}
