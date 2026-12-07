//! Tabs: a map split over several canvases, each a map of its own. What is drawn on one is
//! that tab's alone; who may see it, and what is known about a system (its intel, its
//! signatures, its holes), is the map's.

use crate::common;

use common::map::{connect, ghosting, place_at, scan};
use common::{SYS_A, SYS_B, SYS_C, member_with_role, world};
use sqlx::PgPool;
use wormholesystems::maps::connection::{SetConnectionStatus, set_connection_status};
use wormholesystems::maps::ghost::{ResolveGhostSystem, resolve_ghost_system};
use wormholesystems::maps::history::{MapIdBody, redo, undo};
use wormholesystems::maps::map::{GetMap, UpdateMap, get_map, list_maps, update_map};
use wormholesystems::maps::signatures::list_signatures;
use wormholesystems::maps::solar_system::{
    ClearMap, SetAlias, SetHome, SetOccupier, SetPinned, SetStatus, clear_map, set_alias, set_home,
    set_occupier, set_pinned, set_status,
};
use wormholesystems::maps::tabs::{
    CreateTab, DeleteTab, MAX_TABS, RenameTab, ReorderTabs, create_tab, delete_tab, rename_tab,
    reorder_tabs,
};
use wormholesystems::maps::{Actor, MapError, MapSystemView, MassStatus, Role, SystemStatus};

async fn tab(pool: &PgPool, actor: Actor, map_id: i64, name: &str) -> i64 {
    create_tab(
        pool,
        actor,
        CreateTab {
            map_id,
            name: name.into(),
        },
    )
    .await
    .expect("create_tab")
    .id
}

async fn view(pool: &PgPool, actor: Actor, map_id: i64) -> wormholesystems::maps::MapView {
    get_map(pool, actor, GetMap { map_id })
        .await
        .expect("get_map")
}

/// The scanner ids a tab holds for a system, in order.
async fn scans(pool: &PgPool, actor: Actor, map_id: i64, system: i64) -> Vec<String> {
    let mut ids: Vec<String> = list_signatures(pool, actor, map_id)
        .await
        .unwrap()
        .into_iter()
        .filter(|s| s.solar_system_id == system)
        .map(|s| s.signature_id)
        .collect();
    ids.sort();
    ids
}

#[tokio::test]
async fn a_map_is_its_own_first_tab_and_managers_add_more() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    let member = member_with_role(&pool, w.owner, w.map_id, 1002, 2002, Role::Member).await;

    let v = view(&pool, w.owner, w.map_id).await;
    assert_eq!(v.root_id, w.map_id);
    assert_eq!(v.tabs.len(), 1);
    assert!(v.tabs[0].is_root);
    assert_eq!(v.tabs[0].name, "Main");

    assert!(matches!(
        create_tab(
            &pool,
            member,
            CreateTab {
                map_id: w.map_id,
                name: "Thera".into()
            }
        )
        .await,
        Err(MapError::Forbidden),
    ));
    assert!(matches!(
        create_tab(
            &pool,
            w.owner,
            CreateTab {
                map_id: w.map_id,
                name: "  ".into()
            }
        )
        .await,
        Err(MapError::Validation(_)),
    ));

    let thera = tab(&pool, w.owner, w.map_id, " Thera ").await;
    // Asked of a tab, the new one is still the map's: tabs have no tabs.
    let turnur = tab(&pool, w.owner, thera, "Turnur").await;
    rename_tab(
        &pool,
        w.owner,
        RenameTab {
            map_id: turnur,
            name: "Turnur exits".into(),
        },
    )
    .await
    .unwrap();
    assert!(matches!(
        reorder_tabs(
            &pool,
            w.owner,
            ReorderTabs {
                map_id: w.map_id,
                tab_ids: vec![turnur, w.map_id]
            }
        )
        .await,
        Err(MapError::Validation(_)),
    ));
    let order = reorder_tabs(
        &pool,
        w.owner,
        ReorderTabs {
            map_id: w.map_id,
            tab_ids: vec![turnur, w.map_id, thera],
        },
    )
    .await
    .unwrap();
    let names: Vec<&str> = order.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Turnur exits", "Main", "Thera"]);

    // The same bar whichever tab is read, and each tab says which map it belongs to.
    let v = view(&pool, w.owner, thera).await;
    assert_eq!(v.root_id, w.map_id);
    assert_eq!(v.tabs.len(), 3);

    // A tab is part of its map, not another map in anybody's list.
    assert_eq!(list_maps(&pool, w.owner.user_id).await.unwrap().len(), 1);

    for n in 3..MAX_TABS {
        tab(&pool, w.owner, w.map_id, &format!("Tab {n}")).await;
    }
    assert!(matches!(
        create_tab(
            &pool,
            w.owner,
            CreateTab {
                map_id: w.map_id,
                name: "One too many".into()
            }
        )
        .await,
        Err(MapError::Conflict(_)),
    ));
}

