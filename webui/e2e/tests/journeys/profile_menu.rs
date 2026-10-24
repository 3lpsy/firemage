use anyhow::{Context, Result, ensure};
use firemage_webui_e2e::Harness;
use thirtyfour::prelude::*;

const TRIGGER: &str = "profile-button";

/// Administrator menu: items, keyboard focus, closing, and the current page marker.
pub async fn admin(h: &Harness) -> Result<()> {
    h.element(By::XPath(format!(
        "//button[@id='{TRIGGER}'][.//*[normalize-space(.)='admin']]"
    )))
    .await?;
    h.click(By::Id(TRIGGER)).await?;
    ensure!(
        h.profile_menu_items().await?
            == [
                "Users",
                "API tokens",
                "Activity",
                "Configuration",
                "Sign out"
            ],
        "administrator profile menu items differ"
    );
    ensure_focus(h, "Users").await?;
    h.screenshot("profile-menu-admin").await?;
    press(h, Key::Up).await?;
    ensure_focus(h, "Sign out").await?;
    press(h, Key::Down).await?;
    ensure_focus(h, "Users").await?;
    press(h, Key::Escape).await?;
    h.absent(By::Id("profile-menu")).await?;
    ensure_focus_id(h, TRIGGER).await?;
    press(h, Key::Down).await?;
    ensure_focus(h, "Users").await?;
    h.click(By::Css(".menu-backdrop")).await?;
    h.absent(By::Id("profile-menu")).await?;
    h.profile_page("Activity").await?;
    ensure!(
        h.driver.current_url().await?.fragment() == Some("activity"),
        "Activity did not keep its deep link"
    );
    h.element(By::Css("#profile-button.active")).await?;
    h.open_profile_menu().await?;
    h.element(By::XPath(
        "//*[@role='menuitem'][@aria-current='page'][normalize-space(.)='Activity']",
    ))
    .await?;
    h.click(By::Css(".menu-header")).await?;
    ensure_focus(h, "Users").await?;
    press(h, Key::Escape).await?;
    h.absent(By::Id("profile-menu")).await?;
    mobile(h, true).await
}

/// Member menu omits administrator pages, and their deep links fall back to Virtual machines.
pub async fn member(h: &Harness) -> Result<()> {
    h.open_profile_menu().await?;
    ensure!(
        h.profile_menu_items().await? == ["API tokens", "Activity", "Sign out"],
        "member profile menu items differ"
    );
    h.screenshot("profile-menu-member").await?;
    press(h, Key::Escape).await?;
    h.absent(By::Id("profile-menu")).await?;
    h.profile_page("API tokens").await?;
    h.driver.goto(format!("{}#config", h.url)).await?;
    h.element(By::XPath(
        "//main//h1[normalize-space(.)='Virtual machines']",
    ))
    .await?;
    // The shell redirect rewrites the hash after rendering Virtual machines.
    h.wait_js("location.hash", "#vms")
        .await
        .context("member stayed on the Configuration link")?;
    mobile(h, false).await
}

async fn mobile(h: &Harness, admin: bool) -> Result<()> {
    for (width, height) in [(320, 640), (844, 390)] {
        h.phone_viewport(width, height).await?;
        h.click(By::Id("navigation-button")).await?;
        ensure_focus(h, "Virtual machines").await?;
        menu_geometry(h, "navigation-menu").await?;
        press(h, Key::End).await?;
        ensure_focus(h, "Host").await?;
        focused_item_visible(h).await?;
        press(h, Key::Down).await?;
        ensure_focus(h, "Virtual machines").await?;
        press(h, Key::Escape).await?;
        ensure_focus_id(h, "navigation-button").await?;
        h.open_profile_menu().await?;
        menu_geometry(h, "profile-menu").await?;
        let expected: &[&str] = if admin {
            &[
                "Users",
                "API tokens",
                "Activity",
                "Configuration",
                "Sign out",
            ]
        } else {
            &["API tokens", "Activity", "Sign out"]
        };
        ensure!(
            h.profile_menu_items().await? == expected,
            "phone role menu differs"
        );
        press(h, Key::End).await?;
        ensure_focus(h, "Sign out").await?;
        focused_item_visible(h).await?;
        h.screenshot(&format!(
            "phone-profile-{}-{width}",
            if admin { "admin" } else { "member" }
        ))
        .await?;
        press(h, Key::Escape).await?;
        ensure_focus_id(h, TRIGGER).await?;
        h.assert_reflow("phone-role-navigation").await?;
    }
    h.phone_viewport(1440, 1000).await?;
    Ok(())
}

async fn menu_geometry(h: &Harness, id: &str) -> Result<()> {
    let valid = h.driver.execute(r#"
        const menu=document.getElementById(arguments[0]), box=menu.closest('.menu-popover');
        const r=box.getBoundingClientRect();
        return r.left >= 0 && r.right <= innerWidth + 1 && r.top >= 0 && r.bottom <= innerHeight + 1
            && box.scrollWidth <= box.clientWidth + 1
            && [...menu.querySelectorAll('[role=menuitem]')].every(item => {
                const rect=item.getBoundingClientRect();return rect.width >= 44 && rect.height >= 44;
            });
    "#, vec![id.into()]).await?.convert::<bool>()?;
    ensure!(
        valid,
        "mobile menu {id} overflows or has undersized touch controls"
    );
    Ok(())
}

async fn focused_item_visible(h: &Harness) -> Result<()> {
    let visible = h
        .driver
        .execute(
            r#"
        const item=document.activeElement, r=item.getBoundingClientRect();
        const box=item.closest('.menu-popover').getBoundingClientRect();
        return r.top >= box.top && r.bottom <= box.bottom;
    "#,
            vec![],
        )
        .await?
        .convert::<bool>()?;
    ensure!(visible, "keyboard-focused menu item is clipped");
    Ok(())
}

pub async fn modal_keyboard(h: &Harness) -> Result<()> {
    let username = h.value("user-username").await?;
    h.click(By::Css("button[aria-label='About User roles']"))
        .await?;
    h.wait_js(
        "String(document.querySelectorAll('[role=dialog]').length)",
        "2",
    )
    .await?;
    press(h, Key::Tab).await?;
    h.wait_js(
        "document.activeElement?.getAttribute('aria-label')",
        "Close dialog",
    )
    .await?;
    press(h, Key::Tab).await?;
    h.wait_js(
        "String(document.querySelectorAll('[role=dialog]')[1].contains(document.activeElement))",
        "true",
    )
    .await?;
    press(h, Key::Escape).await?;
    h.wait_js(
        "String(document.querySelectorAll('[role=dialog]').length)",
        "1",
    )
    .await?;
    h.wait_js(
        "document.activeElement?.getAttribute('aria-label')",
        "About User roles",
    )
    .await?;
    ensure!(
        h.value("user-username").await? == username,
        "nested help lost the user draft"
    );
    Ok(())
}

async fn press(h: &Harness, key: Key) -> Result<()> {
    h.driver.action_chain().send_keys(key).perform().await?;
    Ok(())
}

async fn ensure_focus(h: &Harness, label: &str) -> Result<()> {
    h.wait_js("document.activeElement?.textContent.trim()", label)
        .await
}

async fn ensure_focus_id(h: &Harness, id: &str) -> Result<()> {
    h.wait_js("document.activeElement?.id", id).await
}
