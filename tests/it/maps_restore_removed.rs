//! Rolling back into a chain: what taking systems off the map set aside, and bringing it
//! back. A system that returns comes back empty, and the rest is an offer.

use crate::common;

use common::map::{connect, place, place_at, scan};
use common::{SYS_A, SYS_B, SYS_C, world};
use sqlx::PgPool;
use wormholesystems::maps::connection::{
    RemoveConnection, SetConnectionStatus, remove_connection, set_connection_status,
};
use wormholesystems::maps::history::{MapIdBody, redo, undo};
use wormholesystems::maps::map::{GetMap, get_map};
use wormholesystems::maps::removed::{
    DismissRemoved, RestoreRemoved, dismiss_removed, expire_removed, removed_offer, restore_removed,
};
use wormholesystems::maps::signatures::{
    LinkSignature, PasteSignatures, PastedSignature, RemoveSignature, Signature, link_signature,
    list_signatures, paste_signatures, remove_signature,
};
use wormholesystems::maps::solar_system::{RemoveSystems, remove_systems};
use wormholesystems::maps::tabs::{CreateTab, create_tab};
use wormholesystems::maps::{Actor, MapError, MapSystemView, MapView, MassStatus, SignatureGroup};

async fn view(pool: &PgPool, actor: Actor, map_id: i64) -> MapView {
    get_map(pool, actor, GetMap { map_id }).await.unwrap()
}

async fn signatures(pool: &PgPool, actor: Actor, map_id: i64) -> Vec<Signature> {
    list_signatures(pool, actor, map_id).await.unwrap()
}

async fn link(pool: &PgPool, actor: Actor, map_id: i64, signature_pk: i64, connection_id: i64) {
    link_signature(
        pool,
        actor,
        LinkSignature {
            map_id,
            signature_pk,
            connection_id,
        },
    )
    .await
    .unwrap();
}

async fn remove(pool: &PgPool, actor: Actor, map_id: i64, ids: &[i64]) {
    remove_systems(
        pool,
        actor,
        RemoveSystems {
            map_id,
            map_solar_system_ids: ids.to_vec(),
        },
    )
    .await
    .unwrap();
}

async fn site(pool: &PgPool, actor: Actor, map_id: i64, system: i64, id: &str) {
    paste_signatures(
        pool,
        actor,
        PasteSignatures {
            map_id,
            solar_system_id: system,
            signatures: vec![PastedSignature {
                signature_id: id.into(),
                group: Some(SignatureGroup::Data),
                signature_type_id: None,
                name: Some("Unsecured Frontier Database".into()),
            }],
        },
    )
    .await
    .unwrap();
}

/// The placement a tab draws for a solar system.
fn node(view: &MapView, system: i64) -> Option<(i64, f64, f64)> {
    view.systems.iter().find_map(|s| match *s {
        MapSystemView::System {
            id,
            solar_system_id,
            position_x,
            position_y,
            ..
        } if solar_system_id == system => Some((id, position_x, position_y)),
        _ => None,
    })
}

