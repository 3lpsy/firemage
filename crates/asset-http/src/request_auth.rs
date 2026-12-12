use base64::Engine;
use firemage_request_signing::ResolvedSecrets;
use firemage_wire_assets::AssetSourceAuth;

/// Credentials stay bound to the original exact origin through redirects and Git RPCs.
#[derive(Clone)]
pub struct AssetRequestAuth {
    pub(crate) origin: url_origin::Origin,
    pub(crate) config: AssetSourceAuth,
    pub(crate) secrets: ResolvedSecrets,
}
pub(crate) mod url_origin {
    pub type Origin = (String, String, Option<u16>);
    pub fn of(url: &reqwest::Url) -> Origin {
        (
            url.scheme().into(),
            url.host_str().unwrap_or_default().into(),
            url.port_or_known_default(),
        )
    }
}
impl AssetRequestAuth {
    pub fn new(
        url: &str,
        config: AssetSourceAuth,
        secrets: ResolvedSecrets,
    ) -> anyhow::Result<Self> {
        config.validate()?;
        Ok(Self {
            origin: url_origin::of(&reqwest::Url::parse(url)?),
            config,
            secrets,
        })
    }
    pub fn is_same_origin(&self, url: &reqwest::Url) -> bool {
        self.origin == url_origin::of(url)
    }
    pub async fn apply(&self, request: &mut reqwest::Request, body: &[u8]) -> anyhow::Result<()> {
        if !self.is_same_origin(request.url()) {
            return Ok(());
        }
        let method = request.method().as_str().to_owned();
        let url = request.url().as_str().to_owned();
        firemage_request_signing::apply(
            &self.secrets,
            &self.config.headers(),
            self.config.signing().as_ref(),
            &method,
            &url,
            request.headers_mut(),
            body,
        )
        .await?;
        if let Some(basic) = &self.config.basic {
            let username = self.secrets.value(&basic.username_secret)?;
            let password = self.secrets.value(&basic.password_secret)?;
            firemage_errors::ensure_valid!(
                !username.contains(':')
                    && !username.chars().any(char::is_control)
                    && !password.chars().any(char::is_control),
                "invalid Basic authentication credential"
            );
            let encoded =
                base64::engine::general_purpose::STANDARD.encode(format!("{username}:{password}"));
            let mut value = reqwest::header::HeaderValue::from_str(&format!("Basic {encoded}"))?;
            value.set_sensitive(true);
            request
                .headers_mut()
                .insert(reqwest::header::AUTHORIZATION, value);
        }
        Ok(())
    }
}