#[tokio::test]
async fn a_tab_is_edited_on_its_own() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    let member = member_with_role(&pool, w.owner, w.map_id, 1002, 2002, Role::Member).await;
    let stranger_user = common::new_user(&pool).await;
    common::add_character(&pool, stranger_user, 1003, 2003, None).await;
    let stranger = Actor {
        user_id: stranger_user,
        character_id: 1003,
    };
    let thera = tab(&pool, w.owner, w.map_id, "Thera").await;

    // The same system on both tabs is two placements: a name, a pin and a home each.
    let on_main = place_at(&pool, w.owner, w.map_id, SYS_A, 0.0).await;
    // A grant on the map is a grant on its tabs; no grant is no tab.
    let on_thera = place_at(&pool, member, thera, SYS_A, 400.0).await;
    assert!(matches!(
        get_map(&pool, stranger, GetMap { map_id: thera }).await,
        Err(MapError::NotFound),
    ));
    let exit = place_at(&pool, w.owner, thera, SYS_B, 600.0).await;
    connect(&pool, w.owner, thera, on_thera, exit).await;

    set_alias(
        &pool,
        w.owner,
        SetAlias {
            map_id: thera,
            map_solar_system_id: on_thera,
            alias: Some("Hub".into()),
        },
    )
    .await
    .unwrap();
    set_pinned(
        &pool,
        w.owner,
        SetPinned {
            map_id: thera,
            map_solar_system_id: on_thera,
            value: true,
        },
    )
    .await
    .unwrap();
    set_home(
        &pool,
        w.owner,
        SetHome {
            map_id: w.map_id,
            map_solar_system_id: on_main,
            value: true,
        },
    )
    .await
    .unwrap();

    let main = view(&pool, w.owner, w.map_id).await;
    let other = view(&pool, w.owner, thera).await;
    let MapSystemView::System {
        alias,
        is_pinned,
        is_home,
        ..
    } = &main.systems[0]
    else {
        panic!("a system");
    };
    assert_eq!(
        (alias.as_deref(), *is_pinned, *is_home),
        (None, false, true)
    );
    let hub = other
        .systems
        .iter()
        .find(|s| s.id() == on_thera)
        .expect("placed on the tab");
    let MapSystemView::System {
        alias,
        is_pinned,
        is_home,
        ..
    } = hub
    else {
        panic!("a system");
    };
    assert_eq!(
        (alias.as_deref(), *is_pinned, *is_home),
        (Some("Hub"), true, false)
    );

    // Each tab reads what the others draw, for the routes and the links between them.
    assert_eq!(main.connections.len(), 0);
    assert_eq!(main.elsewhere.len(), 1);
    assert_eq!(main.elsewhere[0].tab_id, thera);
    assert_eq!(main.elsewhere[0].systems.len(), 2);
    assert_eq!(main.elsewhere[0].connections.len(), 1);
    assert_eq!(main.elsewhere[0].connections[0].from_solar_system_id, SYS_A);
    assert_eq!(other.elsewhere[0].systems.len(), 1);

    // Clearing and undoing are the tab's own: the other tab does not move.
    clear_map(&pool, w.owner, ClearMap { map_id: thera })
        .await
        .unwrap();
    assert_eq!(view(&pool, w.owner, thera).await.systems.len(), 1);
    assert_eq!(view(&pool, w.owner, w.map_id).await.systems.len(), 1);
    undo(&pool, w.owner, MapIdBody { map_id: thera })
        .await
        .unwrap();
    assert_eq!(view(&pool, w.owner, thera).await.systems.len(), 2);
    assert!(matches!(
        undo(&pool, w.owner, MapIdBody { map_id: w.map_id }).await,
        Ok(())
    ));
    // That undid the home mark on Main, the last thing done there, and nothing on Thera.
    assert_eq!(view(&pool, w.owner, thera).await.systems.len(), 2);
}

