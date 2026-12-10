//! Adding, editing, removing and reading signatures one at a time or in bulk.

use serde::{Deserialize, Serialize};
use sqlx::PgPool;

use crate::maps::access::require_role;
use crate::maps::command::{CommandOutput, Effect, MapCommand, Tx, run};
use crate::maps::error::{MapError, Result};
use crate::maps::removal::{Orphans, Removal};
use crate::maps::store;
use crate::maps::store::signatures::NewSignature;
use crate::maps::store::wormholes::HoleState;
use crate::maps::{Actor, MassStatus, Role, SignatureGroup, TimeStatus, WormholeSize};
use crate::realtime::MapEvent;

use super::{
    LinkSignature, Signature, ensure_system_exists, fetch_signature_tx, is_wormhole,
    validate_signature_id, validate_type_for_group,
};

#[derive(Debug, Default, Clone, Serialize, Deserialize, ts_rs::TS, utoipa::ToSchema)]
#[ts(export)]
pub struct AddSignature {
    pub map_id: i64,
    pub solar_system_id: i64,
    pub signature_id: String,
    pub group: SignatureGroup,
    #[serde(default)]
    #[ts(optional)]
    pub signature_type_id: Option<i64>,
    #[serde(default)]
    #[ts(optional)]
    pub name: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub size: Option<WormholeSize>,
    #[serde(default)]
    #[ts(optional)]
    pub mass_status: Option<MassStatus>,
    #[serde(default)]
    #[ts(optional)]
    pub time_status: Option<TimeStatus>,
}

impl AddSignature {
    pub fn validate(&self) -> Result<()> {
        validate_signature_id(self.signature_id.trim())?;
        // Wormhole state only belongs on a wormhole signature.
        if !is_wormhole(self.group)
            && (self.size.is_some() || self.mass_status.is_some() || self.time_status.is_some())
        {
            return Err(MapError::Validation(
                "only a wormhole signature can carry size / mass / time".into(),
            ));
        }
        Ok(())
    }
}

/// Record a scanned signature in a placed system. The system must be on this map. A
/// duplicate `signature_id` in the same system → `Conflict`. Linking to a connection is a
/// separate step ([`link_signature`]).
pub async fn add_signature(pool: &PgPool, actor: Actor, cmd: AddSignature) -> Result<Signature> {
    run(pool, actor, cmd).await
}

pub(in crate::maps) async fn apply_add_signature(
    tx: &mut Tx<'_>,
    cmd: AddSignature,
) -> Result<Effect> {
    cmd.validate()?;
    ensure_system_exists(tx, cmd.solar_system_id).await?;
    if let Some(type_id) = cmd.signature_type_id {
        validate_type_for_group(tx, type_id, cmd.group).await?;
    }

    let exists = sqlx::query_scalar!(
        "select exists(
             select 1 from signatures
             where map_id = map_root($1) and solar_system_id = $2 and signature_id = $3
         )",
        cmd.map_id,
        cmd.solar_system_id,
        cmd.signature_id.trim(),
    )
    .fetch_one(&mut **tx)
    .await?
    .unwrap_or(false);
    if exists {
        return Err(MapError::Conflict("signature already scanned here".into()));
    }

    let sig = store::signatures::insert(
        tx,
        cmd.map_id,
        &NewSignature {
            solar_system_id: cmd.solar_system_id,
            signature_id: cmd.signature_id.trim(),
            group: cmd.group,
            signature_type_id: cmd.signature_type_id,
            name: cmd.name.as_deref(),
            state: HoleState {
                size: cmd.size,
                mass_status: cmd.mass_status,
                time_status: cmd.time_status,
            },
            connection_id: None,
        },
    )
    .await?;
    let inverse = MapCommand::RemoveSignature(RemoveSignature {
        map_id: cmd.map_id,
        signature_pk: sig.id,
    });
    let event = MapEvent::SignatureChanged {
        map_id: cmd.map_id,
        solar_system_id: sig.solar_system_id,
    };
    Ok(Effect::new(
        "signatures.added",
        format!("added signature {}", sig.signature_id),
        CommandOutput::Signature(Box::new(sig)),
    )
    .undo_with(inverse)
    .emit(event))
}

