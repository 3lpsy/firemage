use std::{
    collections::BTreeMap,
    process::Command,
    sync::{Mutex, PoisonError},
};

/// Hardware variables the host pushes after boot. New sessions see them; running ones keep
/// the environment they started with. A `None` value unsets an inherited boot value.
#[derive(Default)]
pub struct Overlay(
    Mutex<BTreeMap<String, Option<String>>>,
    Mutex<Option<String>>,
);

impl Overlay {
    pub fn replace(&self, values: BTreeMap<String, Option<String>>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = values;
    }

    pub fn credentials(&self, git: Option<String>) {
        *self.1.lock().unwrap_or_else(PoisonError::into_inner) = git;
    }
    pub fn apply(&self, command: &mut Command) {
        if let Some(path) = self
            .1
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            command.env("GIT_CONFIG_GLOBAL", path);
        }
        for (name, value) in self.0.lock().unwrap_or_else(PoisonError::into_inner).iter() {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
    }
}