/// The status and the occupier a tab shows for its first system.
async fn intel(pool: &PgPool, actor: Actor, map_id: i64) -> (SystemStatus, Option<String>) {
    let view = view(pool, actor, map_id).await;
    let MapSystemView::System {
        status,
        occupying_group,
        ..
    } = &view.systems[0]
    else {
        panic!("a system");
    };
    (*status, occupying_group.clone())
}

async fn occupy(pool: &PgPool, actor: Actor, map_id: i64, placement: i64, by: Option<&str>) {
    set_occupier(
        pool,
        actor,
        SetOccupier {
            map_id,
            map_solar_system_id: placement,
            occupier: by.map(Into::into),
        },
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn tabs_share_what_is_known_about_a_system() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    let thera = tab(&pool, w.owner, w.map_id, "Thera").await;
    place_at(&pool, w.owner, w.map_id, SYS_A, 0.0).await;
    let on_thera = place_at(&pool, w.owner, thera, SYS_A, 400.0).await;

    // A scan is the system's: made on one tab, it is on the other, in either direction.
    scan(&pool, w.owner, w.map_id, SYS_A, "ABC-123").await;
    assert_eq!(scans(&pool, w.owner, thera, SYS_A).await, ["ABC-123"]);
    scan(&pool, w.owner, thera, SYS_A, "XYZ-789").await;
    assert_eq!(
        scans(&pool, w.owner, w.map_id, SYS_A).await,
        ["ABC-123", "XYZ-789"]
    );

    // What is known about the system itself is the map's: set on one tab, it shows on
    // the other.
    set_status(
        &pool,
        w.owner,
        SetStatus {
            map_id: thera,
            map_solar_system_id: on_thera,
            status: SystemStatus::Hostile,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        intel(&pool, w.owner, w.map_id).await,
        (SystemStatus::Hostile, None)
    );
    occupy(&pool, w.owner, thera, on_thera, Some("Hard Knocks")).await;
    assert_eq!(
        intel(&pool, w.owner, w.map_id).await,
        (SystemStatus::Hostile, Some("Hard Knocks".into()))
    );

    // One row on the map, not a copy per tab.
    let rows = sqlx::query!(
        "select map_id from map_systems where solar_system_id = $1",
        SYS_A
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].map_id, w.map_id);

    // A tab made afterwards knows it too, before it draws the system and once it does.
    let turnur = tab(&pool, w.owner, w.map_id, "Turnur").await;
    place_at(&pool, w.owner, turnur, SYS_A, 0.0).await;
    assert_eq!(
        intel(&pool, w.owner, turnur).await,
        (SystemStatus::Hostile, Some("Hard Knocks".into()))
    );

    // Undone where it was set, it is gone everywhere.
    undo(&pool, w.owner, MapIdBody { map_id: thera })
        .await
        .unwrap();
    assert_eq!(
        intel(&pool, w.owner, w.map_id).await,
        (SystemStatus::Hostile, None)
    );
}

#[tokio::test]
async fn every_tab_that_draws_a_system_draws_its_unmapped_holes() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    ghosting(&pool, w.owner, w.map_id).await;
    // The setting is the map's, and a tab made afterwards starts with it.
    let thera = tab(&pool, w.owner, w.map_id, "Thera").await;
    place_at(&pool, w.owner, w.map_id, SYS_A, 0.0).await;
    place_at(&pool, w.owner, thera, SYS_A, 400.0).await;

    // A scan is the system's, so both tabs that draw it draw the hole, each its own node
    // and edge for the one hole.
    scan(&pool, w.owner, thera, SYS_A, "ABC-123").await;
    let other = view(&pool, w.owner, thera).await;
    assert_eq!(other.systems.len(), 2);
    assert_eq!(other.connections.len(), 1);
    let main = view(&pool, w.owner, w.map_id).await;
    assert_eq!(main.systems.len(), 2);
    assert_eq!(main.connections.len(), 1);
    // Of the other tab a route only takes what leads somewhere: not the ghost.
    assert_eq!(main.elsewhere[0].systems, [SYS_A]);
    assert!(main.elsewhere[0].connections.is_empty());

    // What is known of the hole is one thing: marked on one tab, it shows on the other.
    set_connection_status(
        &pool,
        w.owner,
        SetConnectionStatus {
            map_id: thera,
            connection_id: other.connections[0].id,
            mass_status: Some(Some(MassStatus::Critical)),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let main = view(&pool, w.owner, w.map_id).await;
    assert_eq!(main.connections[0].mass_status, Some(MassStatus::Critical));

    // A tab that does not draw the system draws nothing for it.
    let turnur = tab(&pool, w.owner, w.map_id, "Turnur").await;
    assert!(view(&pool, w.owner, turnur).await.systems.is_empty());

    // Turning the setting off on the map reaches the tab's row too.
    update_map(
        &pool,
        w.owner,
        UpdateMap {
            map_id: thera,
            ghost_unlinked_wormholes: Some(false),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(
        !view(&pool, w.owner, w.map_id)
            .await
            .map
            .ghost_unlinked_wormholes
    );
    assert!(
        !view(&pool, w.owner, thera)
            .await
            .map
            .ghost_unlinked_wormholes
    );
}

/// The solar systems a tab draws, a ghost as `None`, in the order they were placed.
async fn drawn(pool: &PgPool, map_id: i64) -> Vec<Option<i64>> {
    sqlx::query_scalar(
        "select solar_system_id from map_solar_systems where map_id = $1 order by id",
    )
    .bind(map_id)
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn ghost_on(pool: &PgPool, map_id: i64) -> i64 {
    sqlx::query_scalar(
        "select id from map_solar_systems where map_id = $1 and solar_system_id is null",
    )
    .bind(map_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn a_hole_resolved_on_one_tab_is_resolved_on_every_tab_that_draws_it() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    ghosting(&pool, w.owner, w.map_id).await;
    let thera = tab(&pool, w.owner, w.map_id, "Thera").await;
    place_at(&pool, w.owner, w.map_id, SYS_A, 0.0).await;
    place_at(&pool, w.owner, thera, SYS_A, 400.0).await;
    scan(&pool, w.owner, w.map_id, SYS_A, "ABC-123").await;
    assert_eq!(drawn(&pool, w.map_id).await, [Some(SYS_A), None]);
    assert_eq!(drawn(&pool, thera).await, [Some(SYS_A), None]);

    let resolve = ResolveGhostSystem {
        map_id: thera,
        map_solar_system_id: ghost_on(&pool, thera).await,
        solar_system_id: Some(SYS_B),
        ..Default::default()
    };
    resolve_ghost_system(&pool, w.owner, resolve).await.unwrap();
    assert_eq!(drawn(&pool, thera).await, [Some(SYS_A), Some(SYS_B)]);
    assert_eq!(drawn(&pool, w.map_id).await, [Some(SYS_A), Some(SYS_B)]);
    let main = view(&pool, w.owner, w.map_id).await;
    assert_eq!(main.connections.len(), 1);
    let signatures = list_signatures(&pool, w.owner, w.map_id).await.unwrap();
    assert_eq!(signatures[0].connection_id, Some(main.connections[0].id));

    // One step back takes it back on both, and one forward resolves both again.
    undo(&pool, w.owner, MapIdBody { map_id: thera })
        .await
        .unwrap();
    assert_eq!(drawn(&pool, thera).await, [Some(SYS_A), None]);
    assert_eq!(drawn(&pool, w.map_id).await, [Some(SYS_A), None]);
    redo(&pool, w.owner, MapIdBody { map_id: thera })
        .await
        .unwrap();
    assert_eq!(drawn(&pool, thera).await, [Some(SYS_A), Some(SYS_B)]);
    assert_eq!(drawn(&pool, w.map_id).await, [Some(SYS_A), Some(SYS_B)]);
}

#[tokio::test]
async fn a_hole_resolved_on_one_tab_joins_the_system_another_tab_already_draws() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    ghosting(&pool, w.owner, w.map_id).await;
    let thera = tab(&pool, w.owner, w.map_id, "Thera").await;
    place_at(&pool, w.owner, w.map_id, SYS_A, 0.0).await;
    place_at(&pool, w.owner, w.map_id, SYS_B, 200.0).await;
    place_at(&pool, w.owner, thera, SYS_A, 400.0).await;
    scan(&pool, w.owner, thera, SYS_A, "ABC-123").await;
    assert_eq!(
        drawn(&pool, w.map_id).await,
        [Some(SYS_A), Some(SYS_B), None]
    );

    let resolve = ResolveGhostSystem {
        map_id: thera,
        map_solar_system_id: ghost_on(&pool, thera).await,
        solar_system_id: Some(SYS_B),
        ..Default::default()
    };
    resolve_ghost_system(&pool, w.owner, resolve).await.unwrap();
    // The main tab had the system: its ghost went into it, and the hole now leads there.
    assert_eq!(drawn(&pool, w.map_id).await, [Some(SYS_A), Some(SYS_B)]);
    assert_eq!(view(&pool, w.owner, w.map_id).await.connections.len(), 1);

    undo(&pool, w.owner, MapIdBody { map_id: thera })
        .await
        .unwrap();
    assert_eq!(drawn(&pool, thera).await, [Some(SYS_A), None]);
    assert_eq!(
        drawn(&pool, w.map_id).await,
        [Some(SYS_A), Some(SYS_B), None]
    );
}

#[tokio::test]
async fn a_hole_resolved_on_one_tab_reaches_every_other_tab() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    ghosting(&pool, w.owner, w.map_id).await;
    let thera = tab(&pool, w.owner, w.map_id, "Thera").await;
    let turnur = tab(&pool, w.owner, w.map_id, "Turnur").await;
    // The main tab already draws both ends and the edge between them, so its ghost folds
    // into that edge, which links the signature there and carries on from there.
    let a = place_at(&pool, w.owner, w.map_id, SYS_A, 0.0).await;
    let b = place_at(&pool, w.owner, w.map_id, SYS_B, 200.0).await;
    connect(&pool, w.owner, w.map_id, a, b).await;
    place_at(&pool, w.owner, thera, SYS_A, 0.0).await;
    place_at(&pool, w.owner, turnur, SYS_A, 0.0).await;
    scan(&pool, w.owner, thera, SYS_A, "ABC-123").await;

    let resolve = ResolveGhostSystem {
        map_id: thera,
        map_solar_system_id: ghost_on(&pool, thera).await,
        solar_system_id: Some(SYS_B),
        ..Default::default()
    };
    resolve_ghost_system(&pool, w.owner, resolve).await.unwrap();
    assert_eq!(drawn(&pool, w.map_id).await, [Some(SYS_A), Some(SYS_B)]);
    assert_eq!(drawn(&pool, thera).await, [Some(SYS_A), Some(SYS_B)]);
    assert_eq!(drawn(&pool, turnur).await, [Some(SYS_A), Some(SYS_B)]);
}

#[tokio::test]
async fn a_tab_draws_no_ghost_for_a_hole_another_tab_knows() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    ghosting(&pool, w.owner, w.map_id).await;
    let thera = tab(&pool, w.owner, w.map_id, "Thera").await;
    place_at(&pool, w.owner, thera, SYS_A, 0.0).await;
    scan(&pool, w.owner, thera, SYS_A, "ABC-123").await;
    let resolve = ResolveGhostSystem {
        map_id: thera,
        map_solar_system_id: ghost_on(&pool, thera).await,
        solar_system_id: Some(SYS_B),
        ..Default::default()
    };
    resolve_ghost_system(&pool, w.owner, resolve).await.unwrap();

    // Drawn afterwards, the system brings no ghost: where that hole leads is known, and
    // an unknown far side here would say otherwise.
    place_at(&pool, w.owner, w.map_id, SYS_A, 0.0).await;
    assert_eq!(drawn(&pool, w.map_id).await, [Some(SYS_A)]);

    // Forgotten on the tab that knew, the hole is unmapped again, on both.
    undo(&pool, w.owner, MapIdBody { map_id: thera })
        .await
        .unwrap();
    assert_eq!(drawn(&pool, thera).await, [Some(SYS_A), None]);
    assert_eq!(drawn(&pool, w.map_id).await, [Some(SYS_A), None]);
}

#[tokio::test]
async fn intel_written_on_a_tab_outlives_the_tab() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    let thera = tab(&pool, w.owner, w.map_id, "Thera").await;
    let on_thera = place_at(&pool, w.owner, thera, SYS_A, 0.0).await;
    occupy(&pool, w.owner, thera, on_thera, Some("Hard Knocks")).await;

    delete_tab(&pool, w.owner, DeleteTab { map_id: thera })
        .await
        .unwrap();
    place_at(&pool, w.owner, w.map_id, SYS_A, 0.0).await;
    assert_eq!(
        intel(&pool, w.owner, w.map_id).await,
        (SystemStatus::Unknown, Some("Hard Knocks".into()))
    );
}

#[tokio::test]
async fn a_system_row_cannot_be_filed_under_a_tab() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    let thera = tab(&pool, w.owner, w.map_id, "Thera").await;
    let filed = sqlx::query!(
        "insert into map_systems (map_id, solar_system_id) values ($1, $2)",
        thera,
        SYS_A,
    )
    .execute(&pool)
    .await;
    assert!(filed.is_err());
}

#[tokio::test]
async fn deleting_a_tab_takes_what_is_drawn_on_it_and_nothing_else() {
    let (pool, _db) = common::db::fresh().await;
    let w = world(&pool).await;
    let member = member_with_role(&pool, w.owner, w.map_id, 1002, 2002, Role::Member).await;
    let thera = tab(&pool, w.owner, w.map_id, "Thera").await;
    place_at(&pool, w.owner, w.map_id, SYS_A, 0.0).await;
    place_at(&pool, w.owner, thera, SYS_A, 0.0).await;
    place_at(&pool, w.owner, thera, SYS_C, 200.0).await;

    assert!(matches!(
        delete_tab(&pool, member, DeleteTab { map_id: thera }).await,
        Err(MapError::Forbidden),
    ));
    // The first tab is the map.
    assert!(matches!(
        delete_tab(&pool, w.owner, DeleteTab { map_id: w.map_id }).await,
        Err(MapError::Conflict(_)),
    ));
    delete_tab(&pool, w.owner, DeleteTab { map_id: thera })
        .await
        .unwrap();

    let v = view(&pool, w.owner, w.map_id).await;
    assert_eq!(v.tabs.len(), 1);
    assert_eq!(v.systems.len(), 1);
    assert!(v.elsewhere.is_empty());
    assert!(matches!(
        get_map(&pool, w.owner, GetMap { map_id: thera }).await,
        Err(MapError::NotFound),
    ));
}
