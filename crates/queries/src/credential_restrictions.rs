#![allow(unsafe_code)]
use firemage_orm::{credential_restrictions as restrictions, vms};
use sea_orm::{Condition, ConnectionTrait, Set, TransactionTrait, prelude::*};

pub struct CredentialRestriction {
    pub vm_id: String,
    pub process_start: String,
    pub unlock: Option<CredentialUnlock>,
}

pub struct CredentialUnlock {
    pub token: String,
    // Linux CLOCK_MONOTONIC nanoseconds, scoped by the boot identity in process_start.
    pub expires_at_ns: Option<i64>,
}

// Use the same boot-scoped clock for lease creation, recovery and binding cleanup.
pub fn credential_deadline_now_ns() -> anyhow::Result<i64> {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let result = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) };
    anyhow::ensure!(
        result == 0,
        "cannot read credential deadline clock: {}",
        std::io::Error::last_os_error()
    );
    i64::try_from(i128::from(time.tv_sec) * 1_000_000_000 + i128::from(time.tv_nsec))
        .map_err(Into::into)
}

pub async fn credential_restriction(
    db: &impl ConnectionTrait,
    owner: &str,
    vm: &str,
    identity: &str,
) -> anyhow::Result<Option<restrictions::Model>> {
    firemage_wire::ensure_identity_id(owner)?;
    firemage_wire::ensure_identity_id(vm)?;
    firemage_wire::ensure_identity_id(identity)?;
    owned_vm(db, owner, vm).await?;
    crate::managed_identity(db, owner, identity).await?;
    Ok(
        restrictions::Entity::find_by_id((vm.to_owned(), identity.to_owned()))
            .filter(restrictions::Column::OwnerId.eq(owner))
            .one(db)
            .await?,
    )
}

// Publish all selected VM restrictions atomically before workers can gain the new authority.
pub async fn set_credential_restrictions(
    db: &DatabaseConnection,
    owner: &str,
    identity: &str,
    updates: &[CredentialRestriction],
) -> anyhow::Result<()> {
    firemage_wire::ensure_identity_id(owner)?;
    firemage_wire::ensure_identity_id(identity)?;
    let mut ids = std::collections::BTreeSet::new();
    for update in updates {
        firemage_wire::ensure_identity_id(&update.vm_id)?;
        firemage_errors::ensure_valid!(
            ids.insert(update.vm_id.clone()),
            "duplicate VM restriction"
        );
        anyhow::ensure!(
            update.process_start.len() <= 128 && !update.process_start.contains('\0'),
            "invalid VM process identity"
        );
        if let Some(unlock) = &update.unlock {
            anyhow::ensure!(
                !update.process_start.is_empty(),
                "unlock requires a VM process identity"
            );
            firemage_wire::ensure_identity_id(&unlock.token)?;
            firemage_errors::ensure_valid!(
                unlock.expires_at_ns.is_none_or(|value| value >= 0),
                "invalid unlock deadline"
            );
        }
    }
    let tx = db.begin().await?;
    restrictions::Entity::delete_many()
        .filter(restrictions::Column::OwnerId.eq(owner))
        .filter(restrictions::Column::IdentityId.eq(identity))
        .filter(restrictions::Column::VmId.is_in(ids))
        .exec(&tx)
        .await?;
    crate::managed_identity(&tx, owner, identity).await?;
    for update in updates {
        let vm = owned_vm(&tx, owner, &update.vm_id).await?;
        firemage_errors::ensure_state!(
            vm.process_start.as_deref().unwrap_or_default() == update.process_start
                && (update.unlock.is_none() || vm.state == "running"),
            "VM changed while setting its credential restriction"
        );
        let (_, bindings) = crate::identity_bindings(&tx, owner, &vm.id).await?;
        firemage_errors::ensure_valid!(
            bindings
                .iter()
                .any(|binding| binding.identity_id == identity),
            "credential is not granted to this VM"
        );
        restrictions::ActiveModel {
            owner_id: Set(owner.into()),
            vm_id: Set(vm.id),
            identity_id: Set(identity.into()),
            process_start: Set(update.process_start.clone()),
            unlock_token: Set(update.unlock.as_ref().map(|unlock| unlock.token.clone())),
            expires_at_ns: Set(update
                .unlock
                .as_ref()
                .and_then(|unlock| unlock.expires_at_ns)),
        }
        .insert(&tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub(crate) async fn retain_credential_unlocks(
    db: &impl ConnectionTrait,
    owner: &str,
    vm: &str,
    enabled: &[String],
) -> anyhow::Result<()> {
    let now = credential_deadline_now_ns()?;
    let mut removed = Condition::all()
        .add(restrictions::Column::OwnerId.eq(owner))
        .add(restrictions::Column::VmId.eq(vm))
        .add(restrictions::Column::UnlockToken.is_not_null());
    if !enabled.is_empty() {
        removed = removed.add(restrictions::Column::IdentityId.is_not_in(enabled.to_vec()));
    }
    // Expiry is authority, even if the runtime's timer has not installed its memory lock yet.
    restrictions::Entity::update_many()
        .col_expr(
            restrictions::Column::UnlockToken,
            Expr::value(Option::<String>::None),
        )
        .col_expr(
            restrictions::Column::ExpiresAtNs,
            Expr::value(Option::<i64>::None),
        )
        .filter(removed.clone())
        .filter(restrictions::Column::ExpiresAtNs.lte(now))
        .exec(db)
        .await?;
    restrictions::Entity::delete_many()
        .filter(removed)
        .filter(
            Condition::any()
                .add(restrictions::Column::ExpiresAtNs.is_null())
                .add(restrictions::Column::ExpiresAtNs.gt(now)),
        )
        .exec(db)
        .await?;
    Ok(())
}

async fn owned_vm(db: &impl ConnectionTrait, owner: &str, vm: &str) -> anyhow::Result<vms::Model> {
    vms::Entity::find_by_id(vm)
        .filter(vms::Column::OwnerId.eq(owner))
        .one(db)
        .await?
        .ok_or_else(|| crate::NotFound("VM").into())
}