/// A partial edit of a signature. `None` leaves a field unchanged; `Some(None)` clears it.
/// Changing the group clears the catalog type, the connection link, and any wormhole state
/// (matching the legacy category select), unless a new type is supplied in the same call.
/// Editing a linked wormhole's state propagates to its connection via the DB trigger.
#[derive(Debug, Default, Clone, Serialize, Deserialize, ts_rs::TS, utoipa::ToSchema)]
#[ts(export)]
pub struct UpdateSignature {
    pub map_id: i64,
    pub signature_pk: i64,
    /// `Some` renames the scanner id (7 chars; duplicate in the system → `Conflict`).
    #[serde(default)]
    #[ts(optional)]
    pub signature_id: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub group: Option<SignatureGroup>,
    #[serde(default, deserialize_with = "crate::maps::double_option")]
    #[ts(optional)]
    pub signature_type_id: Option<Option<i64>>,
    #[serde(default, deserialize_with = "crate::maps::double_option")]
    #[ts(optional)]
    pub name: Option<Option<String>>,
    #[serde(default, deserialize_with = "crate::maps::double_option")]
    #[ts(optional)]
    pub size: Option<Option<WormholeSize>>,
    #[serde(default, deserialize_with = "crate::maps::double_option")]
    #[ts(optional)]
    pub mass_status: Option<Option<MassStatus>>,
    #[serde(default, deserialize_with = "crate::maps::double_option")]
    #[ts(optional)]
    pub time_status: Option<Option<TimeStatus>>,
}

pub async fn update_signature(
    pool: &PgPool,
    actor: Actor,
    cmd: UpdateSignature,
) -> Result<Signature> {
    run(pool, actor, cmd).await
}

/// What an update writes: the current row with the command's partial edit merged in, per
/// the legacy rules documented on [`UpdateSignature`].
struct UpdatedFields {
    group: SignatureGroup,
    type_id: Option<i64>,
    name: Option<String>,
    size: Option<WormholeSize>,
    mass_status: Option<MassStatus>,
    time_status: Option<TimeStatus>,
}

fn merge_update(current: &Signature, cmd: &UpdateSignature) -> Result<UpdatedFields> {
    let group = cmd.group.unwrap_or(current.group);
    let group_changed = group != current.group;

    // A group change invalidates the old catalog type (and the link, which goes with the
    // hole the signature lets go of); the same call may
    // re-supply a type, but never a stale one.
    let type_id = if group_changed {
        cmd.signature_type_id.flatten()
    } else {
        cmd.signature_type_id.unwrap_or(current.signature_type_id)
    };
    let name = cmd.name.clone().unwrap_or_else(|| current.name.clone());
    let (size, mass_status, time_status) = if group_changed && !is_wormhole(group) {
        (None, None, None)
    } else {
        (
            cmd.size.unwrap_or(current.size),
            cmd.mass_status.unwrap_or(current.mass_status),
            cmd.time_status.unwrap_or(current.time_status),
        )
    };
    if !is_wormhole(group) && (size.is_some() || mass_status.is_some() || time_status.is_some()) {
        return Err(MapError::Validation(
            "only a wormhole signature can carry size / mass / time".into(),
        ));
    }
    Ok(UpdatedFields {
        group,
        type_id,
        name,
        size,
        mass_status,
        time_status,
    })
}

/// Write an edit. A signature that leaves the wormhole group lets go of its hole, and so
/// of its link, and one that joins it gets one, by trigger: the state is written to
/// whichever it then has.
async fn write_update(
    tx: &mut Tx<'_>,
    cmd: &UpdateSignature,
    signature_id: &str,
    merged: &UpdatedFields,
) -> Result<()> {
    sqlx::query!(
        r#"update signatures
           set signature_id = $1, "group" = $2, signature_type_id = $3, name = $4,
               updated_at = now()
           where id = $5 and map_id = map_root($6)"#,
        signature_id,
        merged.group,
        merged.type_id,
        merged.name.as_deref(),
        cmd.signature_pk,
        cmd.map_id,
    )
    .execute(&mut **tx)
    .await?;
    store::wormholes::set_for_signature(
        tx,
        cmd.signature_pk,
        store::wormholes::HoleState {
            size: merged.size,
            mass_status: merged.mass_status,
            time_status: merged.time_status,
        },
        None,
    )
    .await
}

