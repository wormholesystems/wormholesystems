//! Looking a station up by name, for setting a destination without knowing the system.

use crate::common;

use common::{SYS_A, SYS_B, seed_universe};
use sqlx::PgPool;
use wormholesystems::maps::view::search_stations_named;

async fn station(pool: &PgPool, id: i64, system: i64, name: &str) {
    sqlx::query(
        "insert into stations (id, solar_system_id, type_id, name) values ($1, $2, 52678, $3)",
    )
    .bind(id)
    .bind(system)
    .bind(name)
    .execute(pool)
    .await
    .expect("insert station");
}

async fn seeded(pool: &PgPool) {
    seed_universe(pool).await;
    for statement in [
        "insert into categories (id, name) values (3, 'Station')",
        "insert into groups (id, category_id, name) values (15, 3, 'Station')",
        "insert into types (id, group_id, name) values (52678, 15, 'Caldari Station')",
    ] {
        sqlx::query(statement).execute(pool).await.expect("seed");
    }
    station(
        pool,
        60003760,
        SYS_A,
        "Jita IV - Moon 4 - Caldari Navy Assembly Plant",
    )
    .await;
    station(pool, 60000361, SYS_A, "Jita IV - Moon 6 - Ytiri Storage").await;
    station(
        pool,
        60003466,
        SYS_B,
        "Perimeter II - Moon 1 - Caldari Navy Assembly Plant",
    )
    .await;
}

#[tokio::test]
async fn every_word_has_to_be_in_the_name_in_any_order() {
    let (pool, _db) = common::db::fresh().await;
    seeded(&pool).await;

    let hits = search_stations_named(&pool, "navy jita").await.unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, 60003760);
    assert_eq!(hits[0].solar_system_id, SYS_A);
    assert_eq!(hits[0].region, "Test Region");
}

#[tokio::test]
async fn a_name_that_starts_with_the_query_comes_first() {
    let (pool, _db) = common::db::fresh().await;
    seeded(&pool).await;

    let names: Vec<String> = search_stations_named(&pool, "peri")
        .await
        .unwrap()
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(
        names,
        ["Perimeter II - Moon 1 - Caldari Navy Assembly Plant"]
    );

    // Both Navy plants hold the word; the shorter name leads.
    let ids: Vec<i64> = search_stations_named(&pool, "caldari navy")
        .await
        .unwrap()
        .into_iter()
        .map(|s| s.id)
        .collect();
    assert_eq!(ids, [60003760, 60003466]);
}

#[tokio::test]
async fn a_trade_hub_comes_before_a_shorter_name() {
    let (pool, _db) = common::db::fresh().await;
    seeded(&pool).await;

    let hits = search_stations_named(&pool, "jita").await.unwrap();
    let ids: Vec<i64> = hits.iter().map(|s| s.id).collect();
    assert_eq!(ids, [60003760, 60000361]);
    assert!(hits[0].is_trade_hub);
    assert!(!hits[1].is_trade_hub);
}

#[tokio::test]
async fn a_query_under_two_characters_finds_nothing() {
    let (pool, _db) = common::db::fresh().await;
    seeded(&pool).await;
    assert!(
        search_stations_named(&pool, " j ")
            .await
            .unwrap()
            .is_empty()
    );
}
