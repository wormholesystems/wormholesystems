//! The ship size an identified hole locks its connection to, from its jump limit: the same
//! bands as the website's `sizeForJumpMass` and the desktop app's `size_for_jump_mass`.

use crate::common;
use common::catalog::seed_catalog;
use common::map::{connect, place};
use common::{SYS_A, SYS_B, world};
use sqlx::PgPool;
use wormholesystems::maps::SignatureGroup;
use wormholesystems::maps::signatures::{
    AddSignature, LinkSignature, add_signature, link_signature,
};

/// D792, the 1,000,000,000 kg hole into highsec, and C729, Pochven's 410,000,000 kg one.
const D792: i64 = 520;
const C729: i64 = 521;

async fn seed_heavy_holes(pool: &PgPool) {
    for statement in [
        "insert into types (id, group_id, name)
         values (30704, 988, 'Wormhole D792'), (56026, 988, 'Wormhole C729')",
        "insert into wormhole_types (code, type_id, max_mass_per_jump)
         values ('D792', 30704, 1000000000), ('C729', 56026, 410000000)",
        "insert into signature_types (id, signature, name, signature_category_id, target_class)
         values (520, 'D792', 'D792 - H', 1, 7), (521, 'C729', 'C729 - K Pochven', 1, 103)",
    ] {
        sqlx::query(statement)
            .execute(pool)
            .await
            .expect("run catalog statement");
    }
}

async fn band(pool: &PgPool, kg: i64) -> String {
    sqlx::query_scalar("select map_size_for_jump_mass($1)::text")
        .bind(kg)
        .fetch_one(pool)
        .await
        .expect("size a jump mass")
}

async fn hole_size(pool: &PgPool, connection: i64) -> Option<String> {
    sqlx::query_scalar(
        "select w.size::text from map_connections c
         join wormholes w on w.id = c.wormhole_id where c.id = $1",
    )
    .bind(connection)
    .fetch_one(pool)
    .await
    .expect("read the hole's size")
}

/// A connection between two placed systems, with a scan of `signature_type` linked to it.
async fn identified_hole(pool: &PgPool, signature_type: i64) -> i64 {
    let w = world(pool).await;
    let a = place(pool, w.owner, w.map_id, SYS_A).await;
    let b = place(pool, w.owner, w.map_id, SYS_B).await;
    let connection = connect(pool, w.owner, w.map_id, a, b).await.id;
    let sig = add_signature(
        pool,
        w.owner,
        AddSignature {
            map_id: w.map_id,
            solar_system_id: SYS_A,
            signature_id: "ABC-123".into(),
            group: SignatureGroup::Wormhole,
            signature_type_id: Some(signature_type),
            ..Default::default()
        },
    )
    .await
    .expect("add_signature");
    link_signature(
        pool,
        w.owner,
        LinkSignature {
            map_id: w.map_id,
            signature_pk: sig.id,
            connection_id: connection,
        },
    )
    .await
    .expect("link_signature");
    connection
}

#[tokio::test]
async fn the_bands_are_the_websites() {
    let (pool, _db) = common::db::fresh().await;
    for (kg, size) in [
        (5_000_000, "small"),
        (5_000_001, "medium"),
        (62_000_000, "medium"),
        (62_000_001, "large"),
        (300_000_000, "large"),
        (375_000_000, "large"),
        (375_000_001, "xl"),
        (410_000_000, "xl"),
        (1_000_000_000, "xl"),
        (2_000_000_000, "xl"),
    ] {
        assert_eq!(band(&pool, kg).await, size, "{kg} kg");
    }
}

/// D792's details say Extra large; its connection says the same.
#[tokio::test]
async fn a_d792_is_locked_extra_large() {
    let (pool, _db) = common::db::fresh().await;
    seed_catalog(&pool).await;
    seed_heavy_holes(&pool).await;
    let connection = identified_hole(&pool, D792).await;
    assert_eq!(hole_size(&pool, connection).await.as_deref(), Some("xl"));
}

/// C729 takes more than the 375,000,000 kg Large ends at.
#[tokio::test]
async fn a_c729_is_locked_extra_large() {
    let (pool, _db) = common::db::fresh().await;
    seed_catalog(&pool).await;
    seed_heavy_holes(&pool).await;
    let connection = identified_hole(&pool, C729).await;
    assert_eq!(hole_size(&pool, connection).await.as_deref(), Some("xl"));
}

/// 0071 corrects holes locked under the old bands. The test database is migrated before
/// any hole exists, so the update has only ever met an empty table there; this runs it
/// against one still carrying the old size.
#[tokio::test]
async fn migration_0071_resizes_holes_locked_under_the_old_bands() {
    let (pool, _db) = common::db::fresh().await;
    seed_catalog(&pool).await;
    seed_heavy_holes(&pool).await;
    let connection = identified_hole(&pool, D792).await;
    // What 0019's bands locked a D792 to. The trigger would put the lock back on any
    // update, so it is held off for the one write.
    let mut tx = pool.begin().await.expect("begin");
    sqlx::query("alter table wormholes disable trigger wormholes_before_update")
        .execute(&mut *tx)
        .await
        .expect("hold the trigger off");
    sqlx::query(
        "update wormholes set size = 'large'
         where id = (select wormhole_id from map_connections where id = $1)",
    )
    .bind(connection)
    .execute(&mut *tx)
    .await
    .expect("set the old size");
    sqlx::query("alter table wormholes enable trigger wormholes_before_update")
        .execute(&mut *tx)
        .await
        .expect("put the trigger back");
    tx.commit().await.expect("commit");
    assert_eq!(hole_size(&pool, connection).await.as_deref(), Some("large"));

    sqlx::raw_sql(include_str!(
        "../../migrations/0071_connection_sizes_match_the_website.sql"
    ))
    .execute(&pool)
    .await
    .expect("run 0071");

    assert_eq!(hole_size(&pool, connection).await.as_deref(), Some("xl"));
}
