//! The sweep that purges signatures nobody has seen for days.

use sqlx::PgPool;

use crate::maps::error::Result;
use crate::realtime::MapEvent;

/// Purge stale signatures (legacy expiry): unlinked wormhole sigs older than 3 days, other
/// sigs untouched for 7 days (presence in a paste refreshes `updated_at`, keeping live
/// sites alive). Linked sigs are never expired: they represent a mapped connection.
/// Returns the affected `(map_id, solar_system_id)` pairs, one per tab of the map: a
/// signature is the map's, and every tab that might draw its system has to hear.
pub async fn expire_signatures(pool: &PgPool) -> Result<Vec<(i64, i64)>> {
    let rows = sqlx::query!(
        r#"with gone as (
               delete from signatures s
               where not exists (
                       select 1 from map_connections c where c.wormhole_id = s.wormhole_id
                   )
                 and ((s."group" = 'wormhole' and s.created_at < now() - interval '3 days')
                      or (s."group" <> 'wormhole'
                          and s.updated_at < now() - interval '7 days'))
               returning s.map_id, s.solar_system_id
           )
           select distinct t.id as "map_id!", gone.solar_system_id as "solar_system_id!"
           from gone
           join maps t on coalesce(t.parent_id, t.id) = gone.map_id"#,
    )
    .fetch_all(pool)
    .await?;
    let mut pairs: Vec<(i64, i64)> = rows
        .into_iter()
        .map(|r| (r.map_id, r.solar_system_id))
        .collect();
    pairs.sort_unstable();
    pairs.dedup();
    Ok(pairs)
}

/// Publishes a `SignatureChanged` per affected system so open maps refresh. The cutoffs are
/// days, so the tick cadence is uncritical.
pub fn start_expiry(pool: PgPool) {
    crate::background::spawn_every(
        "signature expiry",
        std::time::Duration::from_hours(6),
        move || {
            let pool = pool.clone();
            async move {
                crate::maps::removed::expire_removed(&pool).await?;
                for (map_id, solar_system_id) in expire_signatures(&pool).await? {
                    crate::realtime::hub().publish(MapEvent::SignatureChanged {
                        map_id,
                        solar_system_id,
                    });
                }
                Ok::<_, crate::maps::MapError>(())
            }
        },
    );
}
