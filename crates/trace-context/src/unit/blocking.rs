use std::fmt::Display;

use super::Unit;
use crate::statements::Statements;

impl Unit {
    /// Runs blocking work as a unit on the current thread; `Err` marks it failed as in
    /// `run_result`. Statements it runs are not counted: the database is async.
    pub fn run_blocking<T, E: Display>(self, work: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
        let completion = self.start();
        let result = {
            let _attached = completion.context.clone().attach();
            let _entered = completion.local.enter();
            work()
        };
        let error = result.as_ref().err().map(|error| format!("{error:#}"));
        completion.finish(error.as_deref(), Statements::default());
        result
    }
}
