use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use firemage_wire::{TerminalInput, TerminalStatus};
use std::{
    collections::HashSet,
    sync::{Mutex, PoisonError},
};

// Past this many credential and VM pairs the set restarts; a pair is then recorded again.
const SERIAL_WRITERS: usize = 4096;

/// Credential and VM pairs already recorded as `vm.serial`, so console input writes one row
/// per session and VM rather than one per keystroke.
#[derive(Default)]
pub(crate) struct SerialWriters(Mutex<HashSet<(String, String)>>);

pub async fn status(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<TerminalStatus>> {
    let owner = crate::resources::owned_vm(&app, &identity, &id)
        .await?
        .owner_id;
    Ok(Json(app.runtime.terminal_status(&owner, &id).await?))
}

pub async fn input(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Json(input): Json<TerminalInput>,
) -> Result<StatusCode> {
    identity.ensure_admin()?;
    let owner = crate::resources::owned_vm(&app, &identity, &id)
        .await?
        .owner_id;
    ensure_recorded(&app, &identity, &id).await?;
    app.runtime.terminal_input(&owner, &id, &input).await?;
    Ok(StatusCode::NO_CONTENT)
}

// Records before the first input reaches the guest; a failed record refuses the input.
async fn ensure_recorded(app: &App, identity: &Identity, vm: &str) -> anyhow::Result<()> {
    let key = (identity.credential.id.clone(), vm.to_owned());
    let is_recorded = app
        .serial_writers
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(&key);
    if is_recorded {
        return Ok(());
    }
    app.record(identity, "vm.serial", vm).await?;
    let mut writers = app
        .serial_writers
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if writers.len() >= SERIAL_WRITERS {
        writers.clear();
    }
    writers.insert(key);
    Ok(())
}
