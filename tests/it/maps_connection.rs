//! Connections: connecting and disconnecting placed systems, and marking life-cycle state.

use crate::common;

use common::catalog::seed_wormhole_system;
use common::map::{connect, connect_kind, ghost_for, ghosting, place, raw_signature, scan};
use common::{SYS_A, SYS_B, member_with_role, world};
use sqlx::PgPool;
use wormholesystems::maps::connection::{
    AddConnection, RemoveConnection, SetConnectionStatus, add_connection, remove_connection,
    set_connection_status,
};
use wormholesystems::maps::solar_system::{AddSystem, add_system};
use wormholesystems::maps::{ConnectionType, MapError, MassStatus, Role, TimeStatus};

#[tokio::test]
async fn add_connection_returns_fields_and_validates() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    let a = add_system(
        &pool,
        w.owner,
        AddSystem {
            map_id: w.map_id,
            solar_system_id: SYS_A,
            x: 0.0,
            y: 0.0,
            alias: None,
        },
    )
    .await
    .unwrap();
    let b = add_system(
        &pool,
        w.owner,
        AddSystem {
            map_id: w.map_id,
            solar_system_id: SYS_B,
            x: 1.0,
            y: 0.0,
            alias: None,
        },
    )
    .await
    .unwrap();

    // Self-connection rejected (pure validation).
    assert!(matches!(
        add_connection(
            &pool,
            w.owner,
            AddConnection {
                map_id: w.map_id,
                from_system: a.id,
                to_system: a.id,
                kind: ConnectionType::Wormhole,
                size: None,
            }
        )
        .await,
        Err(MapError::Validation(_)),
    ));
    // Endpoint not on the map rejected.
    assert!(matches!(
        add_connection(
            &pool,
            w.owner,
            AddConnection {
                map_id: w.map_id,
                from_system: a.id,
                to_system: 4242,
                kind: ConnectionType::Wormhole,
                size: None,
            }
        )
        .await,
        Err(MapError::Validation(_)),
    ));

    let conn = add_connection(
        &pool,
        w.owner,
        AddConnection {
            map_id: w.map_id,
            from_system: a.id,
            to_system: b.id,
            kind: ConnectionType::Wormhole,
            size: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(conn.from_system, a.id);
    assert_eq!(conn.to_system, b.id);
    assert_eq!(conn.kind, ConnectionType::Wormhole);

    // The same pair may be connected again (parallel edges are allowed): a second,
    // distinct connection is created — even reversed and of a different kind.
    let dup = add_connection(
        &pool,
        w.owner,
        AddConnection {
            map_id: w.map_id,
            from_system: b.id,
            to_system: a.id,
            kind: ConnectionType::Stargate,
            size: None,
        },
    )
    .await
    .unwrap();
    assert_ne!(dup.id, conn.id);
    let edges: i64 = sqlx::query_scalar("select count(*) from map_connections where map_id = $1")
        .bind(w.map_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(edges, 2);
}

#[tokio::test]
async fn remove_connection_takes_its_signature() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    let a = add_system(
        &pool,
        w.owner,
        AddSystem {
            map_id: w.map_id,
            solar_system_id: SYS_A,
            x: 0.0,
            y: 0.0,
            alias: None,
        },
    )
    .await
    .unwrap();
    let b = add_system(
        &pool,
        w.owner,
        AddSystem {
            map_id: w.map_id,
            solar_system_id: SYS_B,
            x: 1.0,
            y: 0.0,
            alias: None,
        },
    )
    .await
    .unwrap();
    let conn = add_connection(
        &pool,
        w.owner,
        AddConnection {
            map_id: w.map_id,
            from_system: a.id,
            to_system: b.id,
            kind: ConnectionType::Wormhole,
            size: None,
        },
    )
    .await
    .unwrap();

    raw_signature(&pool, w.map_id, SYS_A, "ABC-123", None, Some(conn.id)).await;

    remove_connection(
        &pool,
        w.owner,
        RemoveConnection {
            map_id: w.map_id,
            connection_id: conn.id,
        },
    )
    .await
    .unwrap();

    // The hole is gone, and its scan with it rather than left behind unlinked.
    let total: i64 = sqlx::query_scalar("select count(*) from signatures where map_id = $1")
        .bind(w.map_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(total, 0);

    // Unknown connection → NotFound.
    assert!(matches!(
        remove_connection(
            &pool,
            w.owner,
            RemoveConnection {
                map_id: w.map_id,
                connection_id: 4242
            }
        )
        .await,
        Err(MapError::NotFound),
    ));
}

#[tokio::test]
async fn set_status_marks_a_connection_without_a_signature() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    let a = add_system(
        &pool,
        w.owner,
        AddSystem {
            map_id: w.map_id,
            solar_system_id: SYS_A,
            x: 0.0,
            y: 0.0,
            alias: None,
        },
    )
    .await
    .unwrap();
    let b = add_system(
        &pool,
        w.owner,
        AddSystem {
            map_id: w.map_id,
            solar_system_id: SYS_B,
            x: 1.0,
            y: 0.0,
            alias: None,
        },
    )
    .await
    .unwrap();
    let conn = add_connection(
        &pool,
        w.owner,
        AddConnection {
            map_id: w.map_id,
            from_system: a.id,
            to_system: b.id,
            kind: ConnectionType::Wormhole,
            size: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        conn.mass_status, None,
        "new connections start with unknown state"
    );

    let viewer = member_with_role(&pool, w.owner, w.map_id, 1002, 2002, Role::Viewer).await;
    assert!(matches!(
        set_connection_status(
            &pool,
            viewer,
            SetConnectionStatus {
                map_id: w.map_id,
                connection_id: conn.id,
                mass_status: Some(Some(MassStatus::Critical)),
                ..Default::default()
            }
        )
        .await,
        Err(MapError::Forbidden),
    ));

    // Mark mass + EOL with no signature linked.
    let marked = set_connection_status(
        &pool,
        w.owner,
        SetConnectionStatus {
            map_id: w.map_id,
            connection_id: conn.id,
            mass_status: Some(Some(MassStatus::Critical)),
            time_status: Some(Some(TimeStatus::Eol)),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(marked.mass_status, Some(MassStatus::Critical));
    assert_eq!(marked.time_status, Some(TimeStatus::Eol));

    // Partial: clear only the time, leave mass untouched.
    let cleared = set_connection_status(
        &pool,
        w.owner,
        SetConnectionStatus {
            map_id: w.map_id,
            connection_id: conn.id,
            time_status: Some(None),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        cleared.mass_status,
        Some(MassStatus::Critical),
        "mass left unchanged"
    );
    assert_eq!(cleared.time_status, None, "time cleared");

    // Unknown connection → NotFound.
    assert!(matches!(
        set_connection_status(
            &pool,
            w.owner,
            SetConnectionStatus {
                map_id: w.map_id,
                connection_id: 4242,
                mass_status: Some(Some(MassStatus::Stable)),
                ..Default::default()
            }
        )
        .await,
        Err(MapError::NotFound),
    ));
}

async fn age_by(pool: &PgPool, connection_id: i64, hours: i32) {
    sqlx::query(
        "update map_connections set created_at = now() - make_interval(hours => $2) where id = $1",
    )
    .bind(connection_id)
    .bind(hours)
    .execute(pool)
    .await
    .expect("update map_connections");
}

async fn marked_ago(pool: &PgPool, connection_id: i64, hours: i32) {
    sqlx::query(
        "update wormholes set time_status_updated_at = now() - make_interval(hours => $2)
         where id = (select wormhole_id from map_connections where id = $1)",
    )
    .bind(connection_id)
    .bind(hours)
    .execute(pool)
    .await
    .expect("update map_connections");
}

/// A wormhole signature in Jita, already linked to the connection.
async fn link_signature_row(pool: &PgPool, map_id: i64, connection_id: i64) -> i64 {
    raw_signature(pool, map_id, SYS_A, "ABC-123", None, Some(connection_id)).await
}

async fn status_of(pool: &PgPool, connection_id: i64) -> Option<TimeStatus> {
    sqlx::query_scalar("select time_status from tab_connections where id = $1")
        .bind(connection_id)
        .fetch_one(pool)
        .await
        .expect("query map_connections")
}

/// The clock marks a plain hole EOL at 20 hours and critical at 23, records each mark as a
/// background audit entry, and the marks reach a linked signature through the sync.
#[tokio::test]
async fn ageing_marks_a_hole_eol_then_critical() {
    use wormholesystems::maps::connection::age_connections;
    use wormholesystems::maps::history::list_history;
    let (pool, _db) = common::db::fresh().await;

    let w = world(&pool).await;
    seed_wormhole_system(&pool, 31000001, 3).await;
    let a = place(&pool, w.owner, w.map_id, SYS_A).await;
    let j = place(&pool, w.owner, w.map_id, 31000001).await;
    let conn = connect(&pool, w.owner, w.map_id, a, j).await.id;
    let sig = link_signature_row(&pool, w.map_id, conn).await;

    age_by(&pool, conn, 19).await;
    assert_eq!(age_connections(&pool).await.unwrap(), 0);
    assert_eq!(
        status_of(&pool, conn).await,
        None,
        "a young hole stays unknown"
    );

    age_by(&pool, conn, 20).await;
    assert_eq!(age_connections(&pool).await.unwrap(), 1);
    assert_eq!(status_of(&pool, conn).await, Some(TimeStatus::Eol));
    assert_eq!(
        age_connections(&pool).await.unwrap(),
        0,
        "a second pass finds nothing new to mark"
    );

    let newest = list_history(&pool, w.owner, w.map_id)
        .await
        .unwrap()
        .entries
        .remove(0);
    assert_eq!(newest.kind, "connections.aged");
    assert_eq!(newest.character_id, None, "the clock is not a pilot");
    assert!(!newest.is_step, "a background mark is not an undo step");

    let linked: Option<TimeStatus> =
        sqlx::query_scalar("select time_status from tab_signatures where id = $1")
            .bind(sig)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        linked,
        Some(TimeStatus::Eol),
        "the sync carries the mark to the signature"
    );

    // Once EOL, the hole is judged from its mark: critical three hours after it.
    age_by(&pool, conn, 30).await;
    marked_ago(&pool, conn, 2).await;
    assert_eq!(age_connections(&pool).await.unwrap(), 0);
    marked_ago(&pool, conn, 3).await;
    assert_eq!(age_connections(&pool).await.unwrap(), 1);
    assert_eq!(status_of(&pool, conn).await, Some(TimeStatus::Critical));
}

/// C6 and drifter holes into known space run on their own clocks; a hole a pilot already
/// marked, and a stargate, are left alone.
#[tokio::test]
async fn ageing_uses_the_class_pair_and_never_downgrades() {
    use wormholesystems::maps::connection::age_connections;
    let (pool, _db) = common::db::fresh().await;

    let w = world(&pool).await;
    sqlx::query("update solar_systems set wormhole_class_id = 7 where id = $1")
        .bind(SYS_A)
        .execute(&pool)
        .await
        .unwrap();
    seed_wormhole_system(&pool, 31000006, 6).await;
    seed_wormhole_system(&pool, 31000015, 15).await;
    let a = place(&pool, w.owner, w.map_id, SYS_A).await;
    let b = place(&pool, w.owner, w.map_id, SYS_B).await;
    let c6 = place(&pool, w.owner, w.map_id, 31000006).await;
    let drifter = place(&pool, w.owner, w.map_id, 31000015).await;

    let to_c6 = connect(&pool, w.owner, w.map_id, a, c6).await.id;
    let to_drifter = connect(&pool, w.owner, w.map_id, drifter, a).await.id;
    let gate = connect_kind(&pool, w.owner, w.map_id, a, b, ConnectionType::Stargate)
        .await
        .id;
    let marked = connect(&pool, w.owner, w.map_id, b, c6).await.id;
    set_connection_status(
        &pool,
        w.owner,
        SetConnectionStatus {
            map_id: w.map_id,
            connection_id: marked,
            time_status: Some(Some(TimeStatus::Critical)),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    for id in [to_c6, to_drifter, gate, marked] {
        age_by(&pool, id, 30).await;
    }
    assert_eq!(age_connections(&pool).await.unwrap(), 1);
    assert_eq!(
        status_of(&pool, to_c6).await,
        None,
        "a C6 hole has 48 hours"
    );
    assert_eq!(
        status_of(&pool, to_drifter).await,
        Some(TimeStatus::Critical)
    );
    assert_eq!(status_of(&pool, gate).await, None, "stargates do not age");
    assert_eq!(status_of(&pool, marked).await, Some(TimeStatus::Critical));

    age_by(&pool, to_c6, 44).await;
    assert_eq!(age_connections(&pool).await.unwrap(), 1);
    assert_eq!(status_of(&pool, to_c6).await, Some(TimeStatus::Eol));
}

/// Expired is only ever read off the hole: the clock leaves an expired hole where it is,
/// and the stale cleanup takes it an hour after the mark, like a critical one.
#[tokio::test]
async fn an_expired_hole_is_not_aged_and_goes_stale_after_an_hour() {
    use wormholesystems::maps::connection::{
        CleanStaleConnections, age_connections, clean_stale_connections, list_stale_connections,
    };
    let (pool, _db) = common::db::fresh().await;

    let w = world(&pool).await;
    seed_wormhole_system(&pool, 31000001, 3).await;
    let a = place(&pool, w.owner, w.map_id, SYS_A).await;
    let j = place(&pool, w.owner, w.map_id, 31000001).await;
    let conn = connect(&pool, w.owner, w.map_id, a, j).await.id;
    set_connection_status(
        &pool,
        w.owner,
        SetConnectionStatus {
            map_id: w.map_id,
            connection_id: conn,
            time_status: Some(Some(TimeStatus::Expired)),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    age_by(&pool, conn, 30).await;
    assert_eq!(age_connections(&pool).await.unwrap(), 0);
    assert_eq!(status_of(&pool, conn).await, Some(TimeStatus::Expired));

    assert!(
        list_stale_connections(&pool, w.owner, w.map_id)
            .await
            .unwrap()
            .is_empty(),
        "a fresh mark is not stale yet"
    );
    marked_ago(&pool, conn, 1).await;
    let stale = list_stale_connections(&pool, w.owner, w.map_id)
        .await
        .unwrap();
    assert_eq!(stale.len(), 1);
    assert_eq!(stale[0].connection_id, conn);

    let removed =
        clean_stale_connections(&pool, w.owner, CleanStaleConnections { map_id: w.map_id })
            .await
            .unwrap();
    assert_eq!(removed, 1);
}

/// The sweep takes a stale hole nobody has flown too, so the list has to show it.
#[tokio::test]
async fn a_stale_hole_to_an_unmapped_system_is_listed() {
    use wormholesystems::maps::connection::list_stale_connections;
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    place(&pool, w.owner, w.map_id, SYS_A).await;
    ghosting(&pool, w.owner, w.map_id).await;
    let sig = scan(&pool, w.owner, w.map_id, SYS_A, "ABC-123").await;
    let ghost = ghost_for(&pool, w.map_id, sig).await;
    let conn: i64 = sqlx::query_scalar("select id from map_connections where to_system = $1")
        .bind(ghost)
        .fetch_one(&pool)
        .await
        .unwrap();
    set_connection_status(
        &pool,
        w.owner,
        SetConnectionStatus {
            map_id: w.map_id,
            connection_id: conn,
            time_status: Some(Some(TimeStatus::Critical)),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    marked_ago(&pool, conn, 2).await;

    let stale = list_stale_connections(&pool, w.owner, w.map_id)
        .await
        .unwrap();
    assert_eq!(stale.len(), 1);
    assert!(stale[0].from_name.is_some());
    assert_eq!(stale[0].to_name, None);
}

/// Worst wins on link: an expired signature drags a critical connection along.
#[tokio::test]
async fn an_expired_signature_wins_over_a_critical_connection() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    seed_wormhole_system(&pool, 31000001, 3).await;
    let a = place(&pool, w.owner, w.map_id, SYS_A).await;
    let j = place(&pool, w.owner, w.map_id, 31000001).await;
    let conn = connect(&pool, w.owner, w.map_id, a, j).await.id;
    set_connection_status(
        &pool,
        w.owner,
        SetConnectionStatus {
            map_id: w.map_id,
            connection_id: conn,
            time_status: Some(Some(TimeStatus::Critical)),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    raw_signature(
        &pool,
        w.map_id,
        SYS_A,
        "ABC-123",
        Some("expired"),
        Some(conn),
    )
    .await;

    assert_eq!(status_of(&pool, conn).await, Some(TimeStatus::Expired));
}

/// A wormhole three days old cannot exist: it goes, with the placement it strands, while
/// pinned systems, stargates and younger holes stay. Its signature is unlinked, not deleted.
#[tokio::test]
async fn expiry_removes_dead_wormholes_and_what_they_strand() {
    use wormholesystems::maps::connection::expire_connections;
    use wormholesystems::maps::history::list_history;
    use wormholesystems::maps::solar_system::{SetPinned, set_pinned};
    let (pool, _db) = common::db::fresh().await;

    let w = world(&pool).await;
    seed_wormhole_system(&pool, 31000001, 3).await;
    let a = place(&pool, w.owner, w.map_id, SYS_A).await;
    let b = place(&pool, w.owner, w.map_id, SYS_B).await;
    let c = place(&pool, w.owner, w.map_id, common::SYS_C).await;
    let j = place(&pool, w.owner, w.map_id, 31000001).await;
    set_pinned(
        &pool,
        w.owner,
        SetPinned {
            map_id: w.map_id,
            map_solar_system_id: a,
            value: true,
        },
    )
    .await
    .unwrap();

    let dead = connect(&pool, w.owner, w.map_id, a, j).await.id;
    let gate = connect_kind(&pool, w.owner, w.map_id, a, b, ConnectionType::Stargate)
        .await
        .id;
    let young = connect(&pool, w.owner, w.map_id, b, c).await.id;
    let sig = link_signature_row(&pool, w.map_id, dead).await;
    for id in [dead, gate] {
        age_by(&pool, id, 3 * 24 + 1).await;
    }
    age_by(&pool, young, 3 * 24 - 1).await;

    assert_eq!(expire_connections(&pool).await.unwrap(), 1);
    assert_eq!(expire_connections(&pool).await.unwrap(), 0);

    let left: Vec<i64> =
        sqlx::query_scalar("select id from map_connections where map_id = $1 order by id")
            .bind(w.map_id)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(left, vec![gate, young]);
    let placed: Vec<i64> =
        sqlx::query_scalar("select id from map_solar_systems where map_id = $1 order by id")
            .bind(w.map_id)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        placed,
        vec![a, b, c],
        "the stranded J-system goes, the pinned one stays"
    );

    let left: i64 = sqlx::query_scalar("select count(*) from signatures where id = $1")
        .bind(sig)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left, 0, "the dead hole's scan goes with it");

    let newest = list_history(&pool, w.owner, w.map_id)
        .await
        .unwrap()
        .entries
        .remove(0);
    assert_eq!(newest.kind, "connections.expired");
    assert_eq!(newest.character_id, None);
}

/// When a row was made and when its lifetime was last marked.
async fn clocks_of(
    pool: &PgPool,
    table: &str,
    id: i64,
) -> (
    chrono::DateTime<chrono::Utc>,
    Option<chrono::DateTime<chrono::Utc>>,
) {
    let sql = match table {
        "map_connections" => {
            "select created_at, time_status_updated_at from tab_connections where id = $1"
        }
        _ => "select created_at, time_status_updated_at from tab_signatures where id = $1",
    };
    sqlx::query_as(sql)
        .bind(id)
        .fetch_one(pool)
        .await
        .expect("run query")
}

/// Undoing a removal puts the hole and the scan back as old as they were and EOL since when
/// they were, so the ageing and the three-day expiry carry on rather than start over.
#[tokio::test]
async fn an_undone_removal_keeps_its_clocks() {
    use wormholesystems::maps::history::{MapIdBody, undo};
    use wormholesystems::maps::signatures::{RemoveSignature, remove_signature};
    let (pool, _db) = common::db::fresh().await;

    let w = world(&pool).await;
    let a = place(&pool, w.owner, w.map_id, SYS_A).await;
    let b = place(&pool, w.owner, w.map_id, SYS_B).await;
    let conn = connect(&pool, w.owner, w.map_id, a, b).await.id;
    sqlx::query("update wormholes set time_status = 'eol' where id = (select wormhole_id from map_connections where id = $1)")
        .bind(conn)
        .execute(&pool)
        .await
        .unwrap();
    age_by(&pool, conn, 30).await;
    marked_ago(&pool, conn, 5).await;
    let sig = raw_signature(&pool, w.map_id, SYS_B, "XYZ-987", Some("eol"), None).await;
    sqlx::query(
        "with aged as (
             update signatures set created_at = now() - interval '2 days' where id = $1
             returning wormhole_id
         )
         update wormholes w set time_status_updated_at = now() - interval '3 hours'
         from aged where w.id = aged.wormhole_id",
    )
    .bind(sig)
    .execute(&pool)
    .await
    .unwrap();
    let connection_clocks = clocks_of(&pool, "map_connections", conn).await;
    let signature_clocks = clocks_of(&pool, "signatures", sig).await;

    remove_connection(
        &pool,
        w.owner,
        RemoveConnection {
            map_id: w.map_id,
            connection_id: conn,
        },
    )
    .await
    .unwrap();
    undo(&pool, w.owner, MapIdBody { map_id: w.map_id })
        .await
        .unwrap();
    assert_eq!(
        clocks_of(&pool, "map_connections", conn).await,
        connection_clocks
    );

    remove_signature(
        &pool,
        w.owner,
        RemoveSignature {
            map_id: w.map_id,
            signature_pk: sig,
        },
    )
    .await
    .unwrap();
    undo(&pool, w.owner, MapIdBody { map_id: w.map_id })
        .await
        .unwrap();
    assert_eq!(clocks_of(&pool, "signatures", sig).await, signature_clocks);
}

/// Every row a sweep can take, as JSON: the placements, the edges, their signatures and
/// their jumps. `updated_at` is a write stamp, not state.
async fn swept_rows(pool: &PgPool, map_id: i64) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    for sql in [
        "select coalesce(jsonb_agg(to_jsonb(t) - 'updated_at' order by t.id), '[]')
         from map_solar_systems t where map_id = $1",
        "select coalesce(jsonb_agg(to_jsonb(t) - 'updated_at' - 'updated_by' - 'wormhole_id'
                    order by t.id), '[]')
         from tab_connections t where map_id = $1",
        "select coalesce(jsonb_agg(to_jsonb(t) - 'updated_at' - 'updated_by' - 'wormhole_id'
                    - 'seen_at'
                    order by t.id), '[]')
         from tab_signatures t where map_id = $1",
        "select coalesce(jsonb_agg(to_jsonb(t) - 'updated_at' order by t.id), '[]')
         from map_connection_jumps t where map_id = $1",
    ] {
        out.push(
            sqlx::query_scalar(sql)
                .bind(map_id)
                .fetch_one(pool)
                .await
                .expect("run query"),
        );
    }
    out
}

/// A clean that takes several holes at once, each with its signature and jumps, and the
/// placements they strand, comes back whole in one undo and goes again on redo.
#[tokio::test]
async fn sweeping_several_connections_undoes_as_one() {
    use wormholesystems::maps::connection::{CleanStaleConnections, clean_stale_connections};
    use wormholesystems::maps::history::{MapIdBody, redo, undo};
    let (pool, _db) = common::db::fresh().await;

    let w = world(&pool).await;
    seed_wormhole_system(&pool, 31000001, 3).await;
    seed_wormhole_system(&pool, 31000002, 4).await;
    let a = place(&pool, w.owner, w.map_id, SYS_A).await;
    let b = place(&pool, w.owner, w.map_id, SYS_B).await;
    let j1 = place(&pool, w.owner, w.map_id, 31000001).await;
    let j2 = place(&pool, w.owner, w.map_id, 31000002).await;
    let mut dying = Vec::new();
    for (from, to) in [(a, j1), (b, j2), (a, b)] {
        dying.push(connect(&pool, w.owner, w.map_id, from, to).await.id);
    }
    for (n, conn) in dying.iter().enumerate() {
        sqlx::query("update wormholes set time_status = 'critical' where id = (select wormhole_id from map_connections where id = $1)")
            .bind(conn)
            .execute(&pool)
            .await
            .unwrap();
        raw_signature(
            &pool,
            w.map_id,
            SYS_A,
            &format!("ABC-{n:03}"),
            None,
            Some(*conn),
        )
        .await;
        for mass in [1_000_000_i64, 2_000_000] {
            sqlx::query(
                "insert into map_connection_jumps
                     (map_id, connection_id, character_id, from_solar_system_id,
                      to_solar_system_id, mass)
                 values ($1, $2, 1001, $3, $4, $5)",
            )
            .bind(w.map_id)
            .bind(conn)
            .bind(SYS_A)
            .bind(SYS_B)
            .bind(mass)
            .execute(&pool)
            .await
            .unwrap();
        }
        marked_ago(&pool, *conn, 2).await;
    }
    let before = swept_rows(&pool, w.map_id).await;

    let removed =
        clean_stale_connections(&pool, w.owner, CleanStaleConnections { map_id: w.map_id })
            .await
            .unwrap();
    assert_eq!(removed, 3);
    let after = swept_rows(&pool, w.map_id).await;
    assert_eq!(after[1], serde_json::json!([]), "every edge went");
    assert_eq!(after[3], serde_json::json!([]), "and their jumps with them");

    let body = MapIdBody { map_id: w.map_id };
    undo(&pool, w.owner, body.clone()).await.unwrap();
    assert_eq!(swept_rows(&pool, w.map_id).await, before);
    redo(&pool, w.owner, body.clone()).await.unwrap();
    assert_eq!(swept_rows(&pool, w.map_id).await, after);
    undo(&pool, w.owner, body).await.unwrap();
    assert_eq!(swept_rows(&pool, w.map_id).await, before);
}

#[tokio::test]
async fn an_edge_that_becomes_a_stargate_lets_go_of_its_hole() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    let a = place(&pool, w.owner, w.map_id, SYS_A).await;
    let b = place(&pool, w.owner, w.map_id, SYS_B).await;
    let connection_id = connect(&pool, w.owner, w.map_id, a, b).await.id;
    let holes = || async {
        sqlx::query_scalar::<_, i64>("select count(*) from wormholes")
            .fetch_one(&pool)
            .await
            .unwrap()
    };
    assert_eq!(holes().await, 1);

    set_connection_status(
        &pool,
        w.owner,
        SetConnectionStatus {
            map_id: w.map_id,
            connection_id,
            kind: Some(ConnectionType::Stargate),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(holes().await, 0);
}

/// A connection names who drew it and who changed it last, the state of its hole included,
/// and one that is put back keeps whoever drew it.
#[tokio::test]
async fn a_connection_names_who_drew_it_and_who_changed_it_last() {
    use wormholesystems::maps::history::{MapIdBody, undo};
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    let other = member_with_role(&pool, w.owner, w.map_id, 1002, 2002, Role::Member).await;
    let a = place(&pool, w.owner, w.map_id, SYS_A).await;
    let b = place(&pool, w.owner, w.map_id, SYS_B).await;
    let authors = async |id: i64| -> (Option<i64>, Option<i64>) {
        sqlx::query_as("select created_by, updated_by from tab_connections where id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap()
    };

    let conn = connect(&pool, w.owner, w.map_id, a, b).await;
    assert_eq!(authors(conn.id).await, (Some(1001), Some(1001)));
    assert!(conn.created_by.is_some(), "by name, for the map");

    set_connection_status(
        &pool,
        other,
        SetConnectionStatus {
            map_id: w.map_id,
            connection_id: conn.id,
            mass_status: Some(Some(MassStatus::Critical)),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(authors(conn.id).await, (Some(1001), Some(1002)));

    remove_connection(
        &pool,
        other,
        RemoveConnection {
            map_id: w.map_id,
            connection_id: conn.id,
        },
    )
    .await
    .unwrap();
    undo(&pool, other, MapIdBody { map_id: w.map_id })
        .await
        .unwrap();
    assert_eq!(authors(conn.id).await.0, Some(1001));
}
