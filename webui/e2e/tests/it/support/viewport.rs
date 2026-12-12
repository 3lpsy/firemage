use crate::support::Harness;
use anyhow::{Result, ensure};
use serde_json::json;
use thirtyfour::extensions::cdp::ChromeDevTools;

impl Harness {
    /// Exact CSS viewport with touch emulation, including short keyboard-open fixtures.
    pub async fn phone_viewport(&self, width: u32, height: u32) -> Result<()> {
        ensure!(
            (320..=1440).contains(&width) && (320..=1800).contains(&height),
            "invalid viewport"
        );
        let tools = ChromeDevTools::new(self.driver.handle.clone());
        tools
            .execute_cdp_with_params(
                "Emulation.setDeviceMetricsOverride",
                json!({
                    "width": width, "height": height, "deviceScaleFactor": 1, "mobile": true,
                }),
            )
            .await?;
        tools
            .execute_cdp_with_params(
                "Emulation.setTouchEmulationEnabled",
                json!({"enabled": true}),
            )
            .await?;
        self.driver.execute_async("const done=arguments[arguments.length-1];requestAnimationFrame(()=>requestAnimationFrame(done))", vec![]).await?;
        Ok(())
    }

    /// Ordinary page content must reflow; tables, editors and terminals may scroll locally.
    pub async fn assert_reflow(&self, route: &str) -> Result<()> {
        self.driver.execute_async("const done=arguments[arguments.length-1];requestAnimationFrame(()=>requestAnimationFrame(done))", vec![]).await?;
        let overflow = self.driver.execute(r#"
            if (document.documentElement.scrollWidth <= innerWidth + 1) return [];
            return Array.from(document.querySelectorAll('main *, .topbar *, .login-layout *'))
              .filter(el => { const r=el.getBoundingClientRect(); return r.width && r.right>innerWidth+1 && !el.closest('table,pre,.xterm,.tabs,.terminal-keys'); })
              .slice(0,12).map(el => `${el.tagName}.${el.className}: ${Math.round(el.getBoundingClientRect().right)}`);
        "#, vec![]).await?.convert::<Vec<String>>()?;
        let width = self
            .driver
            .execute(
                "return document.documentElement.scrollWidth > innerWidth + 1",
                vec![],
            )
            .await?
            .convert::<bool>()?;
        ensure!(
            !width,
            "horizontal document overflow at {route}: {overflow:?}"
        );
        println!("Responsive route checked: {route}");
        Ok(())
    }
}
