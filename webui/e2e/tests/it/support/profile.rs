use crate::support::Harness;
use anyhow::Result;
use thirtyfour::prelude::*;

impl Harness {
    /// Opens the top bar profile menu unless it is already open.
    pub async fn open_profile_menu(&self) -> Result<()> {
        if self
            .driver
            .find_all(By::Id("profile-menu"))
            .await?
            .is_empty()
        {
            self.click(By::Id("profile-button")).await?;
        }
        self.element(By::Id("profile-menu")).await?;
        Ok(())
    }
    /// Opens a profile menu page (Users, API tokens, Activity, Configuration) and waits for its heading.
    pub async fn profile_page(&self, label: &str) -> Result<()> {
        self.open_profile_menu().await?;
        self.click(By::XPath(format!(
            "//*[@id='profile-menu']//*[@role='menuitem'][normalize-space(.)='{label}']"
        )))
        .await?;
        self.absent(By::Id("profile-menu")).await?;
        self.element(By::XPath(format!(
            "//main//h1[normalize-space(.)='{label}']"
        )))
        .await?;
        Ok(())
    }
    /// Labels of the open profile menu's items, in order.
    pub async fn profile_menu_items(&self) -> Result<Vec<String>> {
        self.element(By::Id("profile-menu")).await?;
        let labels = self
            .driver
            .execute(
                "return [...document.querySelectorAll('#profile-menu [role=menuitem]')].map(item => item.textContent.trim())",
                vec![],
            )
            .await?;
        Ok(labels.convert()?)
    }
    pub async fn logout(&self) -> Result<()> {
        self.open_profile_menu().await?;
        self.click(By::XPath(
            "//*[@id='profile-menu']//*[@role='menuitem'][normalize-space(.)='Sign out']",
        ))
        .await?;
        self.element(By::Id("login-username")).await?;
        Ok(())
    }
}
