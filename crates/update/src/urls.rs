use url::Url;

pub fn ensure_https(value: &str) -> anyhow::Result<Url> {
    firemage_errors::ensure_valid!(value.len() <= 4096, "updater URL is too long");
    let url = Url::parse(value)?;
    firemage_errors::ensure_valid!(
        url.scheme() == "https"
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none(),
        "updater URLs require HTTPS without credentials or fragments"
    );
    Ok(url)
}
pub fn artifact_url(template: &str, version: &str, artifact: &str) -> anyhow::Result<Url> {
    let value = template
        .replace("{version}", version)
        .replace("{artifact}", artifact);
    firemage_errors::ensure_valid!(
        !value.contains(['{', '}']),
        "unsupported updater URL placeholder"
    );
    ensure_https(&value)
}
pub fn signature_url(manifest: &str) -> anyhow::Result<Url> {
    let mut url = ensure_https(manifest)?;
    let path = format!("{}.sig", url.path());
    url.set_path(&path);
    Ok(url)
}

pub fn release_manifest_url(template: &str, version: &str) -> anyhow::Result<Url> {
    crate::ensure_release_version(version)?;
    firemage_errors::ensure_valid!(
        template.contains("{version}"),
        "exact updates require a versioned artifact template"
    );
    artifact_url(template, version, "update.json")
}
