use anyhow::ensure;
use url::Url;

pub fn ensure_https(value: &str) -> anyhow::Result<Url> {
    ensure!(value.len() <= 4096, "updater URL is too long");
    let url = Url::parse(value)?;
    ensure!(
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
    ensure!(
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