pub(in crate::maps) async fn apply_update_signature(
    tx: &mut Tx<'_>,
    cmd: UpdateSignature,
) -> Result<Effect> {
    let current = fetch_signature_tx(tx, cmd.map_id, cmd.signature_pk).await?;

    let signature_id = match &cmd.signature_id {
        Some(v) => {
            let v = v.trim();
            validate_signature_id(v)?;
            if v != current.signature_id {
                let taken = sqlx::query_scalar!(
                    "select exists(
                         select 1 from signatures
                         where map_id = map_root($1) and solar_system_id = $2
                           and signature_id = $3
                     )",
                    cmd.map_id,
                    current.solar_system_id,
                    v,
                )
                .fetch_one(&mut **tx)
                .await?
                .unwrap_or(false);
                if taken {
                    return Err(MapError::Conflict("signature already scanned here".into()));
                }
            }
            v.to_string()
        }
        None => current.signature_id.clone(),
    };

    let merged = merge_update(&current, &cmd)?;
    if let Some(type_id) = merged.type_id {
        validate_type_for_group(tx, type_id, merged.group).await?;
    }

    write_update(tx, &cmd, &signature_id, &merged).await?;
    // Re-read: a mapped hole's size follows its identified type, which the database may
    // have just enforced over the edit.
    let sig = fetch_signature_tx(tx, cmd.map_id, cmd.signature_pk).await?;
    let restore = MapCommand::UpdateSignature(UpdateSignature {
        map_id: cmd.map_id,
        signature_pk: cmd.signature_pk,
        signature_id: Some(current.signature_id.clone()),
        group: Some(current.group),
        signature_type_id: Some(current.signature_type_id),
        name: Some(current.name),
        size: Some(current.size),
        mass_status: Some(current.mass_status),
        time_status: Some(current.time_status),
    });
    // An edit that took the scan out of the wormhole group let its connection go, which no
    // field of the edit names: the undo links it again once the group is back.
    let inverse = match current.connection_id {
        Some(old) if sig.connection_id != Some(old) => {
            MapCommand::Sequence(crate::maps::command::Sequence {
                map_id: cmd.map_id,
                steps: vec![
                    restore,
                    MapCommand::LinkSignature(LinkSignature {
                        map_id: cmd.map_id,
                        signature_pk: cmd.signature_pk,
                        connection_id: old,
                    }),
                ],
            })
        }
        _ => restore,
    };
    let mut events = vec![MapEvent::SignatureChanged {
        map_id: cmd.map_id,
        solar_system_id: sig.solar_system_id,
    }];
    if let Some(connection_id) = sig.connection_id {
        events.push(MapEvent::ConnectionChanged {
            map_id: cmd.map_id,
            connection_id,
        });
    }
    Ok(Effect::new(
        "signatures.updated",
        format!("edited signature {}", sig.signature_id),
        CommandOutput::Signature(Box::new(sig)),
    )
    .undo_with(inverse)
    .emit_all(events))
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS, utoipa::ToSchema)]
#[ts(export)]
pub struct RemoveSignature {
    pub map_id: i64,
    pub signature_pk: i64,
}

/// What a delete touched, so the caller can publish the right events.
#[derive(Debug, Clone)]
pub struct RemovedSignature {
    pub solar_system_id: i64,
    pub removed_connection_id: Option<i64>,
    /// Ghosts the removed connection stranded. A real system is left where it is.
    pub removed_placement_ids: Vec<i64>,
}

/// Delete a signature. Legacy cascade: if it was the last signature on its side of a
/// linked connection, the connection goes too, and the scan at its other end with it. Real
/// endpoint systems are left in place; that cleanup belongs to the bulk path
/// ([`remove_signatures`]). A ghost is not one of those: it exists only as the far side of
/// the hole this signature described, so it goes with the connection.
pub async fn remove_signature(
    pool: &PgPool,
    actor: Actor,
    cmd: RemoveSignature,
) -> Result<RemovedSignature> {
    run(pool, actor, cmd).await
}

