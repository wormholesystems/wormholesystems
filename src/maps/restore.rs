//! Snapshot and restore: the inverse of every removal. A snapshot captures placements and
//! everything that cascaded with them (connections, signatures), and restoring replays it
//! under the original ids so the pieces still line up.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::command::{CommandOutput, Effect, MapCommand, Tx};
use super::error::Result;
use super::store::connections::{self, ConnectionRow};
use super::store::jumps::{self, JumpRow};
use super::store::placements::{self, PlacementRow};
use super::store::signatures::{self, SignatureRow};
use crate::realtime::MapEvent;

/// The inverse of a removal: placements plus everything that cascaded with them. Internal,
/// produced by the remove commands and never routed by the API.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestoreSystems {
    pub map_id: i64,
    pub systems: Vec<PlacementRow>,
    pub connections: Vec<ConnectionRow>,
    pub signatures: Vec<SignatureRow>,
    /// The jump log of those connections, which goes with them by the foreign key. Absent
    /// from snapshots taken before it was kept, which bring the connection back without it.
    #[serde(default)]
    pub jumps: Vec<JumpRow>,
}

impl RestoreSystems {
    pub(super) fn label(&self) -> String {
        match self.systems.len() {
            1 => "a system".to_string(),
            n => format!("{n} systems"),
        }
    }

    /// A connection-only snapshot restores the edge, not any placement.
    fn is_connection_only(&self) -> bool {
        self.systems.is_empty() && !self.connections.is_empty()
    }

    /// Take in another snapshot of the same map, each row once.
    pub(super) fn absorb(&mut self, other: RestoreSystems) {
        merge(&mut self.systems, other.systems, |s| s.id);
        merge(&mut self.connections, other.connections, |c| c.id);
        merge(&mut self.signatures, other.signatures, |s| s.id);
        merge(&mut self.jumps, other.jumps, |j| j.id);
    }
}

/// Append the rows of `more` that `rows` does not hold yet, keeping the order.
fn merge<T>(rows: &mut Vec<T>, more: Vec<T>, id: impl Fn(&T) -> i64) {
    if more.is_empty() {
        return;
    }
    let mut known: HashSet<i64> = rows.iter().map(&id).collect();
    rows.extend(more.into_iter().filter(|row| known.insert(id(row))));
}

/// Snapshot placements and their cascade so a removal can be undone.
pub(super) async fn capture_systems(
    tx: &mut Tx<'_>,
    map_id: i64,
    ids: &[i64],
) -> Result<RestoreSystems> {
    let systems = placements::snapshot(tx, map_id, ids).await?;
    // Ghosts hold no signatures, having no system to hold them against.
    let system_ids: Vec<i64> = systems.iter().filter_map(|s| s.solar_system_id).collect();
    let connections = connections::snapshot_touching(tx, map_id, ids).await?;
    // The placements on the far side of those edges as well, so the snapshot can stand on
    // its own. A restore puts its placements back before its edges, but an edge whose
    // other end it does not carry depends on that end still being there -- and it may not
    // be. Replaying a removal walks through states the original never had: taking a scan
    // leaves its hole's far side with no edges for a moment, the orphan cleanup clears it,
    // and the restore that follows is left holding an edge to nothing. Reinserting a
    // placement that never went is a no-op, so carrying them costs nothing.
    let far_ends: Vec<i64> = connections
        .iter()
        .flat_map(|c| [c.from_system, c.to_system])
        .filter(|id| !ids.contains(id))
        .collect();
    let systems = {
        let mut all = systems;
        all.extend(placements::snapshot(tx, map_id, &far_ends).await?);
        all
    };
    // Both sides of the hole: this system's own scan, and the signature in the system
    // across each dying connection.
    let connection_ids: Vec<i64> = connections.iter().map(|c| c.id).collect();
    let signatures = signatures::snapshot_around(tx, map_id, &system_ids, &connection_ids).await?;
    let jumps = jumps::snapshot_through(tx, map_id, &connection_ids).await?;

    Ok(RestoreSystems {
        map_id,
        systems,
        connections,
        signatures,
        jumps,
    })
}

