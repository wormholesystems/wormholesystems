//! Scan results: the signatures on each system, the paste that replaces them wholesale,
//! and the links that tie one to a connection.

use super::extract::Credentials;
use axum::Json;
use axum::extract::{Path, Query, State};
use serde::{Deserialize, Serialize};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::extract::{ShareQuery, acting_on, read_map_as, require_actor};
use super::{ApiError, ApiResult};
use crate::app::AppState;
use crate::maps::Signature;
use crate::maps::removed::{DismissRemoved, RemovedOffer, RestoreRemoved};
use crate::maps::signatures::{
    AddSignature, LinkSignature, PasteSignatures, RemoveSignature, RemoveSignatures,
    UnlinkSignature, UpdateSignature,
};

/// A cosmic-signature category from the seeded catalog.
#[derive(Clone, Debug, Serialize, Deserialize, ts_rs::TS, utoipa::ToSchema)]
#[ts(export)]
pub struct SignatureCategoryInfo {
    pub id: i64,
    pub name: String,
    pub code: String,
}

/// A cosmic-signature type from the seeded catalog. `signature` is the wormhole code
/// (wormhole types only); `target_class` its destination class; `spawn_areas` the system
/// classes this type can appear in. `regions` and `constellations` narrow that in known
/// space: when either is non-empty, a known-space system must be in one of them. `systems`
/// names systems the type spawns in outright; where any type of a category names a system,
/// only those types of that category spawn there.
#[derive(Clone, Debug, Serialize, Deserialize, ts_rs::TS, utoipa::ToSchema)]
#[ts(export)]
pub struct SignatureTypeInfo {
    pub id: i64,
    pub signature: Option<String>,
    pub name: String,
    pub signature_category_id: i64,
    pub target_class: Option<i32>,
    pub extra: Option<String>,
    pub spawn_areas: Vec<i32>,
    pub regions: Vec<i64>,
    pub constellations: Vec<i64>,
    pub systems: Vec<i64>,
    /// Wormhole physics (joined from `wormhole_types` by code; wormhole types only).
    pub total_mass: Option<i64>,
    pub max_jump_mass: Option<i64>,
    pub lifetime_hours: Option<f64>,
    pub signature_strength: Option<f64>,
}

/// The full signature catalog, served once and cached client-side.
#[derive(Clone, Debug, Serialize, Deserialize, ts_rs::TS, utoipa::ToSchema)]
#[ts(export)]
pub struct SignatureCatalog {
    pub categories: Vec<SignatureCategoryInfo>,
    pub types: Vec<SignatureTypeInfo>,
}

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(signature_catalog))
        .routes(routes!(list_signatures))
        .routes(routes!(add_signature))
        .routes(routes!(paste_signatures))
        .routes(routes!(update_signature))
        .routes(routes!(link_signature))
        .routes(routes!(unlink_signature))
        .routes(routes!(remove_signature))
        .routes(routes!(remove_signatures_bulk))
        .routes(routes!(removed_offer))
        .routes(routes!(restore_removed))
        .routes(routes!(dismiss_removed))
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
pub struct RemovedQuery {
    /// The system to restore from.
    pub solar_system_id: i64,
}

/// `GET /api/maps/{id}/removed`, what restoring from a system would bring back: the
/// systems, connections and signatures a removal set aside around it. `null` unless the
/// system was itself removed and is on the map again, and when there is nothing to offer.
#[utoipa::path(
    get,
    path = "/api/maps/{id}/removed",
    tag = "signatures",
    params(("id" = i64, Path, description = "The map"), RemovedQuery),
    responses(
        (status = 200, body = Option<RemovedOffer>, description = "OK"),
        super::MapReadErrors,
    ),
)]
pub async fn removed_offer(
    State(state): State<AppState>,
    creds: Credentials,
    Path(map_id): Path<i64>,
    Query(query): Query<RemovedQuery>,
) -> ApiResult<Option<RemovedOffer>> {
    let actor = require_actor(&state.db, &creds).await?;
    let offer =
        crate::maps::removed::removed_offer(&state.db, actor, map_id, query.solar_system_id)
            .await?;
    Ok(Json(offer))
}

/// `POST /api/maps/{id}/removed/restore`, bring back what was removed around a system.
/// The body of the answer is how many rows came back.
#[utoipa::path(
    post,
    path = "/api/maps/{id}/removed/restore",
    tag = "signatures",
    params(("id" = i64, Path, description = "The map")),
    request_body = RestoreRemoved,
    responses((status = 200, body = u64, description = "OK"), super::MapWriteErrors),
)]
pub async fn restore_removed(
    State(state): State<AppState>,
    creds: Credentials,
    Path(map_id): Path<i64>,
    Json(cmd): Json<RestoreRemoved>,
) -> ApiResult<u64> {
    let actor = acting_on(&state.db, &creds, map_id, cmd.map_id).await?;
    let count = crate::maps::removed::restore_removed(&state.db, actor, cmd).await?;
    Ok(Json(count))
}

