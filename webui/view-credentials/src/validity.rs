use firemage_webui_provider_api::timestamp;

pub fn certificate_time(seconds: i64, expiry: bool) -> String {
    if expiry && seconds == i64::MAX {
        return "No expiration".into();
    }
    if !(-8_640_000_000_000..=8_640_000_000_000).contains(&seconds) {
        return "Outside supported date range".into();
    }
    timestamp(&seconds.into())
}

#[cfg(test)]
mod tests;
