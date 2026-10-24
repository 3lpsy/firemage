use dioxus::prelude::*;
use firemage_webui_component_code::Syntax;
use firemage_webui_provider_api::{encode, get, request_status};
use firemage_wire::{EditableText, FileAsset, FileAssetText, FileAssetTextUpdate, LineEndings};

/// One asset page's server copy, draft and save state.
#[derive(Clone, Copy, PartialEq)]
pub struct AssetState {
    path: Signal<String>,
    /// The version the draft is based on; `None` while loading.
    pub loaded: Signal<Option<Result<FileAssetText, String>>>,
    pub draft: Signal<String>,
    pub endings: Signal<LineEndings>,
    pub syntax: Signal<Syntax>,
    /// The newer server version a rejected save ran into.
    pub conflict: Signal<Option<FileAssetText>>,
    pub busy: Signal<bool>,
    pub error: Signal<String>,
}

async fn fetch(path: String) -> Result<FileAssetText, String> {
    serde_json::from_value(get(&path).await?)
        .map_err(|error| format!("Could not read asset: {error}"))
}

impl AssetState {
    pub fn use_new(id: &str) -> Self {
        let path = format!("/v1/assets/{}/text", encode(id));
        let state = Self {
            path: use_signal(|| path),
            loaded: use_signal(|| None),
            draft: use_signal(String::new),
            endings: use_signal(LineEndings::default),
            syntax: use_signal(Syntax::default),
            conflict: use_signal(|| None),
            busy: use_signal(|| false),
            error: use_signal(String::new),
        };
        use_hook(move || state.reload());
        state
    }

    pub fn asset(&self) -> Option<FileAsset> {
        match &*self.loaded.read() {
            Some(Ok(text)) => Some(text.asset.clone()),
            _ => None,
        }
    }

    pub fn saved(&self) -> Option<EditableText> {
        match &*self.loaded.read() {
            Some(Ok(text)) => text.text.clone(),
            _ => None,
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.saved().is_some_and(|saved| {
            *self.draft.read() != saved.content || (self.endings)() != saved.line_endings
        })
    }

    /// Makes `text` the version the draft is based on and replaces the draft with it.
    pub fn apply(mut self, text: FileAssetText) {
        if let Some(editable) = &text.text {
            if self.loaded.peek().is_none() {
                self.syntax
                    .set(Syntax::detect(&text.asset.filename, &editable.content));
            }
            self.draft.set(editable.content.clone());
            self.endings.set(editable.line_endings);
        }
        self.conflict.set(None);
        self.loaded.set(Some(Ok(text)));
    }

    pub fn reload(mut self) {
        // Replacement reloads must hide the stale editor before accepting another draft.
        self.loaded.set(None);
        spawn(async move {
            match fetch((self.path)()).await {
                Ok(text) => self.apply(text),
                Err(message) if self.loaded.peek().is_none() => self.loaded.set(Some(Err(message))),
                Err(message) => self.error.set(message),
            }
        });
    }

    pub fn revert(mut self) {
        if let Some(saved) = self.saved() {
            self.draft.set(saved.content);
            self.endings.set(saved.line_endings);
        }
    }

    /// Saves the draft if the asset still has `expected` as its sha256. A 409 keeps the draft
    /// and records the newer version for Reload or Overwrite.
    pub fn save(mut self, expected: String, csrf: String) {
        let update = FileAssetTextUpdate {
            content: (self.draft)(),
            line_endings: (self.endings)(),
        };
        if let Err(message) = update.encode() {
            self.error.set(format!("{message}."));
            return;
        }
        let body = match serde_json::to_value(&update) {
            Ok(body) => body,
            Err(message) => return self.error.set(message.to_string()),
        };
        self.busy.set(true);
        self.error.set(String::new());
        spawn(async move {
            let path = (self.path)();
            match request_status("PUT", &path, Some(body), &csrf, Some(expected.as_str())).await {
                Ok(value) => match serde_json::from_value::<FileAsset>(value) {
                    Ok(asset) => {
                        self.conflict.set(None);
                        self.loaded.set(Some(Ok(FileAssetText {
                            asset,
                            text: Some(EditableText {
                                content: update.content,
                                line_endings: update.line_endings,
                            }),
                            reason: None,
                        })));
                    }
                    Err(message) => self.error.set(message.to_string()),
                },
                Err(error) if error.is_conflict() => match fetch(path).await {
                    Ok(latest) => self.conflict.set(Some(latest)),
                    Err(message) => self.error.set(message),
                },
                Err(error) => self.error.set(error.to_string()),
            }
            self.busy.set(false);
        });
    }
}
