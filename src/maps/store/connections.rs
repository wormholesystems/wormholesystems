//! Writes to `map_connections`: the edges between placements.
//!
//! A wormhole edge's mass, lifetime and size are its hole's ([`super::wormholes`]), which
//! the signatures at its ends share; a tab reads them beside the edge through
//! `tab_connections` (see [mapping.md](../../../docs/database/mapping.md)).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::maps::command::Tx;
use crate::maps::error::Result;
use crate::maps::store::wormholes::{self, EdgeState, HoleState};
use crate::maps::{ConnectionType, MassStatus, TimeStatus, WormholeSize};

/// A whole connection as it stands, keys included: what a removal snapshots and an undo
/// puts back under the same id. Serialized into the undo history, so the field names are a
/// stored format.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionRow {
    pub id: i64,
    pub from_system: i64,
    pub to_system: i64,
    pub kind: ConnectionType,
    pub mass_status: Option<MassStatus>,
    pub time_status: Option<TimeStatus>,
    pub size: Option<WormholeSize>,
    pub preserve_mass: bool,
    /// The two clocks a hole's life runs on: its age drives the ageing and the expiry, and
    /// the lifetime mark says since when it has been EOL. Put back as they were, so an undo
    /// does not hand a dying hole a fresh lifetime. Absent from snapshots taken before they
    /// were kept, which come back as new.
    #[serde(default)]
    pub created_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub time_status_updated_at: Option<DateTime<Utc>>,
    /// Who drew it, so putting it back does not make whoever undid something its author.
    #[serde(default)]
    pub created_by: Option<i64>,
}

impl ConnectionRow {
    fn state(&self) -> EdgeState {
        EdgeState {
            hole: HoleState {
                size: self.size,
                mass_status: self.mass_status,
                time_status: self.time_status,
            },
            preserve_mass: self.preserve_mass,
        }
    }
}

/// A connection that is not on the map yet.
#[derive(Debug, Clone, Copy)]
pub(crate) struct NewConnection {
    pub from_system: i64,
    pub to_system: i64,
    pub kind: ConnectionType,
    /// What is known of the hole, for a wormhole. Nothing for a stargate.
    pub state: EdgeState,
    /// Only an import knows when the lifetime was last marked; anything else starts unset.
    pub time_status_updated_at: Option<DateTime<Utc>>,
    /// `None` is now. An import keeps the age the hole had where it came from.
    pub created_at: Option<DateTime<Utc>>,
}

impl NewConnection {
    /// A freshly drawn edge: nothing known about it yet but, perhaps, its size.
    pub(crate) fn drawn(
        from_system: i64,
        to_system: i64,
        kind: ConnectionType,
        size: Option<WormholeSize>,
    ) -> Self {
        NewConnection {
            from_system,
            to_system,
            kind,
            state: EdgeState {
                hole: HoleState {
                    size,
                    ..HoleState::default()
                },
                preserve_mass: false,
            },
            time_status_updated_at: None,
            created_at: None,
        }
    }
}

/// Add a connection. Returns its id.
pub(crate) async fn insert(tx: &mut Tx<'_>, map_id: i64, row: &NewConnection) -> Result<i64> {
    let id = sqlx::query_scalar!(
        "insert into map_connections (map_id, from_system, to_system, type, created_at)
         values ($1, $2, $3, $4, coalesce($5, now()))
         returning id",
        map_id,
        row.from_system,
        row.to_system,
        row.kind,
        row.created_at,
    )
    .fetch_one(&mut **tx)
    .await?;
    if row.state != EdgeState::default() {
        wormholes::set_for_connection(tx, map_id, id, row.state, row.time_status_updated_at)
            .await?;
    }
    Ok(id)
}

/// These connections as they stand, for a snapshot. The ones not on the map are left out.
pub(crate) async fn snapshot_many(
    tx: &mut Tx<'_>,
    map_id: i64,
    ids: &[i64],
) -> Result<Vec<ConnectionRow>> {
    Ok(sqlx::query_as!(
        ConnectionRow,
        r#"select id as "id!", from_system as "from_system!", to_system as "to_system!",
                  type as "kind!", mass_status, time_status, size,
                  preserve_mass as "preserve_mass!", created_at as "created_at?",
                  time_status_updated_at, created_by
           from tab_connections where map_id = $1 and id = any($2)
           order by id"#,
        map_id,
        ids,
    )
    .fetch_all(&mut **tx)
    .await?)
}

/// Every connection with an end at one of these placements, for a snapshot of what goes
/// with them.
pub(crate) async fn snapshot_touching(
    tx: &mut Tx<'_>,
    map_id: i64,
    placement_ids: &[i64],
) -> Result<Vec<ConnectionRow>> {
    Ok(sqlx::query_as!(
        ConnectionRow,
        r#"select id as "id!", from_system as "from_system!", to_system as "to_system!",
                  type as "kind!", mass_status, time_status, size,
                  preserve_mass as "preserve_mass!", created_at as "created_at?",
                  time_status_updated_at, created_by
           from tab_connections
           where map_id = $1 and (from_system = any($2) or to_system = any($2))"#,
        map_id,
        placement_ids,
    )
    .fetch_all(&mut **tx)
    .await?)
}

/// Put a snapshotted connection back under its own id, so the signatures restored with it
/// still line up. A row that is somehow back already is left alone.
pub(crate) async fn reinsert(tx: &mut Tx<'_>, map_id: i64, row: &ConnectionRow) -> Result<()> {
    let inserted = sqlx::query_scalar!(
        "insert into map_connections
             (id, map_id, from_system, to_system, type, created_at, created_by)
         overriding system value
         values ($1, $2, $3, $4, $5, coalesce($6, now()), $7)
         on conflict (id) do nothing
         returning id",
        row.id,
        map_id,
        row.from_system,
        row.to_system,
        row.kind,
        row.created_at,
        row.created_by,
    )
    .fetch_optional(&mut **tx)
    .await?;
    let state = row.state();
    if inserted.is_some() && state != EdgeState::default() {
        wormholes::set_for_connection(tx, map_id, row.id, state, row.time_status_updated_at)
            .await?;
    }
    Ok(())
}

/// Delete these connections. A signature still linked to one keeps the hole, and so what
/// was known of it.
pub(crate) async fn delete(tx: &mut Tx<'_>, map_id: i64, ids: &[i64]) -> Result<()> {
    sqlx::query!(
        "delete from map_connections where map_id = $1 and id = any($2)",
        map_id,
        ids,
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}
