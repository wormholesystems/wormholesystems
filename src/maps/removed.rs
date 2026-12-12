//! What a removal set aside, and bringing it back.
//!
//! A node that goes takes its edges, its system's signatures and the signatures of its
//! holes into the `removed_*` tables (a trigger, see migration 0052 and
//! [mapping.md](../../docs/database/mapping.md)). A system that is put on the map again
//! comes back empty, and what was there is an offer: [`removed_offer`] says what a restore
//! would bring back, [`RestoreRemoved`] brings it and [`DismissRemoved`] turns it down.
//!
//! The offer is made on the system that came back and nowhere else: one that never left
//! says nothing about the chain that used to hang off it. And it is made for
//! [`KEPT_HOURS`], after which a system that comes back is a new chain.
//!
//! A restore is asked for from one system and takes the part of the removed chain that
//! hangs together with it: across the removed edges, through the systems that are still
//! off the map, up to the first one that is on it. Nodes come back where they were,
//! shifted as a block onto wherever the system asked from sits now; edges come back as the
//! holes they were, with their age and what was known of them, so one that has died since
//! is swept like any other.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;

use super::access::require_role;
use super::command::{CommandOutput, Effect, MapCommand, Tx, run};
use super::error::{MapError, Result};
use super::restore::RemoveRestored;
use super::{Actor, Role};
use crate::realtime::MapEvent;

/// How long what a removal set aside is kept and offered: as long as the longest hole
/// lives. Read by every query here, so the sweep only clears out what nothing sees.
pub const KEPT_HOURS: i32 = 48;

/// What restoring from a system would bring back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS, utoipa::ToSchema)]
#[ts(export)]
pub struct RemovedOffer {
    pub solar_system_id: i64,
    /// When the system was taken off this tab.
    pub removed_at: DateTime<Utc>,
    /// When the system was put on this tab again. What was just put back is worth
    /// announcing, what has sat there for hours is not.
    pub placed_at: DateTime<Utc>,
    /// Systems that would be put back on this tab.
    pub systems: i64,
    pub connections: i64,
    pub signatures: i64,
}

/// The solar systems a restore from `solar_system_id` reaches on this tab: itself, and
/// across removed edges every system that is still off the tab, plus the first one on
/// each path that is on it.
async fn reach(
    exec: impl sqlx::PgExecutor<'_>,
    map_id: i64,
    solar_system_id: i64,
) -> sqlx::Result<Vec<i64>> {
    sqlx::query_scalar!(
        r#"with recursive reach(system) as (
               select $2::bigint
               union
               select case when c.from_solar_system_id = r.system
                           then c.to_solar_system_id else c.from_solar_system_id end
               from reach r
               join removed_connections c
                 on c.map_id = $1
                and c.removed_at > now() - make_interval(hours => $3)
                and r.system in (c.from_solar_system_id, c.to_solar_system_id)
               where r.system = $2
                  or not exists (
                      select 1 from map_solar_systems p
                      where p.map_id = $1 and p.solar_system_id = r.system
                  )
           )
           select system as "system!" from reach"#,
        map_id,
        solar_system_id,
        KEPT_HOURS,
    )
    .fetch_all(exec)
    .await
}

