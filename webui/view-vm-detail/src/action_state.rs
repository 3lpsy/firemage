use firemage_webui_provider_api::ApiError;
use serde_json::Value;

#[derive(Default)]
pub(crate) struct ActionState {
    generation: u64,
    pending: Option<String>,
    error: Option<ActionError>,
    recovering: bool,
    recovery_attempts: u8,
}

enum ActionError {
    Request(ApiError),
    Observation(String),
}

impl ActionState {
    pub fn begin(&mut self) -> u64 {
        self.generation += 1;
        self.pending = None;
        self.error = None;
        self.recovering = false;
        self.recovery_attempts = 0;
        self.generation
    }

    pub fn begin_action(&mut self, action: &str) -> Option<u64> {
        if self.pending.is_some() && !(action == "stop" && self.is_interruptible()) {
            return None;
        }
        let generation = self.begin();
        self.pending = Some(action.into());
        Some(generation)
    }

    pub fn is_interruptible(&self) -> bool {
        matches!(
            self.pending.as_deref(),
            Some("start" | "prepare" | "launch")
        )
    }

    pub fn finish(&mut self, generation: u64, action: &str, result: Result<(), ApiError>) -> bool {
        if generation != self.generation {
            return false;
        }
        self.pending = None;
        self.recovering = result.as_ref().err().is_some_and(ApiError::is_transport)
            && expected_state(action).is_some();
        self.error = result.err().map(ActionError::Request);
        true
    }

    pub fn message(&self) -> String {
        match &self.error {
            Some(_) if self.recovering => {
                "Connection interrupted. The action may have completed. Checking the VM state."
                    .into()
            }
            Some(ActionError::Request(error)) => error.to_string(),
            Some(ActionError::Observation(error)) => error.clone(),
            None => String::new(),
        }
    }

    pub fn is_recovering(&self, generation: u64) -> bool {
        generation == self.generation && self.recovering
    }

    pub fn stop_recovery(&mut self, generation: u64) {
        if generation == self.generation {
            self.recovering = false;
        }
    }

    // A short Job can finish between observations, so waiting for Running needs a bound.
    pub fn retry_recovery(&mut self, generation: u64) -> bool {
        if !self.is_recovering(generation) {
            return false;
        }
        self.recovery_attempts += 1;
        if self.recovery_attempts >= 12 {
            self.recovering = false;
            self.error = Some(ActionError::Observation(
                "Unable to confirm the action's outcome. Check the VM and run history before retrying.".into(),
            ));
        }
        self.recovering
    }

    pub fn reconcile(&mut self, generation: u64, id: &str, action: &str, vm: &Value) -> bool {
        if !self.is_recovering(generation) || vm["id"] != id {
            return false;
        }
        if let Some(error) = vm["error"].as_str().filter(|error| !error.is_empty()) {
            self.error = Some(ActionError::Observation(error.into()));
            self.recovering = false;
            return false;
        }
        if vm["state"] == "failed" {
            self.error = Some(ActionError::Observation(
                "The VM entered the failed state. Check its logs for details.".into(),
            ));
            self.recovering = false;
            return false;
        }
        if Some(vm["state"].as_str().unwrap_or_default()) != expected_state(action) {
            return false;
        }
        self.error = None;
        self.recovering = false;
        true
    }
}

fn expected_state(action: &str) -> Option<&'static str> {
    match action {
        "start" | "launch" | "resume" => Some("running"),
        "prepare" => Some("ready"),
        "pause" => Some("paused"),
        "stop" | "shutdown" => Some("stopped"),
        _ => None,
    }
}

#[cfg(test)]
#[path = "tests/action_state_tests.rs"]
mod tests;
