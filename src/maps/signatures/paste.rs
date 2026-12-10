//! A scanner paste: every signature in a system at once, upserted.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sqlx::PgPool;

use crate::maps::command::{CommandOutput, Effect, MapCommand, Sequence, Tx, run};
use crate::maps::error::Result;
use crate::maps::restore::RemoveRestored;
use crate::maps::store;
use crate::maps::store::signatures::NewSignature;
use crate::maps::store::wormholes::HoleState;
use crate::maps::{Actor, SignatureGroup};
use crate::realtime::MapEvent;

use super::{
    RestoreSignatures, category_id_for, ensure_system_exists, is_wormhole, validate_signature_id,
};

/// One row of a parsed scanner paste. `group` is `None` when the scanner line carried no
/// classification (legacy: keep whatever the row already has). The catalog type is only
/// ever client-matched for site categories; wormhole types never come from a paste.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS, utoipa::ToSchema)]
#[ts(export)]
pub struct PastedSignature {
    pub signature_id: String,
    #[serde(default)]
    #[ts(optional)]
    pub group: Option<SignatureGroup>,
    #[serde(default)]
    #[ts(optional)]
    pub signature_type_id: Option<i64>,
    #[serde(default)]
    #[ts(optional)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS, utoipa::ToSchema)]
#[ts(export)]
pub struct PasteSignatures {
    pub map_id: i64,
    pub solar_system_id: i64,
    pub signatures: Vec<PastedSignature>,
}

/// Upsert a pasted in-game scan into a system's signatures. Legacy semantics, so this never
/// deletes anything (the panel diffs client-side and calls [`remove_signatures`]):
///
/// - group: pasted value, else keep
/// - catalog type: an existing wormhole type always survives; a site row takes the
///   pasted match, or is cleared when the paste carries only an unmatched raw name
/// - connection link: kept unless the paste recategorizes the row to a non-wormhole group
/// - raw name: refreshed for sites, preserved for wormholes
/// - `size` / `mass_status` / `time_status` / `created_at`: never touched
/// - `seen_at`: now, for every row named; `updated_at` only for a row that changed
pub async fn paste_signatures(pool: &PgPool, actor: Actor, cmd: PasteSignatures) -> Result<()> {
    run(pool, actor, cmd).await
}

/// What one pasted row writes over an existing signature: the legacy merge rules listed on
/// [`paste_signatures`]. `pasted_type` is the pasted catalog type, already checked against
/// the pasted group's category; `fitting_type` is the existing catalog type when it still
/// belongs to the merged group.
struct PastedFields {
    group: SignatureGroup,
    type_id: Option<i64>,
    name: Option<String>,
}

fn merge_paste(
    existing_group: SignatureGroup,
    existing_type: Option<i64>,
    existing_name: Option<String>,
    pasted: &PastedSignature,
    pasted_type: Option<i64>,
    fitting_type: Option<i64>,
) -> PastedFields {
    let group = pasted.group.unwrap_or(existing_group);
    let type_id = if is_wormhole(group) {
        existing_type.or(pasted_type)
    } else if pasted_type.is_some() {
        pasted_type
    } else if pasted.name.is_some() {
        // A site with only an unmatched raw name clears a stale type.
        None
    } else {
        fitting_type
    };
    let name = if is_wormhole(group) {
        existing_name.or_else(|| pasted.name.clone())
    } else {
        pasted.name.clone().or(existing_name)
    };
    PastedFields {
        group,
        type_id,
        name,
    }
}

pub(in crate::maps) async fn apply_paste_signatures(
    tx: &mut Tx<'_>,
    cmd: PasteSignatures,
) -> Result<Effect> {
    ensure_system_exists(tx, cmd.solar_system_id).await?;
    // Snapshot the whole system: a paste both edits existing rows and adds new ones. The
    // rows come back locked, and the loop below reads them from here.
    let snapshot =
        store::signatures::snapshot_system_for_update(tx, cmd.map_id, cmd.solar_system_id).await?;
    let (revived, refreshed) = revive(tx, &cmd).await?;
    let live = refreshed.as_deref().unwrap_or(&snapshot);

    // Each scanner id as it stands while the paste goes, so a line repeated within the
    // paste merges into the row the first one wrote.
    let mut current: HashMap<String, Current> = live
        .iter()
        .map(|s| {
            (
                s.signature_id.clone(),
                Current {
                    id: s.id,
                    group: s.group,
                    type_id: s.signature_type_id,
                    name: s.name.clone(),
                },
            )
        })
        .collect();
    let mut restore = RestoreSignatures {
        map_id: cmd.map_id,
        signatures: snapshot,
        replaces_system: Some(cmd.solar_system_id),
        pasted_at: None,
    };

    let (stamped, pasted_at) = stamp_pasted(tx, cmd.map_id, cmd.solar_system_id).await?;
    restore.pasted_at = pasted_at;

    // Every catalog type the merge may ask about, pasted or kept, in one lookup.
    let type_ids: Vec<i64> = cmd
        .signatures
        .iter()
        .filter(|s| s.group.is_some())
        .filter_map(|s| s.signature_type_id)
        .chain(current.values().filter_map(|c| c.type_id))
        .collect();
    let categories = type_categories(tx, &type_ids).await?;
    let category = |type_id: i64| categories.get(&type_id).copied();

    for s in &cmd.signatures {
        let sid = s.signature_id.trim();
        if sid.is_empty() {
            continue;
        }
        validate_signature_id(sid)?;

        // A pasted type only counts if it belongs to the pasted group's category.
        let pasted_type = match (s.signature_type_id, s.group) {
            (Some(type_id), Some(group)) if category(type_id) == category_id_for(group) => {
                Some(type_id)
            }
            _ => None,
        };

        let Some(existing) = current.get_mut(sid) else {
            let (signature_id, inserted) = insert_pasted(tx, &cmd, s, sid, pasted_type).await?;
            current.insert(signature_id, inserted);
            continue;
        };

        let fitting_type = existing
            .type_id
            .filter(|&kept| category(kept) == category_id_for(s.group.unwrap_or(existing.group)));
        let merged = merge_paste(
            existing.group,
            existing.type_id,
            existing.name.take(),
            s,
            pasted_type,
            fitting_type,
        );

        // A hole recategorized into a site lets go of its hole, and so of its link, by
        // trigger; the connection itself stays on the map. Every row named has been seen;
        // only one the paste changed has been edited.
        sqlx::query!(
            r#"update signatures
               set "group" = $1, signature_type_id = $2, name = $3, seen_at = now(),
                   updated_at = case
                       when "group" is distinct from $1
                         or signature_type_id is distinct from $2
                         or name is distinct from $3
                       then now() else updated_at end
               where id = $4"#,
            merged.group,
            merged.type_id,
            merged.name.as_deref(),
            existing.id,
        )
        .execute(&mut **tx)
        .await?;
        existing.group = merged.group;
        existing.type_id = merged.type_id;
        existing.name = merged.name;
    }

    let count = cmd.signatures.len();
    Ok(Effect::new(
        "signatures.pasted",
        format!("pasted {count} signatures"),
        CommandOutput::None,
    )
    .entries(count)
    .undo_with(undo_paste(restore, revived))
    .emit(MapEvent::SignatureChanged {
        map_id: cmd.map_id,
        solar_system_id: cmd.solar_system_id,
    })
    .emit_all(stamped))
}

/// A pasted id that was set aside when its system was taken off the map is the same
/// signature still there: it comes back with what was known of it. Called after the
/// snapshot was taken, so the snapshot is the list without them. Returns the rows that
/// came back and, when any did, the system's list as it then stands.
async fn revive(
    tx: &mut Tx<'_>,
    cmd: &PasteSignatures,
) -> Result<(Vec<i64>, Option<Vec<store::signatures::SignatureRow>>)> {
    let pasted_ids: Vec<String> = cmd
        .signatures
        .iter()
        .map(|s| s.signature_id.trim().to_owned())
        .collect();
    let revived =
        crate::maps::removed::revive_pasted(tx, cmd.map_id, cmd.solar_system_id, &pasted_ids)
            .await?;
    if revived.is_empty() {
        return Ok((revived, None));
    }
    let list =
        store::signatures::snapshot_system_for_update(tx, cmd.map_id, cmd.solar_system_id).await?;
    Ok((revived, Some(list)))
}

/// What takes a paste back: the list as it was. The signatures the paste revived are set
/// aside again first, so they are on offer once more rather than gone.
fn undo_paste(restore: RestoreSignatures, revived: Vec<i64>) -> MapCommand {
    let map_id = restore.map_id;
    let restore = MapCommand::RestoreSignatures(restore);
    if revived.is_empty() {
        return restore;
    }
    MapCommand::Sequence(Sequence {
        map_id,
        steps: vec![
            MapCommand::RemoveRestored(RemoveRestored {
                map_id,
                signature_ids: revived,
                set_aside: true,
                ..Default::default()
            }),
            restore,
        ],
    })
}

/// Mark the system's list as just pasted, returning the events for the nodes any tab draws
/// for it, and the time it held before. Only a paste moves this: it says when the list
/// last matched a scan, which a hand edit does not. Undo puts the previous time back with
/// the previous list.
async fn stamp_pasted(
    tx: &mut Tx<'_>,
    map_id: i64,
    solar_system_id: i64,
) -> Result<(Vec<MapEvent>, Option<chrono::DateTime<chrono::Utc>>)> {
    let before = super::pasted_at(tx, map_id, solar_system_id).await?;
    super::set_pasted_at(tx, map_id, solar_system_id, Some(chrono::Utc::now())).await?;
    let drawn = crate::maps::tabs::drawn_anywhere(tx, map_id, solar_system_id).await?;
    Ok((drawn, before))
}

/// Add a pasted line the system does not have yet. A paste only names what the scanner
/// shows; the hole's state is for somebody to fill in.
async fn insert_pasted(
    tx: &mut Tx<'_>,
    cmd: &PasteSignatures,
    s: &PastedSignature,
    sid: &str,
    pasted_type: Option<i64>,
) -> Result<(String, Current)> {
    let row = store::signatures::insert(
        tx,
        cmd.map_id,
        &NewSignature {
            solar_system_id: cmd.solar_system_id,
            signature_id: sid,
            group: s.group.unwrap_or_default(),
            signature_type_id: pasted_type,
            name: s.name.as_deref(),
            state: HoleState::default(),
            connection_id: None,
        },
    )
    .await?;
    Ok((
        row.signature_id,
        Current {
            id: row.id,
            group: row.group,
            type_id: row.signature_type_id,
            name: row.name,
        },
    ))
}

/// The fields of a signature the merge reads, as the paste has left them so far.
struct Current {
    id: i64,
    group: SignatureGroup,
    type_id: Option<i64>,
    name: Option<String>,
}

/// These catalog types' category ids. An unknown type id is simply missing.
async fn type_categories(tx: &mut Tx<'_>, type_ids: &[i64]) -> Result<HashMap<i64, i64>> {
    if type_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = sqlx::query!(
        "select id, signature_category_id from signature_types where id = any($1)",
        type_ids,
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| (r.id, r.signature_category_id))
        .collect())
}

