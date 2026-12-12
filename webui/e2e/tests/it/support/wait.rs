use crate::support::Harness;
use anyhow::Result;
use std::time::Duration;
use thirtyfour::prelude::*;
use tokio::time::{Instant, sleep};

/// Budget for one step to reach the state it waits for.
const STEP: Duration = Duration::from_secs(15);
/// Total time a step may keep extending while the page shows pending work on a loaded runner.
const PENDING: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(100);
// The app has not rendered or is still connecting, or a disabled button shows a busy label.
const PENDING_JS: &str = "const main = document.getElementById('main');
return !!main && (main.childElementCount === 0 || main.textContent.includes('Connecting to Firemage'))
    || [...document.querySelectorAll('button[disabled]')]
        .some(button => button.getClientRects().length > 0 && button.textContent.trim().endsWith('…'));";

/// A step's deadline: `STEP`, restarted while the page reports pending work, for up to `PENDING`.
struct Deadline {
    started: Instant,
    until: Instant,
}

impl Deadline {
    fn new() -> Self {
        let started = Instant::now();
        Self {
            started,
            until: started + STEP,
        }
    }
    async fn is_open(&mut self, harness: &Harness) -> bool {
        if Instant::now() < self.until {
            return true;
        }
        if self.started.elapsed() < PENDING && harness.is_pending().await {
            self.until = Instant::now() + STEP;
            return true;
        }
        false
    }
}

impl Harness {
    /// First displayed match: a subpage can keep a hidden parent page with the same controls.
    pub(crate) async fn find_element(&self, by: By, enabled: bool) -> Result<WebElement> {
        let mut deadline = Deadline::new();
        loop {
            let mut displayed = None;
            for element in self.driver.find_all(by.clone()).await.unwrap_or_default() {
                if element.is_displayed().await.unwrap_or(false) {
                    displayed = Some(element);
                    break;
                }
            }
            if let Some(element) = displayed
                && (!enabled || element.is_enabled().await.unwrap_or(false))
            {
                return Ok(element);
            }
            anyhow::ensure!(
                deadline.is_open(self).await,
                "element did not become visible: {by:?}"
            );
            sleep(POLL).await;
        }
    }
    pub async fn absent(&self, by: By) -> Result<()> {
        let mut deadline = Deadline::new();
        loop {
            if self.driver.find_all(by.clone()).await?.is_empty() {
                return Ok(());
            }
            anyhow::ensure!(
                deadline.is_open(self).await,
                "element remained present: {by:?}"
            );
            sleep(POLL).await;
        }
    }
    /// Waits until a JavaScript expression evaluates to `expected`, for state set after a render or fetch.
    pub async fn wait_js(&self, expression: &str, expected: &str) -> Result<()> {
        let mut deadline = Deadline::new();
        loop {
            let actual = self
                .driver
                .execute(&format!("return {expression}"), vec![])
                .await?;
            if actual.json().as_str() == Some(expected) {
                return Ok(());
            }
            anyhow::ensure!(
                deadline.is_open(self).await,
                "{expression} is {}, expected {expected}",
                actual.json()
            );
            sleep(POLL).await;
        }
    }
    /// Waits until no "Loading …" placeholder remains, so a click does not race their layout shift.
    pub async fn loaded(&self) -> Result<()> {
        self.absent(By::XPath("//p[starts-with(normalize-space(.),'Loading ')]"))
            .await
    }
    /// Waits until input `id` holds a value, such as one a fetch fills in after render.
    pub async fn wait_filled(&self, id: &str) -> Result<()> {
        let field = serde_json::json!(id);
        self.wait_js(
            &format!("String(Boolean(document.getElementById({field})?.value))"),
            "true",
        )
        .await
    }
    /// True while the app boots after a page load or a write in flight keeps its button busy.
    async fn is_pending(&self) -> bool {
        self.driver
            .execute(PENDING_JS, vec![])
            .await
            .is_ok_and(|value| value.json() == &serde_json::Value::Bool(true))
    }
}
