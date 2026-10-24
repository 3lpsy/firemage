use anyhow::{Result, ensure};
use firemage_webui_e2e::Harness;
use thirtyfour::prelude::*;

pub async fn folded_http_switch(h: &Harness) -> Result<()> {
    let section = h.element(By::Id("policy-section-http")).await?;
    section.find(By::Css("summary")).await?.click().await?;
    let toggle = h.element(By::Id("egress-http-enabled")).await?;
    ensure!(toggle.attr("role").await?.as_deref() == Some("switch"));
    ensure!(toggle.is_selected().await?, "HTTP proxy is not enabled");
    toggle.click().await?;
    ensure!(!toggle.is_selected().await?, "HTTP switch did not disable");
    ensure!(
        section.attr("open").await?.is_none(),
        "HTTP switch unfolded its section"
    );
    section.find(By::Css("summary")).await?.click().await?;
    ensure!(
        h.driver.find_all(By::Css(".egress-rule")).await?.is_empty(),
        "disabled HTTP proxy still shows rule fields"
    );
    toggle.click().await?;
    ensure!(
        section.attr("open").await?.is_some(),
        "HTTP switch folded its section"
    );
    let host = h.element(By::Id("egress-rule-0-host")).await?;
    ensure!(
        host.prop("value").await?.as_deref() == Some("api.openai.com"),
        "HTTP switch lost draft rules"
    );
    Ok(())
}

pub async fn catalog_details(h: &Harness, alias: &str) -> Result<()> {
    let link = h.element(By::LinkText(alias)).await?;
    ensure!(link.tag_name().await? == "a", "egress alias is not a link");
    let current = h.driver.current_url().await?;
    ensure!(
        link.prop("href").await?.as_deref() == Some(current.as_str()),
        "selected egress alias lost its permalink"
    );
    h.element(By::Css("button[aria-label='Close egress details']"))
        .await?
        .click()
        .await?;
    h.absent(By::Css(".catalog-drawer")).await?;
    let toggle = format!("button[aria-label='Toggle {alias} details']");
    h.element(By::Css(&toggle))
        .await?
        .send_keys(Key::Enter)
        .await?;
    h.element(By::Css(".catalog-drawer")).await?;
    ensure!(
        h.element(By::Css(&toggle))
            .await?
            .attr("aria-expanded")
            .await?
            .as_deref()
            == Some("true"),
        "egress chevron lost expanded state"
    );
    h.click(By::XPath(format!(
        "//table[contains(@class,'catalog-table')]//tr[.//a[normalize-space()='{alias}']]/td[2]"
    )))
    .await?;
    h.absent(By::Css(".catalog-drawer")).await?;
    h.click(By::LinkText(alias)).await?;
    h.element(By::Css(".catalog-drawer")).await?;
    Ok(())
}

// Verify the controls stay attached to their headings on desktop and phone widths.
pub async fn rule_heading_alignment(h: &Harness) -> Result<()> {
    super::responsive_forms::check(h, "policy-socks-rules").await?;
    let window = h.driver.get_window_rect().await?;
    for (width, height) in [(1440, 1000), (390, 844)] {
        h.driver.set_window_rect(0, 0, width, height).await?;
        h.element(By::Id("policy-section-socks"))
            .await?
            .scroll_into_view()
            .await?;
        let layout = h
            .driver
            .execute(
                r#"
            const section = document.getElementById('policy-section-socks');
            const add = section.querySelector('button[aria-label="Add SOCKS rule"]');
            const heading = add.closest('.section-heading').querySelector('h3');
            const toggle = document.getElementById('egress-socks-enabled');
            const summary = section.querySelector('summary');
            const a = add.getBoundingClientRect(), h = heading.getBoundingClientRect();
            const t = toggle.getBoundingClientRect(), s = summary.getBoundingClientRect();
            return {addAligned: Math.abs((a.top+a.bottom-h.top-h.bottom)/2)<3,
                toggleAligned: t.top>=s.top && t.bottom<=s.bottom,
                contained: document.documentElement.scrollWidth<=window.innerWidth};
        "#,
                vec![],
            )
            .await?
            .json()
            .clone();
        ensure!(
            layout["addAligned"] == true
                && layout["toggleAligned"] == true
                && layout["contained"] == true,
            "SOCKS controls misplaced at {width}px: {layout}"
        );
        h.screenshot(&format!("socks-rule-form-{width}")).await?;
    }
    h.driver
        .set_window_rect(
            window.x,
            window.y,
            window.width.try_into()?,
            window.height.try_into()?,
        )
        .await?;
    Ok(())
}