#[cfg(test)]
mod merge_tests {
    use super::*;

    fn pasted(group: Option<SignatureGroup>, name: Option<&str>) -> PastedSignature {
        PastedSignature {
            signature_id: "ABC-123".into(),
            group,
            signature_type_id: None,
            name: name.map(Into::into),
        }
    }

    #[test]
    fn a_wormholes_existing_type_and_name_survive_a_repaste() {
        let merged = merge_paste(
            SignatureGroup::Wormhole,
            Some(100),
            Some("K162".into()),
            &pasted(Some(SignatureGroup::Wormhole), Some("Fresh name")),
            Some(200),
            Some(100),
        );
        assert_eq!(merged.type_id, Some(100));
        assert_eq!(merged.name, Some("K162".into()));
    }

    #[test]
    fn a_scanned_down_wormhole_takes_the_pasted_type_when_it_had_none() {
        let merged = merge_paste(
            SignatureGroup::Wormhole,
            None,
            None,
            &pasted(Some(SignatureGroup::Wormhole), None),
            Some(200),
            None,
        );
        assert_eq!(merged.type_id, Some(200));
    }

    #[test]
    fn a_site_takes_the_pasted_match_and_refreshes_its_name() {
        let merged = merge_paste(
            SignatureGroup::Data,
            Some(100),
            Some("Old site".into()),
            &pasted(Some(SignatureGroup::Data), Some("New site")),
            Some(200),
            Some(100),
        );
        assert_eq!(merged.type_id, Some(200));
        assert_eq!(merged.name, Some("New site".into()));
    }

    #[test]
    fn a_site_with_only_a_raw_name_clears_a_stale_type() {
        let merged = merge_paste(
            SignatureGroup::Data,
            Some(100),
            None,
            &pasted(Some(SignatureGroup::Data), Some("Unmatched name")),
            None,
            Some(100),
        );
        assert_eq!(merged.type_id, None);
        assert_eq!(merged.name, Some("Unmatched name".into()));
    }

    #[test]
    fn a_bare_repaste_keeps_the_old_type_only_while_it_fits_the_group() {
        let bare = pasted(Some(SignatureGroup::Relic), None);
        let kept = merge_paste(
            SignatureGroup::Relic,
            Some(100),
            None,
            &bare,
            None,
            Some(100),
        );
        assert_eq!(kept.type_id, Some(100));
        let recategorized = merge_paste(SignatureGroup::Data, Some(100), None, &bare, None, None);
        assert_eq!(recategorized.type_id, None);
        assert_eq!(recategorized.group, SignatureGroup::Relic);
    }
}