pub(super) async fn apply_restore_systems(tx: &mut Tx<'_>, cmd: RestoreSystems) -> Result<Effect> {
    // Original ids are reused so the restored connections and signatures still line up.
    // A snapshot carries the placements on the far side of its edges as well, which are
    // usually still there; only the ones this restore actually put back are its to take
    // away again.
    let mut restored_systems = Vec::new();
    for s in &cmd.systems {
        if placements::reinsert(tx, cmd.map_id, s).await? {
            restored_systems.push(s.id);
        }
    }
    for c in &cmd.connections {
        connections::reinsert(tx, cmd.map_id, c).await?;
    }
    let mut inserted = Vec::new();
    for s in &cmd.signatures {
        if signatures::reinsert(tx, cmd.map_id, s).await? {
            inserted.push(s.id);
        }
    }
    jumps::reinsert(tx, cmd.map_id, &cmd.jumps).await?;
    // What the removal set aside of these is on the map again.
    super::removed::forget_rows(
        tx,
        &cmd.systems.iter().map(|s| s.id).collect::<Vec<_>>(),
        &cmd.connections.iter().map(|c| c.id).collect::<Vec<_>>(),
        &cmd.signatures.iter().map(|s| s.id).collect::<Vec<_>>(),
    )
    .await?;

    // Undoing a restore drops exactly what was put back, connections and signatures
    // included: a stale-clean can restore edges whose endpoints were never removed, and a
    // removal takes the scan on the far side of a dying hole from a system that stays, so
    // cascading from the placements alone would leave those behind. A signature that was
    // still there and only got its link back stays when the link goes again.
    // Redoing the removal of systems keeps what goes with them, as removing them did.
    let inverse = MapCommand::RemoveRestored(RemoveRestored {
        map_id: cmd.map_id,
        set_aside: !restored_systems.is_empty(),
        system_ids: restored_systems,
        connection_ids: cmd.connections.iter().map(|c| c.id).collect(),
        signature_ids: inserted,
        offered_from: None,
    });
    if cmd.is_connection_only() {
        let events: Vec<MapEvent> = cmd
            .connections
            .iter()
            .map(|c| MapEvent::ConnectionChanged {
                map_id: cmd.map_id,
                connection_id: c.id,
            })
            .collect();
        return Ok(Effect::new(
            "connections.restored",
            "restored a connection",
            CommandOutput::None,
        )
        .undo_with(inverse)
        .emit_all(events));
    }
    let label = format!("restored {}", cmd.label());
    let count = cmd.systems.len();
    Ok(Effect::new("systems.restored", label, CommandOutput::None)
        .entries(count)
        .undo_with(inverse)
        .emit(MapEvent::MapUpdated { map_id: cmd.map_id }))
}

/// The inverse of a restore: drop exactly these placements and edges. The two commands are
/// each other's inverse, so undo and redo cycle without drift.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct RemoveRestored {
    pub map_id: i64,
    pub system_ids: Vec<i64>,
    pub connection_ids: Vec<i64>,
    /// Signatures added to placements that stay: the database cascades only the ones on
    /// placements that go.
    #[serde(default)]
    pub signature_ids: Vec<i64>,
    /// Whether what goes is kept for a restore (see `maps::removed`) rather than deleted:
    /// the undo of such a restore.
    #[serde(default)]
    pub set_aside: bool,
    /// The system a restore of what was set aside was asked from. It stays on the map,
    /// and with this it offers again what goes.
    #[serde(default)]
    pub offered_from: Option<i64>,
}

pub(super) async fn apply_remove_restored(tx: &mut Tx<'_>, cmd: RemoveRestored) -> Result<Effect> {
    let mut snapshot = capture_systems(tx, cmd.map_id, &cmd.system_ids).await?;
    snapshot.absorb(capture_connections(tx, cmd.map_id, &cmd.connection_ids).await?);
    let extra = super::signatures::capture_signatures(tx, cmd.map_id, &cmd.signature_ids).await?;
    snapshot.absorb(RestoreSystems {
        map_id: cmd.map_id,
        systems: Vec::new(),
        connections: Vec::new(),
        signatures: extra.signatures,
        jumps: Vec::new(),
    });
    if cmd.set_aside {
        // Taking back a restore of what a removal had set aside sets it aside again, so
        // the map offers it once more. The nodes take most of it with them; the edges and
        // signatures at systems that stay are moved by hand.
        super::removed::set_aside_connections(tx, cmd.map_id, &cmd.connection_ids).await?;
        placements::delete(tx, cmd.map_id, &cmd.system_ids).await?;
        connections::delete(tx, cmd.map_id, &cmd.connection_ids).await?;
        super::removed::set_aside_signatures(tx, cmd.map_id, &cmd.signature_ids).await?;
        if let Some(solar_system_id) = cmd.offered_from {
            super::removed::offer_again(tx, cmd.map_id, solar_system_id).await?;
        }
    } else {
        signatures::delete(tx, cmd.map_id, &cmd.signature_ids).await?;
        connections::delete(tx, cmd.map_id, &cmd.connection_ids).await?;
        placements::delete(tx, cmd.map_id, &cmd.system_ids).await?;
    }

    let count = cmd.system_ids.len() + cmd.connection_ids.len() + cmd.signature_ids.len();
    Ok(
        Effect::new("systems.removed", "undid a restore", CommandOutput::None)
            .entries(count)
            .undo_with(MapCommand::RestoreSystems(snapshot))
            .emit(MapEvent::MapUpdated { map_id: cmd.map_id }),
    )
}

/// Snapshot connections so removing them can be undone, with the signatures linked to them
/// and their jump log, in three queries however many there are. The ones not on the map
/// are left out.
pub(super) async fn capture_connections(
    tx: &mut Tx<'_>,
    map_id: i64,
    connection_ids: &[i64],
) -> Result<RestoreSystems> {
    let mut snapshot = RestoreSystems {
        map_id,
        systems: Vec::new(),
        connections: Vec::new(),
        signatures: Vec::new(),
        jumps: Vec::new(),
    };
    if connection_ids.is_empty() {
        return Ok(snapshot);
    }
    snapshot.connections = connections::snapshot_many(tx, map_id, connection_ids).await?;
    if snapshot.connections.is_empty() {
        return Ok(snapshot);
    }
    let found: Vec<i64> = snapshot.connections.iter().map(|c| c.id).collect();
    snapshot.signatures = signatures::snapshot_around(tx, map_id, &[], &found).await?;
    snapshot.jumps = jumps::snapshot_through(tx, map_id, &found).await?;
    Ok(snapshot)
}