/// A chain A - B - C: both holes scanned at both ends and marked, B and C each with a
/// site of their own. Returns the placements.
async fn chain(pool: &PgPool, actor: Actor, map_id: i64) -> (i64, i64, i64) {
    let a = place_at(pool, actor, map_id, SYS_A, 0.0).await;
    let b = place_at(pool, actor, map_id, SYS_B, 400.0).await;
    let c = place_at(pool, actor, map_id, SYS_C, 800.0).await;
    let ab = connect(pool, actor, map_id, a, b).await.id;
    let bc = connect(pool, actor, map_id, b, c).await.id;
    for (system, id, connection) in [
        (SYS_A, "AAA-111", ab),
        (SYS_B, "BBB-111", ab),
        (SYS_B, "BBB-222", bc),
        (SYS_C, "CCC-111", bc),
    ] {
        let pk = scan(pool, actor, map_id, system, id).await;
        link(pool, actor, map_id, pk, connection).await;
    }
    set_connection_status(
        pool,
        actor,
        SetConnectionStatus {
            map_id,
            connection_id: bc,
            mass_status: Some(Some(MassStatus::Reduced)),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    site(pool, actor, map_id, SYS_B, "BBB-333").await;
    site(pool, actor, map_id, SYS_C, "CCC-222").await;
    (a, b, c)
}

#[tokio::test]
async fn a_removed_chain_comes_back_whole_when_asked() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    let (_, b, c) = chain(&pool, w.owner, w.map_id).await;

    remove(&pool, w.owner, w.map_id, &[b, c]).await;
    // Gone from the map, the far end of the first hole with them.
    let v = view(&pool, w.owner, w.map_id).await;
    assert_eq!(v.systems.len(), 1);
    assert!(v.connections.is_empty());
    assert!(signatures(&pool, w.owner, w.map_id).await.is_empty());
    // Nothing is offered while nothing has come back: not on the system that stayed,
    // and not on one that is off the map.
    for system in [SYS_A, SYS_C] {
        assert_eq!(
            removed_offer(&pool, w.owner, w.map_id, system)
                .await
                .unwrap(),
            None
        );
    }

    // Rolled back into B: it is on the map again somewhere else, and empty.
    let again = common::map::place_at(&pool, w.owner, w.map_id, SYS_B, 1000.0).await;
    assert_ne!(again, b);
    assert!(signatures(&pool, w.owner, w.map_id).await.is_empty());
    let offer = removed_offer(&pool, w.owner, w.map_id, SYS_B)
        .await
        .unwrap()
        .expect("an offer");
    assert_eq!(
        (offer.systems, offer.connections, offer.signatures),
        (1, 2, 6)
    );
    // The offer is B's. A, which the restore would reach, still says nothing.
    assert_eq!(
        removed_offer(&pool, w.owner, w.map_id, SYS_A)
            .await
            .unwrap(),
        None
    );

    let restored = restore_removed(
        &pool,
        w.owner,
        RestoreRemoved {
            map_id: w.map_id,
            solar_system_id: SYS_B,
        },
    )
    .await
    .unwrap();
    assert_eq!(restored, 1 + 2 + 6);

    let v = view(&pool, w.owner, w.map_id).await;
    assert_eq!(v.systems.len(), 3);
    assert_eq!(v.connections.len(), 2);
    // C comes back where it was from B, which now sits 600 further along.
    assert_eq!(node(&v, SYS_C).map(|n| n.1), Some(1400.0));
    // The holes are the holes they were: linked at both ends, and still reduced.
    let sigs = signatures(&pool, w.owner, w.map_id).await;
    assert_eq!(sigs.len(), 6);
    let linked = |id: &str| {
        sigs.iter()
            .find(|s| s.signature_id == id)
            .and_then(|s| s.connection_id)
    };
    assert!(linked("AAA-111").is_some());
    assert_eq!(linked("AAA-111"), linked("BBB-111"));
    assert_eq!(linked("BBB-222"), linked("CCC-111"));
    let reduced = sigs.iter().find(|s| s.signature_id == "CCC-111").unwrap();
    assert_eq!(reduced.mass_status, Some(MassStatus::Reduced));
    // Nothing left to offer.
    assert_eq!(
        removed_offer(&pool, w.owner, w.map_id, SYS_B)
            .await
            .unwrap(),
        None
    );

    // One step back takes it all away again, and it is on offer once more.
    undo(&pool, w.owner, MapIdBody { map_id: w.map_id })
        .await
        .unwrap();
    let v = view(&pool, w.owner, w.map_id).await;
    assert_eq!(v.systems.len(), 2);
    assert!(v.connections.is_empty());
    assert!(signatures(&pool, w.owner, w.map_id).await.is_empty());
    let offer = removed_offer(&pool, w.owner, w.map_id, SYS_B)
        .await
        .unwrap()
        .expect("an offer again");
    assert_eq!((offer.systems, offer.signatures), (1, 6));

    // Restored a second time, C lands where it just was, not shifted once more.
    restore_removed(
        &pool,
        w.owner,
        RestoreRemoved {
            map_id: w.map_id,
            solar_system_id: SYS_B,
        },
    )
    .await
    .unwrap();
    let v = view(&pool, w.owner, w.map_id).await;
    assert_eq!(node(&v, SYS_C).map(|n| n.1), Some(1400.0));
}

#[tokio::test]
async fn a_dismissed_offer_is_gone_for_good() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    let (_, b, c) = chain(&pool, w.owner, w.map_id).await;
    remove(&pool, w.owner, w.map_id, &[b, c]).await;
    place(&pool, w.owner, w.map_id, SYS_B).await;
    assert!(
        removed_offer(&pool, w.owner, w.map_id, SYS_B)
            .await
            .unwrap()
            .is_some()
    );

    dismiss_removed(
        &pool,
        w.owner,
        DismissRemoved {
            map_id: w.map_id,
            solar_system_id: SYS_B,
        },
    )
    .await
    .unwrap();

    assert_eq!(
        removed_offer(&pool, w.owner, w.map_id, SYS_B)
            .await
            .unwrap(),
        None
    );
    let left: i64 = sqlx::query_scalar(
        "select (select count(*) from removed_nodes) + (select count(*) from removed_connections)
              + (select count(*) from removed_signatures)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(left, 0);
    // C, put back later, is a system like any other.
    place(&pool, w.owner, w.map_id, SYS_C).await;
    assert_eq!(
        removed_offer(&pool, w.owner, w.map_id, SYS_C)
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn a_chain_removed_too_long_ago_is_not_offered_or_restored() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    let (_, b, c) = chain(&pool, w.owner, w.map_id).await;
    remove(&pool, w.owner, w.map_id, &[b, c]).await;
    place(&pool, w.owner, w.map_id, SYS_B).await;
    for sql in [
        "update removed_nodes set removed_at = now() - interval '49 hours'",
        "update removed_connections set removed_at = now() - interval '49 hours'",
        "update removed_signatures set removed_at = now() - interval '49 hours'",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }

    // Before any sweep has run.
    assert_eq!(
        removed_offer(&pool, w.owner, w.map_id, SYS_B)
            .await
            .unwrap(),
        None
    );
    assert!(matches!(
        restore_removed(
            &pool,
            w.owner,
            RestoreRemoved {
                map_id: w.map_id,
                solar_system_id: SYS_B,
            },
        )
        .await,
        Err(MapError::Conflict(_)),
    ));
}

#[tokio::test]
async fn undoing_the_removal_leaves_nothing_on_offer() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    let (_, b, c) = chain(&pool, w.owner, w.map_id).await;

    remove(&pool, w.owner, w.map_id, &[b, c]).await;
    undo(&pool, w.owner, MapIdBody { map_id: w.map_id })
        .await
        .unwrap();

    let v = view(&pool, w.owner, w.map_id).await;
    assert_eq!(v.systems.len(), 3);
    assert_eq!(v.connections.len(), 2);
    assert_eq!(signatures(&pool, w.owner, w.map_id).await.len(), 6);
    for system in [SYS_A, SYS_B, SYS_C] {
        assert_eq!(
            removed_offer(&pool, w.owner, w.map_id, system)
                .await
                .unwrap(),
            None
        );
    }
    let left: i64 = sqlx::query_scalar(
        "select (select count(*) from removed_nodes) + (select count(*) from removed_connections)
              + (select count(*) from removed_signatures)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn a_restore_passes_over_what_is_on_the_map_again() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    let (a, b, c) = chain(&pool, w.owner, w.map_id).await;
    remove(&pool, w.owner, w.map_id, &[b, c]).await;

    // B is back, connected to A by hand, with one of its old signatures scanned again.
    let again = place_at(&pool, w.owner, w.map_id, SYS_B, 400.0).await;
    connect(&pool, w.owner, w.map_id, a, again).await;
    let rescanned = scan(&pool, w.owner, w.map_id, SYS_B, "BBB-222").await;

    restore_removed(
        &pool,
        w.owner,
        RestoreRemoved {
            map_id: w.map_id,
            solar_system_id: SYS_B,
        },
    )
    .await
    .unwrap();

    let v = view(&pool, w.owner, w.map_id).await;
    assert_eq!(v.systems.len(), 3);
    // One edge between A and B, not two.
    assert_eq!(v.connections.len(), 2);
    let sigs = signatures(&pool, w.owner, w.map_id).await;
    assert_eq!(sigs.len(), 6);
    // The scan made since is the one that stays.
    assert!(sigs.iter().any(|s| s.id == rescanned));
}

#[tokio::test]
async fn a_scan_deleted_by_hand_and_a_rolled_hole_are_gone_for_good() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    chain(&pool, w.owner, w.map_id).await;

    let sigs = signatures(&pool, w.owner, w.map_id).await;
    let own_site = sigs
        .iter()
        .find(|s| s.signature_id == "BBB-333")
        .unwrap()
        .id;
    remove_signature(
        &pool,
        w.owner,
        RemoveSignature {
            map_id: w.map_id,
            signature_pk: own_site,
        },
    )
    .await
    .unwrap();
    let rolled = sigs
        .iter()
        .find(|s| s.signature_id == "BBB-222")
        .and_then(|s| s.connection_id)
        .unwrap();
    remove_connection(
        &pool,
        w.owner,
        RemoveConnection {
            map_id: w.map_id,
            connection_id: rolled,
        },
    )
    .await
    .unwrap();

    let set_aside: i64 = sqlx::query_scalar(
        "select (select count(*) from removed_connections)
              + (select count(*) from removed_signatures)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(set_aside, 0);
    for system in [SYS_B, SYS_C] {
        assert_eq!(
            removed_offer(&pool, w.owner, w.map_id, system)
                .await
                .unwrap(),
            None
        );
    }
    assert!(matches!(
        restore_removed(
            &pool,
            w.owner,
            RestoreRemoved {
                map_id: w.map_id,
                solar_system_id: SYS_B,
            },
        )
        .await,
        Err(MapError::Conflict(_)),
    ));
}

#[tokio::test]
async fn a_paste_brings_back_the_signatures_it_names_and_no_others() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    let (_, b, c) = chain(&pool, w.owner, w.map_id).await;
    remove(&pool, w.owner, w.map_id, &[b, c]).await;
    place(&pool, w.owner, w.map_id, SYS_B).await;

    paste_signatures(
        &pool,
        w.owner,
        PasteSignatures {
            map_id: w.map_id,
            solar_system_id: SYS_B,
            signatures: vec![
                PastedSignature {
                    signature_id: "BBB-222".into(),
                    group: None,
                    signature_type_id: None,
                    name: None,
                },
                PastedSignature {
                    signature_id: "NEW-001".into(),
                    group: None,
                    signature_type_id: None,
                    name: None,
                },
            ],
        },
    )
    .await
    .unwrap();

    let sigs = signatures(&pool, w.owner, w.map_id).await;
    let ids: Vec<&str> = sigs.iter().map(|s| s.signature_id.as_str()).collect();
    assert_eq!(ids, ["BBB-222", "NEW-001"]);
    // What was known of the one that came back came with it.
    let back = &sigs[0];
    assert_eq!(back.group, SignatureGroup::Wormhole);
    assert_eq!(back.mass_status, Some(MassStatus::Reduced));
    // The rest is still there to restore.
    let offer = removed_offer(&pool, w.owner, w.map_id, SYS_B)
        .await
        .unwrap()
        .expect("the rest");
    assert_eq!(offer.signatures, 5);

    // Undoing the paste takes the revived one away with the new one, and it is on offer
    // again with the rest.
    undo(&pool, w.owner, MapIdBody { map_id: w.map_id })
        .await
        .unwrap();
    assert!(signatures(&pool, w.owner, w.map_id).await.is_empty());
    let offer = removed_offer(&pool, w.owner, w.map_id, SYS_B)
        .await
        .unwrap()
        .expect("all of it again");
    assert_eq!(offer.signatures, 6);
    redo(&pool, w.owner, MapIdBody { map_id: w.map_id })
        .await
        .unwrap();
    assert_eq!(signatures(&pool, w.owner, w.map_id).await.len(), 2);
}

#[tokio::test]
async fn what_was_set_aside_too_long_ago_is_swept() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    let (_, b, c) = chain(&pool, w.owner, w.map_id).await;
    remove(&pool, w.owner, w.map_id, &[b, c]).await;
    let holes: i64 = sqlx::query_scalar("select count(*) from wormholes")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(holes, 2, "kept while something set aside points at them");

    assert_eq!(expire_removed(&pool).await.unwrap(), 0);
    for sql in [
        "update removed_nodes set removed_at = now() - interval '49 hours'",
        "update removed_connections set removed_at = now() - interval '49 hours'",
        "update removed_signatures set removed_at = now() - interval '49 hours'",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    assert_eq!(expire_removed(&pool).await.unwrap(), 2 + 2 + 6);
    let holes: i64 = sqlx::query_scalar("select count(*) from wormholes")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(holes, 0);
}

#[tokio::test]
async fn a_system_another_tab_still_draws_keeps_its_signatures() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    let other = create_tab(
        &pool,
        w.owner,
        CreateTab {
            map_id: w.map_id,
            name: "Other".into(),
        },
    )
    .await
    .unwrap()
    .id;
    let here = place(&pool, w.owner, w.map_id, SYS_A).await;
    place(&pool, w.owner, other, SYS_A).await;
    site(&pool, w.owner, w.map_id, SYS_A, "AAA-111").await;

    remove(&pool, w.owner, w.map_id, &[here]).await;
    assert_eq!(signatures(&pool, w.owner, other).await.len(), 1);

    // Off the last tab, they go with it.
    let there = node(&view(&pool, w.owner, other).await, SYS_A).unwrap().0;
    remove(&pool, w.owner, other, &[there]).await;
    assert!(signatures(&pool, w.owner, other).await.is_empty());
    place(&pool, w.owner, other, SYS_A).await;
    let offer = removed_offer(&pool, w.owner, other, SYS_A)
        .await
        .unwrap()
        .expect("an offer");
    assert_eq!((offer.systems, offer.signatures), (0, 1));
}