pub(in crate::maps) async fn apply_remove_signature(
    tx: &mut Tx<'_>,
    cmd: RemoveSignature,
) -> Result<Effect> {
    let removed = Removal::new(cmd.map_id)
        .signatures(&[cmd.signature_pk])
        .apply(tx)
        .await?;
    let solar_system_id = removed
        .snapshot
        .signatures
        .iter()
        .find(|s| s.id == cmd.signature_pk)
        .ok_or(MapError::NotFound)?
        .solar_system_id;
    let outcome = RemovedSignature {
        solar_system_id,
        removed_connection_id: removed.connections.first().copied(),
        removed_placement_ids: removed.systems.clone(),
    };
    let events = removed.events();
    Ok(Effect::new(
        "signatures.removed",
        "removed a signature",
        CommandOutput::Removal(Box::new(outcome)),
    )
    .undo_with(removed.undo())
    .emit_all(events))
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS, utoipa::ToSchema)]
#[ts(export)]
pub struct RemoveSignatures {
    pub map_id: i64,
    pub signature_pks: Vec<i64>,
}

/// What the bulk delete touched, so the caller can publish the right events.
#[derive(Debug, Clone)]
pub struct BulkRemoveOutcome {
    /// Solar systems that lost signatures.
    pub systems: Vec<i64>,
    pub removed_connection_ids: Vec<i64>,
    /// Placements (`map_solar_systems.id`) removed by the orphan cleanup.
    pub removed_placement_ids: Vec<i64>,
}

/// Bulk delete (the panel's "delete missing signatures" path), with the full legacy
/// cascade: each linked connection whose side is left without signatures is deleted, and
/// its far-end placement, if not pinned / home / rally and left with no connections, is
/// removed from the map (taking its own signatures with it). The system the signatures
/// were in always stays.
pub async fn remove_signatures(
    pool: &PgPool,
    actor: Actor,
    cmd: RemoveSignatures,
) -> Result<BulkRemoveOutcome> {
    run(pool, actor, cmd).await
}

pub(in crate::maps) async fn apply_remove_signatures(
    tx: &mut Tx<'_>,
    cmd: RemoveSignatures,
) -> Result<Effect> {
    let removed = Removal::new(cmd.map_id)
        .signatures(&cmd.signature_pks)
        .orphans(Orphans::Sweep)
        .apply(tx)
        .await?;
    let count = cmd.signature_pks.len();
    let outcome = BulkRemoveOutcome {
        systems: removed.signature_systems.clone(),
        removed_connection_ids: removed.connections.clone(),
        removed_placement_ids: removed.systems.clone(),
    };
    let events = removed.events();
    Ok(Effect::new(
        "signatures.removed",
        format!("removed {count} signatures"),
        CommandOutput::BulkRemoval(Box::new(outcome)),
    )
    .entries(count)
    .undo_with(removed.undo())
    .emit_all(events))
}

/// Every signature on a map. Viewer+.
pub async fn list_signatures(pool: &PgPool, actor: Actor, map_id: i64) -> Result<Vec<Signature>> {
    require_role(pool, map_id, actor.user_id, Role::Viewer).await?;
    read_signatures(pool, map_id).await
}

/// The scan, for a caller whose right to read the map has already been settled.
pub async fn read_signatures(pool: &PgPool, map_id: i64) -> Result<Vec<Signature>> {
    let sigs = sqlx::query_as!(
        Signature,
        r#"select id as "id!", map_id as "map_id!", solar_system_id as "solar_system_id!",
                  signature_id as "signature_id!", "group" as "group!",
                  signature_type_id, name, size, mass_status, time_status,
                  time_status_updated_at, connection_id,
                  created_at as "created_at!", updated_at as "updated_at!",
                  seen_at as "seen_at!",
                  (select name from characters where id = created_by) as created_by,
                  (select name from characters where id = updated_by) as updated_by
           from tab_signatures where map_id = $1 order by solar_system_id, signature_id"#,
        map_id,
    )
    .fetch_all(pool)
    .await?;
    Ok(sigs)
}

