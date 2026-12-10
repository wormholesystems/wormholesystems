//! Writes to `signatures`: what was scanned in a system.
//!
//! A signature is the map's, not a tab's: the row is filed under the map, and a tab reads
//! it through `tab_signatures`, which puts the state of its hole beside it and names the
//! connection that tab draws for it. A wormhole signature's mass, lifetime and size are
//! its hole's ([`super::wormholes`]); see
//! [mapping.md](../../../docs/database/mapping.md).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::maps::command::Tx;
use crate::maps::error::{MapError, Result};
use crate::maps::store::wormholes::{self, HoleState};
use crate::maps::{MassStatus, Signature, SignatureGroup, TimeStatus, WormholeSize};

/// A whole signature as it stands, keys included: what a removal or a paste snapshots and
/// an undo puts back under the same id. Serialized into the undo history, so the field
/// names are a stored format.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignatureRow {
    pub id: i64,
    pub solar_system_id: i64,
    pub signature_id: String,
    pub group: SignatureGroup,
    pub signature_type_id: Option<i64>,
    pub name: Option<String>,
    pub size: Option<WormholeSize>,
    pub mass_status: Option<MassStatus>,
    pub time_status: Option<TimeStatus>,
    pub connection_id: Option<i64>,
    /// When it was first scanned and when its lifetime was last marked, put back as they
    /// were so the age and "EOL since" survive an undo. Absent from snapshots taken before
    /// they were kept, which come back as new.
    #[serde(default)]
    pub created_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub time_status_updated_at: Option<DateTime<Utc>>,
    /// Who scanned it, so putting it back does not make whoever undid something its
    /// author.
    #[serde(default)]
    pub created_by: Option<i64>,
}

/// A signature that is not on the map yet.
#[derive(Debug, Clone, Copy)]
pub(crate) struct NewSignature<'a> {
    pub solar_system_id: i64,
    pub signature_id: &'a str,
    pub group: SignatureGroup,
    pub signature_type_id: Option<i64>,
    pub name: Option<&'a str>,
    /// What is known of the hole, for a wormhole. All unknown for anything else.
    pub state: HoleState,
    pub connection_id: Option<i64>,
}

impl SignatureRow {
    fn state(&self) -> HoleState {
        HoleState {
            size: self.size,
            mass_status: self.mass_status,
            time_status: self.time_status,
        }
    }
}

/// A signature as the tab `map_id` sees it.
pub(crate) async fn fetch(tx: &mut Tx<'_>, map_id: i64, signature_pk: i64) -> Result<Signature> {
    sqlx::query_as!(
        Signature,
        r#"select id as "id!", map_id as "map_id!", solar_system_id as "solar_system_id!",
                  signature_id as "signature_id!", "group" as "group!",
                  signature_type_id, name, size, mass_status, time_status,
                  time_status_updated_at, connection_id,
                  created_at as "created_at!", updated_at as "updated_at!",
                  seen_at as "seen_at!",
                  (select name from characters where id = created_by) as created_by,
                  (select name from characters where id = updated_by) as updated_by
           from tab_signatures where id = $1 and map_id = $2"#,
        signature_pk,
        map_id,
    )
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(MapError::NotFound)
}

/// Record a new signature and hand it back.
pub(crate) async fn insert(
    tx: &mut Tx<'_>,
    map_id: i64,
    row: &NewSignature<'_>,
) -> Result<Signature> {
    let id = sqlx::query_scalar!(
        r#"insert into signatures
               (map_id, solar_system_id, signature_id, "group", signature_type_id, name)
           values (map_root($1), $2, $3, $4, $5, $6)
           returning id"#,
        map_id,
        row.solar_system_id,
        row.signature_id,
        row.group,
        row.signature_type_id,
        row.name,
    )
    .fetch_one(&mut **tx)
    .await?;
    if !row.state.is_unknown() {
        wormholes::set_for_signature(tx, id, row.state, None).await?;
    }
    if let Some(connection_id) = row.connection_id {
        wormholes::link(tx, map_id, id, connection_id).await?;
    }
    fetch(tx, map_id, id).await
}

/// Record a signature, or overwrite the one with the same scanner id in that system. An
/// import's way in. Returns its id.
pub(crate) async fn upsert_by_scanner_id(
    tx: &mut Tx<'_>,
    map_id: i64,
    row: &NewSignature<'_>,
) -> Result<i64> {
    let id = sqlx::query_scalar!(
        r#"insert into signatures
               (map_id, solar_system_id, signature_id, "group", signature_type_id, name)
           values (map_root($1), $2, $3, $4, $5, $6)
           on conflict (map_id, solar_system_id, signature_id)
           do update set "group" = excluded."group",
               signature_type_id = excluded.signature_type_id, name = excluded.name,
               updated_at = now()
           returning id"#,
        map_id,
        row.solar_system_id,
        row.signature_id,
        row.group,
        row.signature_type_id,
        row.name,
    )
    .fetch_one(&mut **tx)
    .await?;
    // Let go of an edge before the state is written, so it lands on the signature's own
    // hole and not on the one it is leaving; taking one up, the state is merged into it.
    if row.connection_id.is_none() {
        wormholes::unlink(tx, map_id, id).await?;
    }
    wormholes::set_for_signature(tx, id, row.state, None).await?;
    if let Some(connection_id) = row.connection_id {
        wormholes::link(tx, map_id, id, connection_id).await?;
    }
    Ok(id)
}