/// What a restore from this system would bring back. `None` unless the system was taken
/// off this tab, is on it again and nobody has answered the offer since, and when a
/// restore would bring nothing.
pub async fn removed_offer(
    pool: &PgPool,
    actor: Actor,
    map_id: i64,
    solar_system_id: i64,
) -> Result<Option<RemovedOffer>> {
    require_role(pool, map_id, actor.user_id, Role::Member).await?;
    let reach = reach(pool, map_id, solar_system_id).await?;
    // The system's own node, set aside and drawn again: what says it came back. A restore,
    // a dismissal and the undo of the removal all take the set-aside row away.
    let row = sqlx::query!(
        r#"with came_back as (
               select r.removed_at, p.created_at as placed_at
               from removed_nodes r
               join map_solar_systems p
                 on p.map_id = r.map_id and p.solar_system_id = r.solar_system_id
               where r.map_id = $1 and r.solar_system_id = $3
                 and r.removed_at > now() - make_interval(hours => $4)
           ), nodes as (
               select 1 from removed_nodes r
               where r.map_id = $1 and r.solar_system_id = any($2)
                 and r.removed_at > now() - make_interval(hours => $4)
                 and not exists (
                     select 1 from map_solar_systems p
                     where p.map_id = $1 and p.solar_system_id = r.solar_system_id
                 )
           ), edges as (
               select 1 from removed_connections r
               where r.map_id = $1
                 and r.removed_at > now() - make_interval(hours => $4)
                 and r.from_solar_system_id = any($2) and r.to_solar_system_id = any($2)
           ), scans as (
               select 1 from removed_signatures r
               where r.map_id = map_root($1) and r.solar_system_id = any($2)
                 and r.removed_at > now() - make_interval(hours => $4)
                 and not exists (
                     select 1 from signatures s
                     where s.map_id = r.map_id and s.solar_system_id = r.solar_system_id
                       and s.signature_id = r.signature_id
                 )
           )
           select (select count(*) from nodes) as "systems!",
                  (select count(*) from edges) as "connections!",
                  (select count(*) from scans) as "signatures!",
                  (select max(removed_at) from came_back) as removed_at,
                  (select max(placed_at) from came_back) as placed_at"#,
        map_id,
        &reach,
        solar_system_id,
        KEPT_HOURS,
    )
    .fetch_one(pool)
    .await?;
    let (Some(removed_at), Some(placed_at)) = (row.removed_at, row.placed_at) else {
        return Ok(None);
    };
    if row.systems + row.connections + row.signatures == 0 {
        return Ok(None);
    }
    Ok(Some(RemovedOffer {
        solar_system_id,
        removed_at,
        placed_at,
        systems: row.systems,
        connections: row.connections,
        signatures: row.signatures,
    }))
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS, utoipa::ToSchema)]
#[ts(export)]
pub struct RestoreRemoved {
    pub map_id: i64,
    pub solar_system_id: i64,
}

/// Bring back what was removed around a system. Returns how many rows came back.
pub async fn restore_removed(pool: &PgPool, actor: Actor, cmd: RestoreRemoved) -> Result<u64> {
    run(pool, actor, cmd).await
}

pub(super) async fn apply_restore_removed(tx: &mut Tx<'_>, cmd: RestoreRemoved) -> Result<Effect> {
    let map_id = cmd.map_id;
    let reach = reach(&mut **tx, map_id, cmd.solar_system_id).await?;

    // Where the system asked from sits now, against where it sat when it went.
    let shift = sqlx::query!(
        r#"select p.position_x - r.position_x as "x!", p.position_y - r.position_y as "y!"
           from map_solar_systems p
           join removed_nodes r on r.map_id = p.map_id and r.solar_system_id = p.solar_system_id
           where p.map_id = $1 and p.solar_system_id = $2"#,
        map_id,
        cmd.solar_system_id,
    )
    .fetch_optional(&mut **tx)
    .await?;
    let (dx, dy) = shift.map_or((0.0, 0.0), |s| (s.x, s.y));

    let systems = restore_nodes(tx, map_id, &reach, (dx, dy)).await?;
    let connections = restore_connections(tx, map_id, &reach).await?;
    let signatures = restore_signatures(tx, map_id, &reach, None).await?;

    // Whatever of it did not come back was passed over for what is on the map instead.
    forget(tx, map_id, &reach).await?;

    if systems.is_empty() && signatures.is_empty() && connections.is_empty() {
        return Err(MapError::Conflict("nothing to restore".into()));
    }
    let label = restored_label(systems.len(), connections.len(), signatures.len());
    let count = systems.len() + connections.len() + signatures.len();
    let events = reach
        .iter()
        .map(|&solar_system_id| MapEvent::SignatureChanged {
            map_id,
            solar_system_id,
        })
        .chain([MapEvent::MapUpdated { map_id }]);
    let inverse = MapCommand::RemoveRestored(RemoveRestored {
        map_id,
        system_ids: systems,
        connection_ids: connections,
        signature_ids: signatures,
        set_aside: true,
        offered_from: Some(cmd.solar_system_id),
    });
    Ok(Effect::new(
        "systems.restored",
        label,
        CommandOutput::Count(u64::try_from(count).unwrap_or(u64::MAX)),
    )
    .entries(count)
    .undo_with(inverse)
    .emit_all(events))
}