#[cfg(test)]
mod merge_tests {
    use super::*;

    fn wormhole_sig() -> Signature {
        Signature {
            id: 1,
            map_id: 1,
            solar_system_id: 31000001,
            signature_id: "ABC-123".into(),
            group: SignatureGroup::Wormhole,
            signature_type_id: Some(100),
            name: Some("K162".into()),
            size: Some(WormholeSize::Large),
            mass_status: Some(MassStatus::Reduced),
            time_status: Some(TimeStatus::Eol),
            time_status_updated_at: None,
            connection_id: Some(7),
            created_at: chrono::DateTime::UNIX_EPOCH,
            updated_at: chrono::DateTime::UNIX_EPOCH,
            seen_at: chrono::DateTime::UNIX_EPOCH,
            created_by: None,
            updated_by: None,
        }
    }

    fn edit() -> UpdateSignature {
        UpdateSignature {
            map_id: 1,
            signature_pk: 1,
            ..Default::default()
        }
    }

    #[test]
    fn an_empty_edit_changes_nothing() {
        let sig = wormhole_sig();
        let merged = merge_update(&sig, &edit()).unwrap();
        assert_eq!(merged.group, sig.group);
        assert_eq!(merged.type_id, sig.signature_type_id);
        assert_eq!(merged.name, sig.name);
        assert_eq!(merged.size, sig.size);
        assert_eq!(merged.mass_status, sig.mass_status);
        assert_eq!(merged.time_status, sig.time_status);
    }

    #[test]
    fn leaving_the_wormhole_group_clears_type_and_state() {
        let cmd = UpdateSignature {
            group: Some(SignatureGroup::Data),
            ..edit()
        };
        let merged = merge_update(&wormhole_sig(), &cmd).unwrap();
        assert_eq!(merged.group, SignatureGroup::Data);
        assert_eq!(merged.type_id, None);
        assert_eq!(
            (merged.size, merged.mass_status, merged.time_status),
            (None, None, None)
        );
        // The raw name survives a recategorize; only the catalog fields reset.
        assert_eq!(merged.name, Some("K162".into()));
    }

    #[test]
    fn a_group_change_may_bring_its_own_type_but_never_keeps_the_stale_one() {
        let cmd = UpdateSignature {
            group: Some(SignatureGroup::Data),
            signature_type_id: Some(Some(200)),
            ..edit()
        };
        assert_eq!(
            merge_update(&wormhole_sig(), &cmd).unwrap().type_id,
            Some(200)
        );

        let without_type = UpdateSignature {
            group: Some(SignatureGroup::Data),
            signature_type_id: None,
            ..edit()
        };
        assert_eq!(
            merge_update(&wormhole_sig(), &without_type)
                .unwrap()
                .type_id,
            None
        );
    }

    #[test]
    fn becoming_a_wormhole_keeps_supplied_state() {
        let mut site = wormhole_sig();
        site.group = SignatureGroup::Data;
        site.size = None;
        site.mass_status = None;
        site.time_status = None;
        site.connection_id = None;
        let cmd = UpdateSignature {
            group: Some(SignatureGroup::Wormhole),
            size: Some(Some(WormholeSize::Small)),
            ..edit()
        };
        let merged = merge_update(&site, &cmd).unwrap();
        assert_eq!(merged.size, Some(WormholeSize::Small));
    }

    #[test]
    fn a_present_null_clears_a_field_where_absent_keeps_it() {
        let cmd = UpdateSignature {
            name: Some(None),
            ..edit()
        };
        assert_eq!(merge_update(&wormhole_sig(), &cmd).unwrap().name, None);
    }

    #[test]
    fn wormhole_state_on_a_site_is_refused() {
        let mut site = wormhole_sig();
        site.group = SignatureGroup::Data;
        site.connection_id = None;
        let cmd = UpdateSignature {
            size: Some(Some(WormholeSize::Small)),
            ..edit()
        };
        assert!(matches!(
            merge_update(&site, &cmd),
            Err(MapError::Validation(_))
        ));
    }
}
