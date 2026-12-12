use crate::support::{Harness, PASSWORD};
use anyhow::{Context, Result};
use std::time::Duration;
use thirtyfour::prelude::*;

impl Harness {
    pub async fn element(&self, by: By) -> Result<WebElement> {
        self.find_element(by, true).await
    }
    pub async fn visible_element(&self, by: By) -> Result<WebElement> {
        self.find_element(by, false).await
    }
    pub async fn button(&self, label: &str) -> Result<()> {
        self.click(By::XPath(format!("//button[normalize-space(.)='{label}']")))
            .await
    }
    // A render can replace a node after lookup; retry only clicks rejected as stale.
    pub async fn click(&self, by: By) -> Result<()> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        loop {
            match self.element(by.clone()).await?.click().await {
                Ok(()) => return Ok(()),
                Err(error)
                    if matches!(
                        error.as_inner(),
                        thirtyfour::error::WebDriverErrorInner::StaleElementReference(_)
                    ) && tokio::time::Instant::now() < deadline => {}
                Err(error) => return Err(error).with_context(|| format!("click target: {by:?}")),
            }
        }
    }
    // Catalog tab labels carry a count span, so the button text starts with the label.
    pub async fn tab(&self, label: &str) -> Result<()> {
        self.click(By::XPath(format!(
            "//div[contains(@class,'tabs')]//button[starts-with(normalize-space(.),'{label}')]"
        )))
        .await
    }
    pub async fn vm_details(&self, name: &str) -> Result<()> {
        self.element(By::Css(format!(
            "button[aria-label='Toggle {name} details']"
        )))
        .await?
        .click()
        .await?;
        Ok(())
    }
    pub async fn modal_button(&self, label: &str) -> Result<()> {
        self.element(By::XPath(format!(
            "//*[@role='dialog']//button[normalize-space(.)='{label}']"
        )))
        .await?
        .click()
        .await?;
        Ok(())
    }
    pub async fn fill(&self, id: &str, value: &str) -> Result<()> {
        let element = self.element(By::Id(id)).await?;
        element.click().await?;
        element.send_keys(Key::Control + "a").await?;
        element.send_keys(Key::Backspace).await?;
        if !value.is_empty() {
            element.send_keys(value).await?;
        }
        Ok(())
    }
    pub async fn value(&self, id: &str) -> Result<String> {
        self.visible_element(By::Id(id))
            .await?
            .prop("value")
            .await?
            .context("input has no value")
    }
    // Options may arrive after the select renders. SelectElement silently succeeds on no match.
    pub async fn select_value(&self, id: &str, value: &str) -> Result<()> {
        let select = self.element(By::Id(id)).await?;
        select.scroll_into_view().await?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        loop {
            for option in select.find_all(By::Tag("option")).await? {
                if option.prop("value").await?.as_deref() == Some(value) {
                    option.click().await?;
                    // Navigation can replace the select after the click; read the current DOM.
                    loop {
                        let selected = self.driver.execute(
                            "return document.getElementById(arguments[0])?.value === arguments[1]",
                            vec![serde_json::json!(id), serde_json::json!(value)],
                        ).await?;
                        if selected.json() == &serde_json::json!(true) {
                            return Ok(());
                        }
                        anyhow::ensure!(
                            tokio::time::Instant::now() < deadline,
                            "select {id} did not retain option {value}"
                        );
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                }
            }
            anyhow::ensure!(
                tokio::time::Instant::now() < deadline,
                "option {value} did not load in select {id}"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    pub async fn navigate(&self, page: &str) -> Result<()> {
        let mobile = self
            .driver
            .execute(
                "return !!document.querySelector('#navigation-button')?.getClientRects().length",
                vec![],
            )
            .await?
            .convert::<bool>()?;
        if mobile {
            self.click(By::Id("navigation-button")).await?;
            self.click(By::XPath(format!(
                "//*[@id='navigation-menu']//button[normalize-space(.)='{page}']"
            )))
            .await?;
        } else {
            self.element(By::XPath(format!(
                "//aside[contains(@class,'sidebar')]//button[contains(normalize-space(.),'{page}')]"
            )))
            .await?
            .click()
            .await?;
        }
        self.element(By::XPath(format!(
            "//main//h1[normalize-space(.)='{page}']"
        )))
        .await?;
        Ok(())
    }
    pub async fn text(&self, text: &str) -> Result<()> {
        self.element(By::XPath(format!(
            "//*[not(self::script) and not(self::style) and contains(text(),'{text}')]"
        )))
        .await?;
        Ok(())
    }
    pub async fn login(&self, username: &str) -> Result<()> {
        self.fill("login-username", username).await?;
        self.fill("login-password", PASSWORD).await?;
        self.button("Sign in").await?;
        self.element(By::Css(".app-shell")).await?;
        Ok(())
    }
    pub async fn row_button(&self, text: &str, button: &str) -> Result<()> {
        self.element(By::XPath(format!(
            "//tr[.//*[normalize-space(.)='{text}']]//button[normalize-space(.)='{button}']"
        )))
        .await?
        .click()
        .await?;
        Ok(())
    }
    pub async fn radio(&self, name: &str, label: &str) -> Result<()> {
        self.element(By::XPath(format!("//label[contains(normalize-space(.),'{label}')]/input[@type='radio' and @name='{name}']"))).await?.click().await?;
        Ok(())
    }
    pub async fn select_network(&self, name: &str) -> Result<()> {
        let networks = self.api("/v1/networks").await?;
        let id = networks
            .as_array()
            .context("network list")?
            .iter()
            .find(|network| network["name"] == name)
            .and_then(|network| network["id"].as_str())
            .context("network ID")?;
        self.select_value("vm-network", id).await
    }
    pub async fn select_kernel(&self, name: &str) -> Result<()> {
        self.element(By::Id("vm-kernel")).await?.click().await?;
        self.fill("vm-kernel-search", name).await?;
        self.element(By::XPath(format!(
            "//*[@role='option'][.//*[normalize-space(.)='{name}']]"
        )))
        .await?
        .click()
        .await?;
        self.absent(By::Id("vm-kernel-search")).await
    }
    /// Navigates within the SPA through History without reloading installed JS fixtures.
    pub async fn goto_route(&self, path: &str) -> Result<()> {
        let target = if path.starts_with('/') {
            path.to_owned()
        } else {
            format!("/{path}")
        };
        self.driver
            .execute(
                "history.pushState(null, '', arguments[0]); window.dispatchEvent(new PopStateEvent('popstate'));",
                vec![serde_json::json!(target)],
            )
            .await?;
        Ok(())
    }
    pub async fn screenshot(&self, stage: &str) -> Result<()> {
        let path = self.screenshots.join(format!("{}-{stage}.png", self.name));
        self.driver.screenshot(&path).await?;
        println!("Browser screenshot: {}", path.display());
        Ok(())
    }
}