/// `POST /api/maps/{id}/removed/dismiss`, turn down the offer made on a system: what was
/// set aside around it is dropped.
#[utoipa::path(
    post,
    path = "/api/maps/{id}/removed/dismiss",
    tag = "signatures",
    params(("id" = i64, Path, description = "The map")),
    request_body = DismissRemoved,
    responses((status = 200, body = (), description = "OK"), super::MapWriteErrors),
)]
pub async fn dismiss_removed(
    State(state): State<AppState>,
    creds: Credentials,
    Path(map_id): Path<i64>,
    Json(cmd): Json<DismissRemoved>,
) -> ApiResult<()> {
    let actor = acting_on(&state.db, &creds, map_id, cmd.map_id).await?;
    crate::maps::removed::dismiss_removed(&state.db, actor, cmd).await?;
    Ok(Json(()))
}

/// `GET /api/maps/{id}/signatures`, all signatures on the map.
#[utoipa::path(
    get,
    path = "/api/maps/{id}/signatures",
    tag = "signatures",
    params(("id" = i64, Path, description = "The map"), ShareQuery),
    responses((status = 200, body = Vec<Signature>, description = "OK"), super::SharedReadErrors),
    security((), ("bearer" = []), ("session" = [])),
)]
pub async fn list_signatures(
    State(state): State<AppState>,
    creds: Credentials,
    Path(map_id): Path<i64>,
    Query(share): Query<ShareQuery>,
) -> ApiResult<Vec<Signature>> {
    let reader = read_map_as(&state, &creds, map_id, &share).await?;
    let mut sigs = crate::maps::signatures::read_signatures(&state.db, map_id).await?;
    // A guest with a link sees the map, not who flies on it.
    if reader.actor.is_none() {
        for sig in &mut sigs {
            sig.created_by = None;
            sig.updated_by = None;
        }
    }
    Ok(Json(sigs))
}

#[utoipa::path(
    post,
    path = "/api/maps/{id}/signatures/add",
    tag = "signatures",
    params(("id" = i64, Path, description = "The map")),
    request_body = AddSignature,
    responses((status = 200, body = Signature, description = "OK"), super::MapWriteErrors),
)]
pub async fn add_signature(
    State(state): State<AppState>,
    creds: Credentials,
    Path(map_id): Path<i64>,
    Json(cmd): Json<AddSignature>,
) -> ApiResult<Signature> {
    let actor = acting_on(&state.db, &creds, map_id, cmd.map_id).await?;
    let sig = crate::maps::run(&state.db, actor, cmd).await?;
    Ok(Json(sig))
}

#[utoipa::path(
    post,
    path = "/api/maps/{id}/signatures/paste",
    tag = "signatures",
    params(("id" = i64, Path, description = "The map")),
    request_body = PasteSignatures,
    responses((status = 200, description = "Done; the body is `null`"), super::MapWriteErrors),
)]
pub async fn paste_signatures(
    State(state): State<AppState>,
    creds: Credentials,
    Path(map_id): Path<i64>,
    Json(cmd): Json<PasteSignatures>,
) -> ApiResult<()> {
    let actor = acting_on(&state.db, &creds, map_id, cmd.map_id).await?;
    crate::maps::run(&state.db, actor, cmd).await?;
    Ok(Json(()))
}

#[utoipa::path(
    post,
    path = "/api/maps/{id}/signatures/update",
    tag = "signatures",
    params(("id" = i64, Path, description = "The map")),
    request_body = UpdateSignature,
    responses((status = 200, body = Signature, description = "OK"), super::MapWriteErrors),
)]
pub async fn update_signature(
    State(state): State<AppState>,
    creds: Credentials,
    Path(map_id): Path<i64>,
    Json(cmd): Json<UpdateSignature>,
) -> ApiResult<Signature> {
    let actor = acting_on(&state.db, &creds, map_id, cmd.map_id).await?;
    let sig = crate::maps::run(&state.db, actor, cmd).await?;
    Ok(Json(sig))
}

#[utoipa::path(
    post,
    path = "/api/maps/{id}/signatures/link",
    tag = "signatures",
    params(("id" = i64, Path, description = "The map")),
    request_body = LinkSignature,
    responses((status = 200, body = Signature, description = "OK"), super::MapWriteErrors),
)]
pub async fn link_signature(
    State(state): State<AppState>,
    creds: Credentials,
    Path(map_id): Path<i64>,
    Json(cmd): Json<LinkSignature>,
) -> ApiResult<Signature> {
    let actor = acting_on(&state.db, &creds, map_id, cmd.map_id).await?;
    let sig = crate::maps::run(&state.db, actor, cmd).await?;
    Ok(Json(sig))
}

