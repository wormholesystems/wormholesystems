//! Paste reconciliation (legacy upsert semantics), the delete cascades, and expiry.

use crate::common;

use common::catalog::seed_catalog;
use common::map::place;
use common::{SYS_A, SYS_B, member_with_role, world};
use sqlx::PgPool;
use wormholesystems::maps::connection::{AddConnection, add_connection};
use wormholesystems::maps::map::{GetMap, get_map};
use wormholesystems::maps::signatures::{
    AddSignature, LinkSignature, PasteSignatures, PastedSignature, RemoveSignature,
    RemoveSignatures, Signature, UpdateSignature, add_signature, expire_signatures, link_signature,
    list_signatures, paste_signatures, remove_signature, remove_signatures, update_signature,
};
use wormholesystems::maps::solar_system::{RemoveSystem, remove_system};
use wormholesystems::maps::{
    Actor, ConnectionType, MapError, MapSystemView, Role, SignatureGroup, TimeStatus, WormholeSize,
};

async fn sig_by_id(pool: &PgPool, actor: Actor, map_id: i64, sid: &str) -> Option<Signature> {
    list_signatures(pool, actor, map_id)
        .await
        .expect("list_signatures")
        .into_iter()
        .find(|s| s.signature_id == sid)
}

#[tokio::test]
async fn paste_upserts_without_deleting() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    seed_catalog(&pool).await;
    place(&pool, w.owner, w.map_id, SYS_A).await;

    // An existing typed wormhole sig, plus a stray one the next paste won't mention.
    add_signature(
        &pool,
        w.owner,
        AddSignature {
            map_id: w.map_id,
            solar_system_id: SYS_A,
            signature_id: "WHX-001".into(),
            group: SignatureGroup::Wormhole,
            signature_type_id: Some(500),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    add_signature(
        &pool,
        w.owner,
        AddSignature {
            map_id: w.map_id,
            solar_system_id: SYS_A,
            signature_id: "OLD-001".into(),
            group: SignatureGroup::Combat,
            ..Default::default()
        },
    )
    .await
    .unwrap();

    paste_signatures(
        &pool,
        w.owner,
        PasteSignatures {
            map_id: w.map_id,
            solar_system_id: SYS_A,
            signatures: vec![
                // Repaste of the wormhole: no type from the scanner, name present.
                PastedSignature {
                    signature_id: "WHX-001".into(),
                    group: Some(SignatureGroup::Wormhole),
                    signature_type_id: None,
                    name: Some("Unstable Wormhole".into()),
                },
                // New site with a matched catalog type.
                PastedSignature {
                    signature_id: "DAT-001".into(),
                    group: Some(SignatureGroup::Data),
                    signature_type_id: Some(600),
                    name: None,
                },
                // Unclassified row: no group at all.
                PastedSignature {
                    signature_id: "UNK-001".into(),
                    group: None,
                    signature_type_id: None,
                    name: None,
                },
            ],
        },
    )
    .await
    .unwrap();

    // The wormhole kept its manually chosen type; the stray sig was NOT deleted.
    let wh = sig_by_id(&pool, w.owner, w.map_id, "WHX-001")
        .await
        .unwrap();
    assert_eq!(wh.signature_type_id, Some(500));
    assert!(
        sig_by_id(&pool, w.owner, w.map_id, "OLD-001")
            .await
            .is_some()
    );
    let dat = sig_by_id(&pool, w.owner, w.map_id, "DAT-001")
        .await
        .unwrap();
    assert_eq!(dat.signature_type_id, Some(600));
    let unk = sig_by_id(&pool, w.owner, w.map_id, "UNK-001")
        .await
        .unwrap();
    assert_eq!(unk.group, SignatureGroup::Unknown);

    // A later classified repaste of the unknown row keeps working; an unclassified
    // repaste of a classified row keeps the existing group.
    paste_signatures(
        &pool,
        w.owner,
        PasteSignatures {
            map_id: w.map_id,
            solar_system_id: SYS_A,
            signatures: vec![PastedSignature {
                signature_id: "DAT-001".into(),
                group: None,
                signature_type_id: None,
                name: None,
            }],
        },
    )
    .await
    .unwrap();
    let dat = sig_by_id(&pool, w.owner, w.map_id, "DAT-001")
        .await
        .unwrap();
    assert_eq!(dat.group, SignatureGroup::Data);
    assert_eq!(dat.signature_type_id, Some(600));
}

#[tokio::test]
async fn paste_recategorize_clears_link_and_validates_ids() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    seed_catalog(&pool).await;
    let a = place(&pool, w.owner, w.map_id, SYS_A).await;
    let b = place(&pool, w.owner, w.map_id, SYS_B).await;
    let conn = add_connection(
        &pool,
        w.owner,
        AddConnection {
            map_id: w.map_id,
            from_system: a,
            to_system: b,
            kind: ConnectionType::Wormhole,
            size: None,
        },
    )
    .await
    .unwrap();

    let sig = add_signature(
        &pool,
        w.owner,
        AddSignature {
            map_id: w.map_id,
            solar_system_id: SYS_A,
            signature_id: "WHX-002".into(),
            group: SignatureGroup::Wormhole,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    link_signature(
        &pool,
        w.owner,
        LinkSignature {
            map_id: w.map_id,
            signature_pk: sig.id,
            connection_id: conn.id,
        },
    )
    .await
    .unwrap();

    // The scanner now says it's a data site: link dropped, connection itself survives.
    paste_signatures(
        &pool,
        w.owner,
        PasteSignatures {
            map_id: w.map_id,
            solar_system_id: SYS_A,
            signatures: vec![PastedSignature {
                signature_id: "WHX-002".into(),
                group: Some(SignatureGroup::Data),
                signature_type_id: None,
                name: Some("Some Data Site".into()),
            }],
        },
    )
    .await
    .unwrap();
    let sig = sig_by_id(&pool, w.owner, w.map_id, "WHX-002")
        .await
        .unwrap();
    assert_eq!(sig.group, SignatureGroup::Data);
    assert_eq!(sig.connection_id, None);
    assert_eq!(sig.name.as_deref(), Some("Some Data Site"));
    let conn_exists: bool =
        sqlx::query_scalar("select exists(select 1 from map_connections where id = $1)")
            .bind(conn.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(conn_exists);

    // Malformed scanner ids are rejected.
    let err = paste_signatures(
        &pool,
        w.owner,
        PasteSignatures {
            map_id: w.map_id,
            solar_system_id: SYS_A,
            signatures: vec![PastedSignature {
                signature_id: "TOOLONG-123".into(),
                group: None,
                signature_type_id: None,
                name: None,
            }],
        },
    )
    .await;
    assert!(matches!(err, Err(MapError::Validation(_))));
}

/// A paste that identifies a linked hole's type sets the connection's size from it.
#[tokio::test]
async fn paste_identifying_a_linked_hole_sets_its_size() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    seed_catalog(&pool).await;
    let a = place(&pool, w.owner, w.map_id, SYS_A).await;
    let b = place(&pool, w.owner, w.map_id, SYS_B).await;
    let conn = add_connection(
        &pool,
        w.owner,
        AddConnection {
            map_id: w.map_id,
            from_system: a,
            to_system: b,
            kind: ConnectionType::Wormhole,
            size: Some(WormholeSize::Large),
        },
    )
    .await
    .unwrap();
    let sig = add_signature(
        &pool,
        w.owner,
        AddSignature {
            map_id: w.map_id,
            solar_system_id: SYS_A,
            signature_id: "WHX-001".into(),
            group: SignatureGroup::Wormhole,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let linked = link_signature(
        &pool,
        w.owner,
        LinkSignature {
            map_id: w.map_id,
            signature_pk: sig.id,
            connection_id: conn.id,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        linked.size,
        Some(WormholeSize::Large),
        "untyped, nothing locks"
    );

    paste_signatures(
        &pool,
        w.owner,
        PasteSignatures {
            map_id: w.map_id,
            solar_system_id: SYS_A,
            signatures: vec![PastedSignature {
                signature_id: "WHX-001".into(),
                group: Some(SignatureGroup::Wormhole),
                signature_type_id: Some(510),
                name: None,
            }],
        },
    )
    .await
    .unwrap();

    let sig = sig_by_id(&pool, w.owner, w.map_id, "WHX-001")
        .await
        .unwrap();
    assert_eq!(sig.signature_type_id, Some(510));
    assert_eq!(sig.size, Some(WormholeSize::Medium), "C247 dictates medium");
    let connection = get_map(&pool, w.owner, GetMap { map_id: w.map_id })
        .await
        .unwrap()
        .connections
        .into_iter()
        .find(|c| c.id == conn.id)
        .unwrap();
    assert_eq!(connection.size, Some(WormholeSize::Medium));
}

#[tokio::test]
async fn update_group_change_clears_type_link_and_state() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    seed_catalog(&pool).await;
    let a = place(&pool, w.owner, w.map_id, SYS_A).await;
    let b = place(&pool, w.owner, w.map_id, SYS_B).await;
    let conn = add_connection(
        &pool,
        w.owner,
        AddConnection {
            map_id: w.map_id,
            from_system: a,
            to_system: b,
            kind: ConnectionType::Wormhole,
            size: None,
        },
    )
    .await
    .unwrap();
    let sig = add_signature(
        &pool,
        w.owner,
        AddSignature {
            map_id: w.map_id,
            solar_system_id: SYS_A,
            signature_id: "WHX-003".into(),
            group: SignatureGroup::Wormhole,
            signature_type_id: Some(500),
            time_status: Some(wormholesystems::maps::TimeStatus::Eol),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    link_signature(
        &pool,
        w.owner,
        LinkSignature {
            map_id: w.map_id,
            signature_pk: sig.id,
            connection_id: conn.id,
        },
    )
    .await
    .unwrap();

    let updated = update_signature(
        &pool,
        w.owner,
        UpdateSignature {
            map_id: w.map_id,
            signature_pk: sig.id,
            group: Some(SignatureGroup::Relic),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(updated.group, SignatureGroup::Relic);
    assert_eq!(updated.signature_type_id, None);
    assert_eq!(updated.connection_id, None);
    assert_eq!(updated.time_status, None);

    // A type from the wrong category is rejected.
    let err = update_signature(
        &pool,
        w.owner,
        UpdateSignature {
            map_id: w.map_id,
            signature_pk: sig.id,
            signature_type_id: Some(Some(500)),
            ..Default::default()
        },
    )
    .await;
    assert!(matches!(err, Err(MapError::Validation(_))));
}

#[tokio::test]
async fn remove_cascades_connection_unless_side_survivor() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    let a = place(&pool, w.owner, w.map_id, SYS_A).await;
    let b = place(&pool, w.owner, w.map_id, SYS_B).await;
    let conn = add_connection(
        &pool,
        w.owner,
        AddConnection {
            map_id: w.map_id,
            from_system: a,
            to_system: b,
            kind: ConnectionType::Wormhole,
            size: None,
        },
    )
    .await
    .unwrap();

    let mut pks = Vec::new();
    for sid in ["WHX-004", "WHX-005"] {
        let sig = add_signature(
            &pool,
            w.owner,
            AddSignature {
                map_id: w.map_id,
                solar_system_id: SYS_A,
                signature_id: sid.into(),
                group: SignatureGroup::Wormhole,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        link_signature(
            &pool,
            w.owner,
            LinkSignature {
                map_id: w.map_id,
                signature_pk: sig.id,
                connection_id: conn.id,
            },
        )
        .await
        .unwrap();
        pks.push(sig.id);
    }

    // First delete: a same-side sibling still references the connection → it survives.
    let out = remove_signature(
        &pool,
        w.owner,
        RemoveSignature {
            map_id: w.map_id,
            signature_pk: pks[0],
        },
    )
    .await
    .unwrap();
    assert_eq!(out.removed_connection_id, None);

    // Second delete: last same-side sig → connection goes.
    let out = remove_signature(
        &pool,
        w.owner,
        RemoveSignature {
            map_id: w.map_id,
            signature_pk: pks[1],
        },
    )
    .await
    .unwrap();
    assert_eq!(out.removed_connection_id, Some(conn.id));
    let conn_exists: bool =
        sqlx::query_scalar("select exists(select 1 from map_connections where id = $1)")
            .bind(conn.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!conn_exists);
}

#[tokio::test]
async fn bulk_remove_cascades_and_cleans_orphan_endpoints() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    let a = place(&pool, w.owner, w.map_id, SYS_A).await;
    let b = place(&pool, w.owner, w.map_id, SYS_B).await;
    let conn = add_connection(
        &pool,
        w.owner,
        AddConnection {
            map_id: w.map_id,
            from_system: a,
            to_system: b,
            kind: ConnectionType::Wormhole,
            size: None,
        },
    )
    .await
    .unwrap();
    // Pin the near end so only the far end is orphan-eligible.
    sqlx::query("update map_solar_systems set is_pinned = true where id = $1")
        .bind(a)
        .execute(&pool)
        .await
        .unwrap();

    let sig = add_signature(
        &pool,
        w.owner,
        AddSignature {
            map_id: w.map_id,
            solar_system_id: SYS_A,
            signature_id: "WHX-006".into(),
            group: SignatureGroup::Wormhole,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    link_signature(
        &pool,
        w.owner,
        LinkSignature {
            map_id: w.map_id,
            signature_pk: sig.id,
            connection_id: conn.id,
        },
    )
    .await
    .unwrap();

    let out = remove_signatures(
        &pool,
        w.owner,
        RemoveSignatures {
            map_id: w.map_id,
            signature_pks: vec![sig.id],
        },
    )
    .await
    .unwrap();
    assert_eq!(out.systems, vec![SYS_A]);
    assert_eq!(out.removed_connection_ids, vec![conn.id]);
    assert_eq!(out.removed_placement_ids, vec![b]);

    let a_exists: bool =
        sqlx::query_scalar("select exists(select 1 from map_solar_systems where id = $1)")
            .bind(a)
            .fetch_one(&pool)
            .await
            .unwrap();
    let b_exists: bool =
        sqlx::query_scalar("select exists(select 1 from map_solar_systems where id = $1)")
            .bind(b)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(a_exists, "pinned endpoint must survive");
    assert!(!b_exists, "orphaned endpoint must be removed");
}

#[tokio::test]
async fn expiry_purges_stale_unlinked_signatures() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    let a = place(&pool, w.owner, w.map_id, SYS_A).await;
    let b = place(&pool, w.owner, w.map_id, SYS_B).await;
    let conn = add_connection(
        &pool,
        w.owner,
        AddConnection {
            map_id: w.map_id,
            from_system: a,
            to_system: b,
            kind: ConnectionType::Wormhole,
            size: None,
        },
    )
    .await
    .unwrap();

    for (sid, group) in [
        ("WHX-OLD", SignatureGroup::Wormhole),
        ("WHX-LNK", SignatureGroup::Wormhole),
        ("SIT-OLD", SignatureGroup::Data),
        ("SIT-NEW", SignatureGroup::Data),
    ] {
        add_signature(
            &pool,
            w.owner,
            AddSignature {
                map_id: w.map_id,
                solar_system_id: SYS_A,
                signature_id: sid.into(),
                group,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    }
    let linked = sig_by_id(&pool, w.owner, w.map_id, "WHX-LNK")
        .await
        .unwrap();
    link_signature(
        &pool,
        w.owner,
        LinkSignature {
            map_id: w.map_id,
            signature_pk: linked.id,
            connection_id: conn.id,
        },
    )
    .await
    .unwrap();

    // Age everything past the wormhole cutoff, and the old site past the site cutoff.
    sqlx::query(
        "update signatures set created_at = now() - interval '4 days',
                               seen_at = now() - interval '4 days'",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "update signatures set seen_at = now() - interval '8 days'
         where signature_id = 'SIT-OLD'",
    )
    .execute(&pool)
    .await
    .unwrap();

    let pairs = expire_signatures(&pool).await.unwrap();
    assert_eq!(pairs, vec![(w.map_id, SYS_A)]);

    assert!(
        sig_by_id(&pool, w.owner, w.map_id, "WHX-OLD")
            .await
            .is_none()
    );
    assert!(
        sig_by_id(&pool, w.owner, w.map_id, "SIT-OLD")
            .await
            .is_none()
    );
    assert!(
        sig_by_id(&pool, w.owner, w.map_id, "WHX-LNK")
            .await
            .is_some(),
        "linked wormholes never expire"
    );
    assert!(
        sig_by_id(&pool, w.owner, w.map_id, "SIT-NEW")
            .await
            .is_some(),
        "sites under 7 days stay"
    );
}

#[tokio::test]
async fn paste_files_faction_warfare_sites_under_their_own_group() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    seed_catalog(&pool).await;
    place(&pool, w.owner, w.map_id, SYS_A).await;

    // The scanner labels these anomalies "Factional Warfare Site - Combat Site" with a
    // type name that rotates with the war, so the parser sends the group and the raw name.
    paste_signatures(
        &pool,
        w.owner,
        PasteSignatures {
            map_id: w.map_id,
            solar_system_id: SYS_A,
            signatures: vec![PastedSignature {
                signature_id: "BUH-704".into(),
                group: Some(SignatureGroup::FactionWarfare),
                signature_type_id: None,
                name: Some("Minmatar Large NVY-1".into()),
            }],
        },
    )
    .await
    .unwrap();

    let sig = sig_by_id(&pool, w.owner, w.map_id, "BUH-704")
        .await
        .unwrap();
    assert_eq!(sig.group, SignatureGroup::FactionWarfare);
    assert_eq!(sig.signature_type_id, None);
    assert_eq!(sig.name.as_deref(), Some("Minmatar Large NVY-1"));
}

#[tokio::test]
async fn a_line_repeated_in_one_paste_merges_into_one_row() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    seed_catalog(&pool).await;
    place(&pool, w.owner, w.map_id, SYS_A).await;

    // The first line adds the row, the second merges over what the first wrote.
    paste_signatures(
        &pool,
        w.owner,
        PasteSignatures {
            map_id: w.map_id,
            solar_system_id: SYS_A,
            signatures: vec![
                PastedSignature {
                    signature_id: "DUP-001".into(),
                    group: Some(SignatureGroup::Data),
                    signature_type_id: Some(600),
                    name: Some("First".into()),
                },
                PastedSignature {
                    signature_id: "DUP-001".into(),
                    group: None,
                    signature_type_id: None,
                    name: Some("Second".into()),
                },
            ],
        },
    )
    .await
    .unwrap();

    let all = list_signatures(&pool, w.owner, w.map_id).await.unwrap();
    assert_eq!(
        all.iter().filter(|s| s.signature_id == "DUP-001").count(),
        1
    );
    let dup = sig_by_id(&pool, w.owner, w.map_id, "DUP-001")
        .await
        .unwrap();
    assert_eq!(dup.group, SignatureGroup::Data);
    // A site with only an unmatched name clears the type the first line set.
    assert_eq!(dup.signature_type_id, None);
    assert_eq!(dup.name.as_deref(), Some("Second"));
}

/// The placement's `signatures_pasted_at`, as the map read shows it.
async fn pasted_at(
    pool: &PgPool,
    actor: Actor,
    map_id: i64,
    placement: i64,
) -> Option<chrono::DateTime<chrono::Utc>> {
    let system = get_map(pool, actor, GetMap { map_id })
        .await
        .expect("get_map")
        .systems
        .into_iter()
        .find(|s| s.id() == placement)
        .expect("placement on the map");
    match system {
        MapSystemView::System {
            signatures_pasted_at,
            ..
        } => signatures_pasted_at,
        MapSystemView::Ghost { .. } => panic!("a placed system, not a ghost"),
    }
}

async fn paste_one(pool: &PgPool, actor: Actor, map_id: i64, sid: &str) {
    paste_signatures(
        pool,
        actor,
        PasteSignatures {
            map_id,
            solar_system_id: SYS_A,
            signatures: vec![PastedSignature {
                signature_id: sid.into(),
                group: None,
                signature_type_id: None,
                name: None,
            }],
        },
    )
    .await
    .expect("paste_signatures");
}

async fn undo(pool: &PgPool, actor: Actor, map_id: i64) {
    wormholesystems::maps::history::undo(
        pool,
        actor,
        wormholesystems::maps::history::MapIdBody { map_id },
    )
    .await
    .expect("undo");
}

#[tokio::test]
async fn a_paste_records_when_it_happened_and_undo_puts_the_old_time_back() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    let placement = place(&pool, w.owner, w.map_id, SYS_A).await;
    assert_eq!(pasted_at(&pool, w.owner, w.map_id, placement).await, None);

    paste_one(&pool, w.owner, w.map_id, "AAA-111").await;
    let first = pasted_at(&pool, w.owner, w.map_id, placement)
        .await
        .expect("set by the paste");

    // A hand edit is not a rescan.
    add_signature(
        &pool,
        w.owner,
        AddSignature {
            map_id: w.map_id,
            solar_system_id: SYS_A,
            signature_id: "BBB-222".into(),
            group: SignatureGroup::Data,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        pasted_at(&pool, w.owner, w.map_id, placement).await,
        Some(first)
    );

    // Pasting the same scan again still counts: the list was checked against it.
    paste_one(&pool, w.owner, w.map_id, "AAA-111").await;
    let second = pasted_at(&pool, w.owner, w.map_id, placement)
        .await
        .unwrap();
    assert!(second > first);

    undo(&pool, w.owner, w.map_id).await;
    assert_eq!(
        pasted_at(&pool, w.owner, w.map_id, placement).await,
        Some(first)
    );
    undo(&pool, w.owner, w.map_id).await; // the hand edit
    undo(&pool, w.owner, w.map_id).await; // the first paste
    assert_eq!(pasted_at(&pool, w.owner, w.map_id, placement).await, None);
}

#[tokio::test]
async fn the_paste_time_comes_back_with_a_removed_system() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    let placement = place(&pool, w.owner, w.map_id, SYS_A).await;
    paste_one(&pool, w.owner, w.map_id, "AAA-111").await;
    let pasted = pasted_at(&pool, w.owner, w.map_id, placement).await;
    assert!(pasted.is_some());

    remove_system(
        &pool,
        w.owner,
        RemoveSystem {
            map_id: w.map_id,
            map_solar_system_id: placement,
        },
    )
    .await
    .unwrap();
    undo(&pool, w.owner, w.map_id).await;

    assert_eq!(pasted_at(&pool, w.owner, w.map_id, placement).await, pasted);
}

/// The characters named on a signature, as ids: who scanned it and who last changed it.
async fn authors(pool: &PgPool, map_id: i64, sid: &str) -> (Option<i64>, Option<i64>) {
    sqlx::query_as(
        "select created_by, updated_by from tab_signatures where map_id = $1 and signature_id = $2",
    )
    .bind(map_id)
    .bind(sid)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// A signature names who scanned it and who last changed it. A paste that only confirms a
/// row is still there is no edit of it, a change to the hole's state is, and putting a
/// removed row back keeps its scanner.
#[tokio::test]
async fn a_signature_names_who_scanned_it_and_who_changed_it_last() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    seed_catalog(&pool).await;
    place(&pool, w.owner, w.map_id, SYS_A).await;
    let other = member_with_role(&pool, w.owner, w.map_id, 1002, 2002, Role::Member).await;
    let pasted = |name: &str| PasteSignatures {
        map_id: w.map_id,
        solar_system_id: SYS_A,
        signatures: vec![
            PastedSignature {
                signature_id: "WHX-001".into(),
                group: Some(SignatureGroup::Wormhole),
                signature_type_id: None,
                name: Some("Unstable Wormhole".into()),
            },
            PastedSignature {
                signature_id: "DAT-001".into(),
                group: Some(SignatureGroup::Data),
                signature_type_id: None,
                name: Some(name.into()),
            },
        ],
    };

    paste_signatures(&pool, w.owner, pasted("Central Guristas Survey Site"))
        .await
        .unwrap();
    assert_eq!(
        authors(&pool, w.map_id, "WHX-001").await,
        (Some(1001), Some(1001))
    );
    let listed = sig_by_id(&pool, w.owner, w.map_id, "WHX-001")
        .await
        .unwrap();
    assert!(listed.created_by.is_some(), "by name, for the panel");
    assert_eq!(listed.created_by, listed.updated_by);

    // The other pilot pastes the same scan with one name changed: that row is theirs now,
    // the untouched one is not.
    paste_signatures(&pool, other, pasted("Central Guristas Command Center"))
        .await
        .unwrap();
    assert_eq!(
        authors(&pool, w.map_id, "DAT-001").await,
        (Some(1001), Some(1002))
    );
    assert_eq!(
        authors(&pool, w.map_id, "WHX-001").await,
        (Some(1001), Some(1001))
    );

    // Marking the hole end of life is a change to the signature too.
    let hole = sig_by_id(&pool, w.owner, w.map_id, "WHX-001")
        .await
        .unwrap();
    update_signature(
        &pool,
        other,
        UpdateSignature {
            map_id: w.map_id,
            signature_pk: hole.id,
            time_status: Some(Some(TimeStatus::Eol)),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        authors(&pool, w.map_id, "WHX-001").await,
        (Some(1001), Some(1002))
    );

    // Removed by the other pilot and put back by them: still scanned by the first.
    remove_signature(
        &pool,
        other,
        RemoveSignature {
            map_id: w.map_id,
            signature_pk: hole.id,
        },
    )
    .await
    .unwrap();
    undo(&pool, other, w.map_id).await;
    assert_eq!(authors(&pool, w.map_id, "WHX-001").await.0, Some(1001));
}

/// A paste that names a site without changing it says it is still there and nothing more:
/// when it was scanned and when it was last edited stay as they were. One that changes it
/// is an edit.
#[tokio::test]
async fn a_paste_that_changes_nothing_only_marks_the_signature_seen() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    seed_catalog(&pool).await;
    place(&pool, w.owner, w.map_id, SYS_A).await;
    let pasted = |name: &str| PasteSignatures {
        map_id: w.map_id,
        solar_system_id: SYS_A,
        signatures: vec![PastedSignature {
            signature_id: "DAT-001".into(),
            group: Some(SignatureGroup::Data),
            signature_type_id: None,
            name: Some(name.into()),
        }],
    };
    paste_signatures(&pool, w.owner, pasted("Central Guristas Survey Site"))
        .await
        .unwrap();
    sqlx::query(
        "update signatures set created_at = now() - interval '2 days',
                               updated_at = now() - interval '2 days',
                               seen_at = now() - interval '2 days'",
    )
    .execute(&pool)
    .await
    .unwrap();
    let before = sig_by_id(&pool, w.owner, w.map_id, "DAT-001")
        .await
        .unwrap();

    paste_signatures(&pool, w.owner, pasted("Central Guristas Survey Site"))
        .await
        .unwrap();
    let confirmed = sig_by_id(&pool, w.owner, w.map_id, "DAT-001")
        .await
        .unwrap();
    assert_eq!(confirmed.created_at, before.created_at);
    assert_eq!(confirmed.updated_at, before.updated_at);
    assert!(confirmed.seen_at > before.seen_at);

    paste_signatures(&pool, w.owner, pasted("Central Guristas Command Center"))
        .await
        .unwrap();
    let changed = sig_by_id(&pool, w.owner, w.map_id, "DAT-001")
        .await
        .unwrap();
    assert_eq!(changed.created_at, before.created_at);
    assert!(changed.updated_at > before.updated_at);
}