/// These signatures as they stand, for a snapshot.
pub(crate) async fn snapshot(
    tx: &mut Tx<'_>,
    map_id: i64,
    ids: &[i64],
) -> Result<Vec<SignatureRow>> {
    Ok(sqlx::query_as!(
        SignatureRow,
        r#"select id as "id!", solar_system_id as "solar_system_id!",
                  signature_id as "signature_id!", "group" as "group!",
                  signature_type_id, name, size, mass_status, time_status, connection_id,
                  created_at as "created_at?", time_status_updated_at, created_by
           from tab_signatures where map_id = $1 and id = any($2)"#,
        map_id,
        ids,
    )
    .fetch_all(&mut **tx)
    .await?)
}

/// Every signature in one system as it stands, locked: a paste snapshots the list and
/// then writes over it, and the expiry deletes without taking the map lock.
pub(crate) async fn snapshot_system_for_update(
    tx: &mut Tx<'_>,
    map_id: i64,
    solar_system_id: i64,
) -> Result<Vec<SignatureRow>> {
    let ids = sqlx::query_scalar!(
        "select id from signatures where map_id = map_root($1) and solar_system_id = $2
         for update",
        map_id,
        solar_system_id,
    )
    .fetch_all(&mut **tx)
    .await?;
    snapshot(tx, map_id, &ids).await
}

/// Every signature scanned in these systems or linked to these connections, for a snapshot
/// of what goes with them.
pub(crate) async fn snapshot_around(
    tx: &mut Tx<'_>,
    map_id: i64,
    solar_system_ids: &[i64],
    connection_ids: &[i64],
) -> Result<Vec<SignatureRow>> {
    Ok(sqlx::query_as!(
        SignatureRow,
        r#"select id as "id!", solar_system_id as "solar_system_id!",
                  signature_id as "signature_id!", "group" as "group!",
                  signature_type_id, name, size, mass_status, time_status, connection_id,
                  created_at as "created_at?", time_status_updated_at, created_by
           from tab_signatures
           where map_id = $1
             and (solar_system_id = any($2) or connection_id = any($3))"#,
        map_id,
        solar_system_ids,
        connection_ids,
    )
    .fetch_all(&mut **tx)
    .await?)
}

/// Put a snapshotted signature back under its own id: this is the undo of something that
/// took it away. A row that is still there keeps what it holds, but for a link it lost
/// when its connection went: the connection is being put back with it, so the link is too.
/// Returns whether the row had to be inserted.
pub(crate) async fn reinsert(tx: &mut Tx<'_>, map_id: i64, row: &SignatureRow) -> Result<bool> {
    let inserted = sqlx::query_scalar!(
        r#"insert into signatures
               (id, map_id, solar_system_id, signature_id, "group", signature_type_id,
                name, created_at, created_by)
           overriding system value
           values ($1, map_root($2), $3, $4, $5, $6, $7, coalesce($8, now()), $9)
           on conflict (id) do nothing
           returning id"#,
        row.id,
        map_id,
        row.solar_system_id,
        row.signature_id,
        row.group,
        row.signature_type_id,
        row.name.as_deref(),
        row.created_at,
        row.created_by,
    )
    .fetch_optional(&mut **tx)
    .await?
    .is_some();
    if inserted {
        wormholes::set_for_signature(tx, row.id, row.state(), row.time_status_updated_at).await?;
    }
    if let Some(connection_id) = row.connection_id {
        let linked = fetch(tx, map_id, row.id).await?.connection_id.is_some();
        if !linked {
            wormholes::link(tx, map_id, row.id, connection_id).await?;
        }
    }
    Ok(inserted)
}

/// Put a snapshotted signature back under its own id, and if it is still there, put its
/// scanned state back over whatever it holds now. The undo of an edit as much as a removal.
pub(crate) async fn reinsert_overwriting(
    tx: &mut Tx<'_>,
    map_id: i64,
    row: &SignatureRow,
) -> Result<()> {
    sqlx::query!(
        r#"insert into signatures
               (id, map_id, solar_system_id, signature_id, "group", signature_type_id,
                name, created_at, created_by)
           overriding system value
           values ($1, map_root($2), $3, $4, $5, $6, $7, coalesce($8, now()), $9)
           on conflict (id) do update set
               "group" = excluded."group",
               signature_type_id = excluded.signature_type_id,
               name = excluded.name"#,
        row.id,
        map_id,
        row.solar_system_id,
        row.signature_id,
        row.group,
        row.signature_type_id,
        row.name.as_deref(),
        row.created_at,
        row.created_by,
    )
    .execute(&mut **tx)
    .await?;
    // The link first: a signature that leaves a hole takes a copy of its state along, and
    // the state the snapshot names is then put over that.
    match row.connection_id {
        Some(connection_id) => wormholes::link(tx, map_id, row.id, connection_id).await?,
        None => wormholes::unlink(tx, map_id, row.id).await?,
    }
    wormholes::set_for_signature(tx, row.id, row.state(), row.time_status_updated_at).await?;
    Ok(())
}

/// Link a signature to a connection, or with `None` let it go from the one this tab draws.
/// Either way the signature has been touched, as it is when a link lets it go to make room
/// for another, so the edit stamp moves whether or not its state changed.
pub(crate) async fn set_connection(
    tx: &mut Tx<'_>,
    map_id: i64,
    signature_pk: i64,
    connection_id: Option<i64>,
) -> Result<()> {
    match connection_id {
        Some(connection_id) => wormholes::link(tx, map_id, signature_pk, connection_id).await?,
        None => wormholes::unlink(tx, map_id, signature_pk).await?,
    }
    sqlx::query!(
        "update signatures set updated_at = now() where id = $1 and map_id = map_root($2)",
        signature_pk,
        map_id,
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Delete these signatures. A ghost one of them raised goes with it, by the foreign key.
pub(crate) async fn delete(tx: &mut Tx<'_>, map_id: i64, ids: &[i64]) -> Result<()> {
    sqlx::query!(
        "delete from signatures where map_id = map_root($1) and id = any($2)",
        map_id,
        ids,
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}
