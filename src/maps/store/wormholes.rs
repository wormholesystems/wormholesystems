//! Writes to `wormholes`: the one row a hole's mass, lifetime and size live in. A scanned
//! signature at either end and the edge each tab draws all point at it, so a write here is
//! seen through every one of them (see [mapping.md](../../../docs/database/mapping.md)).

use chrono::{DateTime, Utc};

use crate::maps::command::Tx;
use crate::maps::error::Result;
use crate::maps::{MassStatus, TimeStatus, WormholeSize};

/// What a hole is known to be.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct HoleState {
    pub size: Option<WormholeSize>,
    pub mass_status: Option<MassStatus>,
    pub time_status: Option<TimeStatus>,
}

impl HoleState {
    pub(crate) fn is_unknown(self) -> bool {
        self == HoleState::default()
    }
}

/// Set the state of the hole a signature is an end of. A signature that is no wormhole
/// has none, and nothing happens. `stamp` names when the lifetime was last marked, for a
/// write that puts an old state back; without it a changed lifetime is stamped now.
pub(crate) async fn set_for_signature(
    tx: &mut Tx<'_>,
    signature_pk: i64,
    state: HoleState,
    stamp: Option<DateTime<Utc>>,
) -> Result<()> {
    sqlx::query!(
        "update wormholes w
         set size = $2, mass_status = $3, time_status = $4,
             time_status_updated_at = coalesce($5, w.time_status_updated_at)
         from signatures s
         where s.id = $1 and w.id = s.wormhole_id
           and (w.size, w.mass_status, w.time_status) is distinct from ($2, $3, $4)",
        signature_pk,
        state.size,
        state.mass_status,
        state.time_status,
        stamp,
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// What an edge says of its hole: the state, and whether it is to be left to die rather
/// than rolled.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct EdgeState {
    pub hole: HoleState,
    pub preserve_mass: bool,
}

/// Set the state of the hole a tab's connection is drawn for. A stargate has none, and
/// nothing happens.
pub(crate) async fn set_for_connection(
    tx: &mut Tx<'_>,
    map_id: i64,
    connection_id: i64,
    state: EdgeState,
    stamp: Option<DateTime<Utc>>,
) -> Result<()> {
    sqlx::query!(
        "update wormholes w
         set size = $3, mass_status = $4, time_status = $5, preserve_mass = $7,
             time_status_updated_at = coalesce($6, w.time_status_updated_at)
         from map_connections c
         where c.id = $2 and c.map_id = $1 and w.id = c.wormhole_id
           and (w.size, w.mass_status, w.time_status, w.preserve_mass)
               is distinct from ($3, $4, $5, $7)",
        map_id,
        connection_id,
        state.hole.size,
        state.hole.mass_status,
        state.hole.time_status,
        stamp,
        state.preserve_mass,
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Make a signature's hole and a connection's hole one (`wormhole_link`): the worst value
/// per field, and the signature that held that side before goes loose. Nothing happens
/// when the connection is gone or is no wormhole.
pub(crate) async fn link(
    tx: &mut Tx<'_>,
    map_id: i64,
    signature_pk: i64,
    connection_id: i64,
) -> Result<()> {
    sqlx::query!(
        "select wormhole_link(s.id, c.id)
         from signatures s, map_connections c
         where s.id = $2 and s.map_id = map_root($1) and s.wormhole_id is not null
           and c.id = $3 and c.map_id = $1 and c.wormhole_id is not null",
        map_id,
        signature_pk,
        connection_id,
    )
    .fetch_optional(&mut **tx)
    .await?;
    Ok(())
}

/// Let a signature go from the connection this tab draws for it. It keeps what it knew.
pub(crate) async fn unlink(tx: &mut Tx<'_>, map_id: i64, signature_pk: i64) -> Result<()> {
    sqlx::query!("select wormhole_unlink($2, $1)", map_id, signature_pk)
        .fetch_optional(&mut **tx)
        .await?;
    Ok(())
}