/// What came back, in words, leaving out what there was none of.
fn restored_label(systems: usize, connections: usize, signatures: usize) -> String {
    let parts: Vec<String> = [
        (systems, "system"),
        (connections, "connection"),
        (signatures, "signature"),
    ]
    .into_iter()
    .filter(|&(n, _)| n > 0)
    .map(|(n, what)| format!("{n} {what}{}", if n == 1 { "" } else { "s" }))
    .collect();
    format!("restored {}", parts.join(", "))
}

/// Put back the nodes of these systems that are not on the tab, moved by `shift`. A rally
/// point is of the moment; the rest of a node comes back as it was.
async fn restore_nodes(
    tx: &mut Tx<'_>,
    map_id: i64,
    reach: &[i64],
    shift: (f64, f64),
) -> Result<Vec<i64>> {
    Ok(sqlx::query_scalar!(
        "insert into map_solar_systems
             (id, map_id, solar_system_id, position_x, position_y, alias, is_home,
              is_pinned, created_at)
         overriding system value
         select r.id, r.map_id, r.solar_system_id, greatest(r.position_x + $3, 0),
                greatest(r.position_y + $4, 0), r.alias, r.is_home, r.is_pinned, r.created_at
         from removed_nodes r
         where r.map_id = $1 and r.solar_system_id = any($2)
           and r.removed_at > now() - make_interval(hours => $5)
           and not exists (
               select 1 from map_solar_systems p
               where p.map_id = $1 and p.solar_system_id = r.solar_system_id
           )
         returning id",
        map_id,
        reach,
        shift.0,
        shift.1,
        KEPT_HOURS,
    )
    .fetch_all(&mut **tx)
    .await?)
}

/// Put back the edges among these systems, between whichever nodes show them now. Not an
/// edge that is there again, and not a second edge for a hole this tab already draws.
async fn restore_connections(tx: &mut Tx<'_>, map_id: i64, reach: &[i64]) -> Result<Vec<i64>> {
    Ok(sqlx::query_scalar!(
        "insert into map_connections
             (id, map_id, from_system, to_system, type, wormhole_id, created_at,
              created_by, updated_by)
         overriding system value
         select distinct on (coalesce(r.wormhole_id, -r.id))
                r.id, r.map_id, f.id, t.id, r.type, r.wormhole_id, r.created_at,
                r.created_by, r.updated_by
         from removed_connections r
         join map_solar_systems f
           on f.map_id = r.map_id and f.solar_system_id = r.from_solar_system_id
         join map_solar_systems t
           on t.map_id = r.map_id and t.solar_system_id = r.to_solar_system_id
         where r.map_id = $1
           and r.removed_at > now() - make_interval(hours => $3)
           and r.from_solar_system_id = any($2) and r.to_solar_system_id = any($2)
           and not exists (
               select 1 from map_connections c
               where c.map_id = $1
                 and (c.id = r.id or c.wormhole_id = r.wormhole_id
                      or (c.from_system, c.to_system) in ((f.id, t.id), (t.id, f.id)))
           )
         order by coalesce(r.wormhole_id, -r.id), r.id
         returning id",
        map_id,
        reach,
        KEPT_HOURS,
    )
    .fetch_all(&mut **tx)
    .await?)
}