#[utoipa::path(
    post,
    path = "/api/maps/{id}/signatures/unlink",
    tag = "signatures",
    params(("id" = i64, Path, description = "The map")),
    request_body = UnlinkSignature,
    responses((status = 200, body = Signature, description = "OK"), super::MapWriteErrors),
)]
pub async fn unlink_signature(
    State(state): State<AppState>,
    creds: Credentials,
    Path(map_id): Path<i64>,
    Json(cmd): Json<UnlinkSignature>,
) -> ApiResult<Signature> {
    let actor = acting_on(&state.db, &creds, map_id, cmd.map_id).await?;
    let sig = crate::maps::run(&state.db, actor, cmd).await?;
    Ok(Json(sig))
}

#[utoipa::path(
    post,
    path = "/api/maps/{id}/signatures/remove",
    tag = "signatures",
    params(("id" = i64, Path, description = "The map")),
    request_body = RemoveSignature,
    responses((status = 200, description = "Done; the body is `null`"), super::MapWriteErrors),
)]
pub async fn remove_signature(
    State(state): State<AppState>,
    creds: Credentials,
    Path(map_id): Path<i64>,
    Json(cmd): Json<RemoveSignature>,
) -> ApiResult<()> {
    let actor = acting_on(&state.db, &creds, map_id, cmd.map_id).await?;
    crate::maps::run(&state.db, actor, cmd).await?;
    Ok(Json(()))
}

/// `POST /api/maps/{id}/signatures/remove-bulk`: the panel's "delete missing
/// signatures" path, with the legacy connection + orphan-endpoint cascade.
#[utoipa::path(
    post,
    path = "/api/maps/{id}/signatures/remove-bulk",
    tag = "signatures",
    params(("id" = i64, Path, description = "The map")),
    request_body = RemoveSignatures,
    responses((status = 200, description = "Done; the body is `null`"), super::MapWriteErrors),
)]
pub async fn remove_signatures_bulk(
    State(state): State<AppState>,
    creds: Credentials,
    Path(map_id): Path<i64>,
    Json(cmd): Json<RemoveSignatures>,
) -> ApiResult<()> {
    let actor = acting_on(&state.db, &creds, map_id, cmd.map_id).await?;
    crate::maps::run(&state.db, actor, cmd).await?;
    Ok(Json(()))
}

/// The catalog is seeded SDE data, so it is built and serialized once per process, like
/// the routing graph.
static SIGNATURE_CATALOG_JSON: tokio::sync::OnceCell<super::reference::CachedJson> =
    tokio::sync::OnceCell::const_new();

/// `GET /api/signature-types`: the seeded signature catalog (categories + types with
/// spawn areas). Reference data, so no actor/role check; revalidated by ETag.
#[utoipa::path(
    get,
    path = "/api/signature-types",
    tag = "signatures",
    responses((status = 200, body = SignatureCatalog, description = "OK")),
    security(()),
)]
pub async fn signature_catalog(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<axum::response::Response, ApiError> {
    // No types means the catalog is not seeded yet; that answer is served but not kept.
    super::reference::cached_json(
        &SIGNATURE_CATALOG_JSON,
        &headers,
        || build_signature_catalog(&state.db),
        |catalog: &SignatureCatalog| catalog.types.is_empty(),
    )
    .await
}

async fn build_signature_catalog(db: &sqlx::PgPool) -> Result<SignatureCatalog, ApiError> {
    let categories = sqlx::query_as!(
        SignatureCategoryInfo,
        "select id, name, code from signature_categories order by id",
    )
    .fetch_all(db)
    .await?;
    let types = sqlx::query!(
        r#"select st.id, st.signature, st.name, st.signature_category_id, st.target_class,
                  st.extra,
                  coalesce(array_agg(sa.wormhole_class_id order by sa.wormhole_class_id)
                           filter (where sa.wormhole_class_id is not null), '{}') as "spawn_areas!",
                  array(select l.region_id from signature_type_locations l
                        where l.signature_type_id = st.id and l.region_id is not null
                        order by l.region_id) as "regions!: Vec<i64>",
                  array(select l.constellation_id from signature_type_locations l
                        where l.signature_type_id = st.id and l.constellation_id is not null
                        order by l.constellation_id) as "constellations!: Vec<i64>",
                  array(select l.solar_system_id from signature_type_locations l
                        where l.signature_type_id = st.id and l.solar_system_id is not null
                        order by l.solar_system_id) as "systems!: Vec<i64>",
                  wt.total_mass, wt.max_mass_per_jump, wt.lifetime_hours, wt.signature_strength
           from signature_types st
           left join wormhole_types wt on wt.code = st.signature
           left join signature_type_spawn_areas sa on sa.signature_type_id = st.id
           group by st.id, wt.code
           order by st.id"#,
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|r| SignatureTypeInfo {
        id: r.id,
        signature: r.signature,
        name: r.name,
        signature_category_id: r.signature_category_id,
        target_class: r.target_class,
        extra: r.extra,
        spawn_areas: r.spawn_areas,
        regions: r.regions,
        constellations: r.constellations,
        systems: r.systems,
        total_mass: r.total_mass,
        max_jump_mass: r.max_mass_per_jump,
        lifetime_hours: r.lifetime_hours,
        signature_strength: r.signature_strength,
    })
    .collect();
    Ok(SignatureCatalog { categories, types })
}
