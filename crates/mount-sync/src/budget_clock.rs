use std::{
    io,
    time::{Duration, Instant},
};

pub(super) enum Clock {
    Absolute(Instant),
    Active {
        elapsed: Duration,
        running: Option<Instant>,
    },
}
impl Clock {
    pub(super) fn active() -> Self {
        Self::Active {
            elapsed: Duration::ZERO,
            running: Some(Instant::now()),
        }
    }
    pub(super) fn is_active(&self) -> bool {
        matches!(self, Self::Active { .. })
    }
    pub(super) fn deadline(&self, now: Instant, allowance: Duration) -> io::Result<Instant> {
        match self {
            Self::Absolute(started) => started.checked_add(allowance),
            Self::Active { elapsed, running } => {
                let spent = elapsed.saturating_add(
                    running.map_or(Duration::ZERO, |start| now.saturating_duration_since(start)),
                );
                now.checked_add(allowance.saturating_sub(spent))
            }
        }
        .ok_or_else(|| io::Error::other("mount work deadline overflow"))
    }
    pub(super) fn ensure_budget(&self, now: Instant, allowance: Duration) -> io::Result<()> {
        if now >= self.deadline(now, allowance)? {
            return Err(crate::work_interruption(
                crate::WorkInterruption::BudgetExhausted,
            ));
        }
        Ok(())
    }
    // Charge the completed response before pausing; exhausted work cannot become idle credit.
    pub(super) fn pause(&mut self, now: Instant, allowance: Duration) -> io::Result<()> {
        self.ensure_budget(now, allowance)?;
        let Self::Active { elapsed, running } = self else {
            return Err(io::Error::other("absolute mount budget cannot pause"));
        };
        if let Some(start) = running.take() {
            *elapsed = elapsed.saturating_add(now.saturating_duration_since(start));
        }
        Ok(())
    }
    pub(super) fn resume(&mut self, now: Instant, allowance: Duration) -> io::Result<()> {
        self.ensure_budget(now, allowance)?;
        let Self::Active { running, .. } = self else {
            return Err(io::Error::other("absolute mount budget cannot resume"));
        };
        running.get_or_insert(now);
        Ok(())
    }
}