/// Put back the signatures of these systems, or only those with these scanner ids. Not
/// one that has been scanned again since; and one whose side of its hole has been taken
/// meanwhile comes back with a hole of its own. Returns the rows that came back, which are
/// still set aside as well until the caller forgets them.
async fn restore_signatures(
    tx: &mut Tx<'_>,
    map_id: i64,
    solar_system_ids: &[i64],
    only: Option<&[String]>,
) -> Result<Vec<i64>> {
    Ok(sqlx::query_scalar!(
        r#"insert into signatures
               (id, map_id, solar_system_id, signature_id, "group", signature_type_id, name,
                wormhole_id, created_at, updated_at, seen_at, created_by, updated_by)
           overriding system value
           select r.id, r.map_id, r.solar_system_id, r.signature_id, r."group",
                  r.signature_type_id, r.name,
                  case when exists (
                           select 1 from signatures o
                           where o.wormhole_id = r.wormhole_id
                             and o.solar_system_id = r.solar_system_id)
                       then null else r.wormhole_id end,
                  r.created_at, r.updated_at, r.seen_at, r.created_by, r.updated_by
           from removed_signatures r
           where r.map_id = map_root($1) and r.solar_system_id = any($2)
             and ($3::text[] is null or r.signature_id = any($3))
             and r.removed_at > now() - make_interval(hours => $4)
             and not exists (
                 select 1 from signatures s
                 where s.map_id = r.map_id and s.solar_system_id = r.solar_system_id
                   and s.signature_id = r.signature_id
             )
           returning id"#,
        map_id,
        solar_system_ids,
        only,
        KEPT_HOURS,
    )
    .fetch_all(&mut **tx)
    .await?)
}

/// Drop what is set aside for these systems on this tab, and their signatures.
async fn forget(tx: &mut Tx<'_>, map_id: i64, solar_system_ids: &[i64]) -> Result<()> {
    sqlx::query!(
        "delete from removed_nodes where map_id = $1 and solar_system_id = any($2)",
        map_id,
        solar_system_ids,
    )
    .execute(&mut **tx)
    .await?;
    sqlx::query!(
        "delete from removed_connections
         where map_id = $1
           and from_solar_system_id = any($2) and to_solar_system_id = any($2)",
        map_id,
        solar_system_ids,
    )
    .execute(&mut **tx)
    .await?;
    sqlx::query!(
        "delete from removed_signatures
         where map_id = map_root($1) and solar_system_id = any($2)",
        map_id,
        solar_system_ids,
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS, utoipa::ToSchema)]
#[ts(export)]
pub struct DismissRemoved {
    pub map_id: i64,
    pub solar_system_id: i64,
}

/// Turn the offer down: what a restore from this system would have brought back is
/// dropped, for everyone and for good.
pub async fn dismiss_removed(pool: &PgPool, actor: Actor, cmd: DismissRemoved) -> Result<()> {
    run(pool, actor, cmd).await
}

pub(super) async fn apply_dismiss_removed(tx: &mut Tx<'_>, cmd: DismissRemoved) -> Result<Effect> {
    let reach = reach(&mut **tx, cmd.map_id, cmd.solar_system_id).await?;
    forget(tx, cmd.map_id, &reach).await?;
    Ok(Effect::new(
        "systems.dismissed",
        "dismissed what was removed",
        CommandOutput::None,
    )
    .emit(MapEvent::SignatureChanged {
        map_id: cmd.map_id,
        solar_system_id: cmd.solar_system_id,
    }))
}

