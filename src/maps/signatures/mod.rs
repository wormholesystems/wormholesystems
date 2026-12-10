//! Cosmic signatures scanned in a system, and linking a wormhole signature to a
//! connection. All mutations are Member+; reads are Viewer+ (see
//! [access.md](../../docs/database/access.md)).
//!
//! A signature may reference a catalog type (`signature_types`); `name` holds the raw
//! scanner type name when nothing matched. Only `wormhole`-group signatures carry
//! `mass_status` / `time_status` / `size` or a connection, and those are not the
//! signature's own: they are its hole's (`wormholes`), which the signature at the other
//! end and the connection drawn for it share. Linking makes the signature's hole and the
//! connection's one, taking the worst state per field.
//!
//! A signature belongs to the map and a system, not to a tab or a node: every tab that
//! draws the system shows the same list, and a system that is not drawn can have one.
//!
//! Paste ([`paste_signatures`]) is upsert-only: it never deletes. Rows that vanished from a
//! scan go through [`remove_signatures`], which cascades: a connection dies with its last
//! same-side signature, and endpoints left unpinned, unmarked and connection-less leave the
//! map.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::{MassStatus, SignatureGroup, TimeStatus, WormholeSize};

use super::command::Tx;
use super::error::{MapError, Result};

mod crud;
mod expiry;
mod link;
mod paste;
mod restore;

pub use crud::*;
pub use expiry::*;
pub use link::*;
pub use paste::*;
pub use restore::*;

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS, utoipa::ToSchema)]
#[ts(export)]
pub struct Signature {
    pub id: i64,
    pub map_id: i64,
    pub solar_system_id: i64,
    /// The in-game scanner id, e.g. `ABC-123`. Unique per `(map, system)`.
    pub signature_id: String,
    pub group: SignatureGroup,
    /// The matched catalog type ([`signature_types`](../../docs/database/static.md)).
    pub signature_type_id: Option<i64>,
    /// The raw scanner type name when no catalog type matched.
    pub name: Option<String>,
    pub size: Option<WormholeSize>,
    pub mass_status: Option<MassStatus>,
    pub time_status: Option<TimeStatus>,
    /// When `time_status` last changed (DB trigger), for "EOL since" displays.
    pub time_status_updated_at: Option<DateTime<Utc>>,
    /// The connection this tab draws for the hole this signature is one end of, if any.
    /// Only `wormhole` sigs.
    pub connection_id: Option<i64>,
    pub created_at: DateTime<Utc>,
    /// When it or its hole was last changed. A paste that names it without changing it
    /// does not count.
    pub updated_at: DateTime<Utc>,
    /// When it was last known to be there: scanned, named in a paste, or edited. What a
    /// site's age runs from, and what it expires by.
    pub seen_at: DateTime<Utc>,
    /// The character who scanned it, by name. `None` for one from before that was kept,
    /// and for a reader who is not shown pilots.
    pub created_by: Option<String>,
    /// The character who last changed it or its hole; `None` as above, and when the hole
    /// last changed on its own.
    pub updated_by: Option<String>,
}

/// Only this group may carry life-cycle state (`size`/`mass`/`time`) and a connection link.
fn is_wormhole(group: SignatureGroup) -> bool {
    group == SignatureGroup::Wormhole
}

/// The `signature_categories` id a group maps to; `Unknown` has no catalog category.
pub(super) fn category_id_for(group: SignatureGroup) -> Option<i64> {
    match group {
        SignatureGroup::Wormhole => Some(1),
        SignatureGroup::Data => Some(2),
        SignatureGroup::Relic => Some(3),
        SignatureGroup::Combat => Some(4),
        SignatureGroup::Gas => Some(5),
        SignatureGroup::Ore => Some(6),
        SignatureGroup::Homefront => Some(7),
        SignatureGroup::FactionWarfare => Some(8),
        SignatureGroup::Unknown => None,
    }
}

/// Scanner ids are exactly 7 chars (`ABC-123`).
fn validate_signature_id(id: &str) -> Result<()> {
    if id.len() != 7 {
        return Err(MapError::Validation(
            "signature id must be 7 characters (ABC-123)".into(),
        ));
    }
    Ok(())
}

/// `Validation` unless the catalog type exists and belongs to the group's category.
async fn validate_type_for_group(
    tx: &mut Tx<'_>,
    type_id: i64,
    group: SignatureGroup,
) -> Result<()> {
    let category = sqlx::query_scalar!(
        "select signature_category_id from signature_types where id = $1",
        type_id,
    )
    .fetch_optional(&mut **tx)
    .await?;
    if category.is_none() || category != category_id_for(group) {
        return Err(MapError::Validation(
            "signature type does not belong to the signature's category".into(),
        ));
    }
    Ok(())
}

use super::store::signatures::fetch as fetch_signature_tx;

/// `Validation` unless there is such a solar system. It does not have to be drawn: a scan
/// is kept for the system, whether or not a tab shows it.
async fn ensure_system_exists(tx: &mut Tx<'_>, solar_system_id: i64) -> Result<()> {
    let exists = sqlx::query_scalar!(
        "select exists(select 1 from solar_systems where id = $1)",
        solar_system_id,
    )
    .fetch_one(&mut **tx)
    .await?
    .unwrap_or(false);
    if !exists {
        return Err(MapError::Validation("no such solar system".into()));
    }
    Ok(())
}

/// When a scan was last pasted into this system, on any tab of the map.
async fn pasted_at(
    tx: &mut Tx<'_>,
    map_id: i64,
    solar_system_id: i64,
) -> Result<Option<DateTime<Utc>>> {
    Ok(sqlx::query_scalar!(
        "select signatures_pasted_at from map_systems
         where map_id = map_root($1) and solar_system_id = $2
         for update",
        map_id,
        solar_system_id,
    )
    .fetch_optional(&mut **tx)
    .await?
    .flatten())
}

async fn set_pasted_at(
    tx: &mut Tx<'_>,
    map_id: i64,
    solar_system_id: i64,
    at: Option<DateTime<Utc>>,
) -> Result<()> {
    sqlx::query!(
        "insert into map_systems (map_id, solar_system_id, signatures_pasted_at)
         values (map_root($1), $2, $3)
         on conflict (map_id, solar_system_id)
             do update set signatures_pasted_at = excluded.signatures_pasted_at",
        map_id,
        solar_system_id,
        at,
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}
