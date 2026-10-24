/// Browser-only view preferences, scoped to the signed-in user and VM.
#[derive(Clone, PartialEq)]
pub struct VmPreferences {
    scope: Option<String>,
}

impl VmPreferences {
    pub fn new(user: &str, vm: &str) -> Self {
        Self {
            scope: (!user.is_empty() && !vm.is_empty())
                .then(|| format!("firemage.vm-view.{user}.{vm}")),
        }
    }

    pub fn get(&self, name: &str) -> Option<String> {
        let key = format!("{}.{name}", self.scope.as_ref()?);
        #[cfg(target_arch = "wasm32")]
        return web_sys::window()
            .and_then(|window| window.local_storage().ok().flatten())
            .and_then(|storage| storage.get_item(&key).ok().flatten())
            .filter(|value| value.len() <= 256);
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = key;
            None
        }
    }

    pub fn set(&self, name: &str, value: &str) {
        let Some(scope) = &self.scope else { return };
        let key = format!("{scope}.{name}");
        #[cfg(target_arch = "wasm32")]
        if let Some(storage) =
            web_sys::window().and_then(|window| window.local_storage().ok().flatten())
        {
            let _ = storage.set_item(&key, value);
        }
        #[cfg(not(target_arch = "wasm32"))]
        let _ = (key, value);
    }
}