/// Make the offer on this system again, after the restore asked from it was taken back:
/// its node is set aside as it stands, so what went again comes back where it just was.
pub(super) async fn offer_again(tx: &mut Tx<'_>, map_id: i64, solar_system_id: i64) -> Result<()> {
    sqlx::query!(
        "insert into removed_nodes
             (id, map_id, solar_system_id, position_x, position_y, alias, is_home,
              rallied_at, is_pinned, created_at)
         select p.id, p.map_id, p.solar_system_id, p.position_x, p.position_y, p.alias,
                p.is_home, p.rallied_at, p.is_pinned, p.created_at
         from map_solar_systems p
         where p.map_id = $1 and p.solar_system_id = $2
         on conflict do nothing",
        map_id,
        solar_system_id,
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Set these edges aside before they are deleted, as a node going would.
pub(super) async fn set_aside_connections(
    tx: &mut Tx<'_>,
    map_id: i64,
    connection_ids: &[i64],
) -> Result<()> {
    sqlx::query!(
        "select connections_set_aside(
             array(select id from map_connections where map_id = $1 and id = any($2)))",
        map_id,
        connection_ids,
    )
    .fetch_one(&mut **tx)
    .await?;
    Ok(())
}

/// Set aside those of these signatures that are still on the map.
pub(super) async fn set_aside_signatures(
    tx: &mut Tx<'_>,
    map_id: i64,
    signature_ids: &[i64],
) -> Result<()> {
    sqlx::query!(
        "select signatures_set_aside(
             array(select id from signatures where map_id = map_root($1) and id = any($2)))",
        map_id,
        signature_ids,
    )
    .fetch_one(&mut **tx)
    .await?;
    Ok(())
}

/// These rows are on the map again, put back by an undo: what was set aside of them is
/// no longer something to offer.
pub(super) async fn forget_rows(
    tx: &mut Tx<'_>,
    systems: &[i64],
    connections: &[i64],
    signatures: &[i64],
) -> Result<()> {
    sqlx::query!("delete from removed_nodes where id = any($1)", systems)
        .execute(&mut **tx)
        .await?;
    sqlx::query!(
        "delete from removed_connections where id = any($1)",
        connections
    )
    .execute(&mut **tx)
    .await?;
    sqlx::query!(
        "delete from removed_signatures where id = any($1)",
        signatures
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// A pasted scan that names signatures set aside for this system brings those back: the
/// scanner says they are still there, and what was known of them is worth more than a
/// blank row. Returns the rows that came back.
pub(super) async fn revive_pasted(
    tx: &mut Tx<'_>,
    map_id: i64,
    solar_system_id: i64,
    signature_ids: &[String],
) -> Result<Vec<i64>> {
    let revived = restore_signatures(tx, map_id, &[solar_system_id], Some(signature_ids)).await?;
    sqlx::query!(
        "delete from removed_signatures where id = any($1)",
        &revived
    )
    .execute(&mut **tx)
    .await?;
    Ok(revived)
}

/// Delete what has been set aside for too long to be true: anything past [`KEPT_HOURS`],
/// and before that signatures by the ages the live ones expire at (a wormhole three days
/// after it was scanned, anything else seven days after it was last seen) and edges once
/// the hole would have died.
pub async fn expire_removed(pool: &PgPool) -> Result<u64> {
    let signatures = sqlx::query!(
        r#"delete from removed_signatures
           where ("group" = 'wormhole' and created_at < now() - interval '3 days')
              or ("group" <> 'wormhole' and seen_at < now() - interval '7 days')
              or removed_at < now() - make_interval(hours => $1)"#,
        KEPT_HOURS,
    )
    .execute(pool)
    .await?
    .rows_affected();
    let connections = sqlx::query!(
        "delete from removed_connections
         where created_at < now() - make_interval(days => $1)
            or removed_at < now() - make_interval(hours => $2)",
        super::connection::EXPIRE_AFTER_DAYS,
        KEPT_HOURS,
    )
    .execute(pool)
    .await?
    .rows_affected();
    let nodes = sqlx::query!(
        "delete from removed_nodes where removed_at < now() - make_interval(hours => $1)",
        KEPT_HOURS,
    )
    .execute(pool)
    .await?
    .rows_affected();
    Ok(signatures + connections + nodes)
}
