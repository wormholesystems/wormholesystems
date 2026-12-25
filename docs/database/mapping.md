# Mapping

The live map graph: solar systems placed on a map and the wormhole / stargate
connections between them. Part of the [database spec](./README.md) — see it for the
conventions and goals these tables serve.

## `maps`

The top-level artifact. A user creates a map and everything else hangs off it.

| Column        | Type        | Notes                                                       |
|---------------|-------------|-------------------------------------------------------------|
| `id`          | pk          |                                                             |
| `name`        | text        | user-chosen                                                 |
| `description` | text, null  | free-text, user-set                                         |
| `image_url`   | text, null  | reference to an uploaded icon/logo, **not** the image bytes |
| `ghost_unlinked_wormholes` | bool | a wormhole signature with no connection puts a ghost placement on the map |
| `layout` | text | `manual` (dragged into shape) or `tree` (drawn from the connections) |
| `allow_layout_override` | bool | whether a viewer may pick their own placement instead |
| `parent_id` | fk maps, null | set on a **tab**: the map it is a tab of; cascade |
| `tab_name` | text | what the tab is called in the bar; `Main` on a map nobody has split |
| `tab_order` | int | left to right in the bar; ties fall back to the id |
| `created_at`  | timestamptz |                                                             |

**Invariants & expected behaviour**

- A map always has at least one **owner**, recorded as a `role = owner` row in
  [`map_access`](./access.md#map_access) (there is no `owner_id` column).
- On creation, the map gets an `owner` access grant for its creator's character.
- The icon/logo is **uploaded to object storage** (S3-style or a static asset dir);
  `image_url` holds only the reference. We do not store image bytes in Postgres.
- **Automatic placement derives positions, it does not store them.** A map on `tree`
  keeps every `position_x` / `position_y` exactly as it was left, so switching back finds
  the chain as people dragged it. The tree is computed on the client from the connections,
  rooted at the pinned systems (see
  [map-canvas.md](../legacy/map-canvas.md#8-layout-modes-the-second-rendering-mode)).
- A viewer's own choice lives in `map_user_settings.layout_override` and only counts while
  the map sets `allow_layout_override`; `null` follows the map.
- **A tab is a map.** A map split over several canvases is one row per canvas: the map
  itself, which is its own first tab, and one child row per further tab (`parent_id`).
  One level only: a trigger refuses a tab of a tab.
- **Facts on the map, drawings on the tab.** What is known is stored once, on the root
  (`map_root(id)`): [`map_systems`](#map_systems), [`signatures`](#signatures),
  [`wormholes`](#wormholes) and `removed_signatures`. What is drawn is stored per tab:
  [`map_solar_systems`](#map_solar_systems), [`map_connections`](#map_connections),
  `removed_nodes`, `removed_connections`, the aliases and the history. A scan pasted on one
  tab shows on every tab, and one hole can be drawn on several.
- **How a tab reads the facts.** Through two views, `tab_signatures` and
  `tab_connections`, which list the root's rows under each tab's id with the hole's state
  beside them (and, for a signature, the edge this tab draws for its hole as
  `connection_id`). Reads use the views; writes go to the tables.
- **What a tab takes from its map.** Grants: the `map_access_live` view lists a map's
  grants under each of its tabs, so every role check works on either id. Sharing,
  per-viewer settings, the watchlist and the ignore list are stored on the parent and
  looked up through `map_root(id)`. The naming, placement and ghost settings are copied
  onto each tab's row by trigger, on creation and whenever the map's change.
- **Telling the other tabs.** A command runs on one tab. `MapTx::commit` repeats its
  signature and hole events on the other tabs of the map, and reconciles their ghosts.
- Deleting a map cascades to its solar systems, connections, signatures, details,
  and access entries (nothing dangles). Removing the map should also clean up its
  uploaded image from object storage (app-level, outside the DB transaction).

---

## `map_solar_systems`

*Ephemeral placement.* A solar system *as currently placed on a map*. Holds only data that is meaningful
while the system is on the map; removing the system deletes this row.

| Column            | Type        | Notes                                            |
|-------------------|-------------|--------------------------------------------------|
| `id`              | pk          |                                                  |
| `map_id`          | fk maps     |                                                  |
| `solar_system_id` | int, null   | → [`solar_systems`](./universe.md#solar_systems); null = a **ghost** |
| `position_x`      | int/float   | grid position on the map                         |
| `position_y`      | int/float   | grid position on the map                         |
| `alias`           | text, null  | temporary, user-set; lost on removal             |
| `raised_by_signature_id` | fk signatures, null | the scan this ghost is the far side of; cascade |
| `hangs_off_id`    | fk self, null | the placement the scan was made in; cascade    |
| `created_at`      | timestamptz |                                                  |

### Ghost placements

A wormhole signature is known before the system behind it is. A **ghost** is that far
side on the map: a placement with **no** `solar_system_id`, hanging off the system the
signature was scanned in, so a chain can be laid out and named before anyone flies it.
Any way of saying a hole is there raises one — a pasted scan, a signature typed in by
hand, or an existing signature recategorised as a wormhole.

Ghosts are ordinary placements deliberately, not a table of their own: connections
already reference `map_solar_systems.id` rather than a solar system, so a ghost gets
edges, a position, an alias, and the connection's life-cycle bookkeeping with no second
kind of node anywhere. What sets one apart is the two columns it fills in and a real
system leaves null — `raised_by_signature_id` and `hangs_off_id`, the scan it was drawn
for and the placement that scan was made in. A check constraint makes those the two
shapes a row is allowed to take, and both foreign keys cascade, so the two rules that
govern a ghost's life are the database's rather than any one write's: the scan goes, the
node goes; the system goes, what hung off it goes. What a ghost cannot have is anything
keyed by *system*:
[`signatures`](#signatures) and
[`map_systems`](#map_systems) both hang off
`(map_id, solar_system_id)`, so a ghost holds no scan and no intel until it is resolved.

**Invariants & expected behaviour**

- Unique `(map_id, solar_system_id)` — a system appears at most once per map. Nulls are
  distinct in Postgres, so this caps real systems without capping ghosts.
- A system always has an `(x, y)` position while placed.
- A map has at most one **home** (a partial unique index) and at most two **rally
  points**. A rally point is a `rallied_at` timestamp (`is_rally` is generated from it),
  so setting a third can clear the oldest. The cap is the app's: an index can only say
  one.
- A ghost is never **home**, **rally** or **pinned** (a check constraint). The first two
  mean a place you can go; pinning means a place you have decided matters, which holds the
  node still, roots the tree layout and is passed over by every sweep — that last one
  would let a ghost outlive the connection it is the far side of.
- Nothing may be **connected** to a ghost by hand, from either end: an edge out of it
  would claim the unknown system on its far side leads somewhere, which is the one thing
  nobody knows yet. The hole's own connection, made when it is raised, is the only one it
  has.
- **Resolving** a ghost sets its `solar_system_id`. If that system is *already* on the
  map (the hole led back into the chain), the ghost is **merged** instead: its
  connections move to the existing placement and the ghost row is deleted. The same
  path serves the manual "assign a system" action and the jump tracker, which discovers
  the same fact by flying it.
- A ghost lasts exactly as long as its scan says an unmapped hole is there. Deleting the
  signature or the system it hangs off cascades the node away; retyping the signature,
  linking it to a real system, or unlinking it leaves a node nothing claims, and that is
  swept up too. Every removal snapshots what it takes, so one undo brings the lot back. A
  **real** system left without connections stays: somebody put that on the map on purpose.
- The rule is re-established after **every** command rather than by the writes that
  happen to remember (`ghost::reconcile`), which is also how the `ghost_unlinked_wormholes`
  setting takes effect: turning it on draws the holes already scanned, turning it off takes
  those nodes away, leaving the scans alone. A consequence worth stating: cutting a ghost's
  edge, or unlinking its signature, does not make the hole go away — the scan still says it
  is there, so it is drawn again. Deleting the signature is how you say it was never found.
- The alias is **ephemeral**: removing the system from the map and re-adding it does
  **not** restore the previous alias.
- Removing a system deletes its placement, its **signatures**, and its connections —
  but **not** its persisted details (next table).

---

## `map_systems`

*What the map knows about a solar system.* Per-`(map, system)` intel that must **survive**
the system being removed from the map and be shown again when it is re-added. Lives
independently of `map_solar_systems`, and on the map rather than on a tab: `map_id` is
always the root (`map_root`), which a trigger enforces, so every tab reads the same row.

| Column             | Type        | Notes                                                    |
|--------------------|-------------|----------------------------------------------------------|
| `id`               | pk          |                                                          |
| `map_id`           | fk maps     |                                                          |
| `solar_system_id`  | int         | SDE `_key`                                               |
| `status`           | enum        | `unknown` (default) / `friendly` / `hostile` / `active` / `unscanned` / `empty` |
| `notes`             | text, null  | member-gated markdown notes (viewers never receive them)  |
| `notes_created_at` | timestamptz, null | when the notes were first written                  |
| `notes_created_by` | fk characters, null | who first wrote them; set null when the character goes |
| `notes_updated_at` | timestamptz, null | when they were last changed                        |
| `notes_updated_by` | fk characters, null | who last changed them; set null when the character goes |
| `occupying_group`  | text, null  | who holds the system (intel)                             |
| `callout`          | text, null  | one line shown on the node, 1 to 100 characters          |
| `callout_at`       | timestamptz, null | when it was set; null exactly when `callout` is   |
| `callout_by`       | fk characters, null | who set it; set null when the character goes    |
| `callout_expires_at` | timestamptz, null | when it lapses; null stands until cleared       |
| `signatures_pasted_at` | timestamptz, null | when a scan was last pasted into the system    |
| `updated_at`       | timestamptz |                                                          |

**Invariants & expected behaviour**

- Unique `(map_id, solar_system_id)`.
- Created by trigger when a node or a signature first names the system, so both can
  point at it.
- A row may exist with **no** `map_solar_systems` row (the system is not drawn on any
  tab). Its intel and its signatures stay.
- Round-trip: add system, set status and occupying group, remove, re-add: the status
  and occupying group are still there.
- Deleting the **map** removes its rows; removing a **system** does not.
- The notes say who first wrote them and who changed them last. The first author stays
  through every edit; clearing the notes clears all four columns, and the next to write
  is the author. Notes written before the columns existed have none. Undo puts the
  authors back with the text (`restore_notes`).
- A callout that has lapsed stays in its row until the next one is written over it.
  Reads go through the view `map_system_callouts`, which holds only the ones still
  standing (with the author's name), so none of them has to check the clock.

---

## `signatures`

A cosmic signature in a system, as scanned from the in-game probe scanner. Stored on the
map, not on a tab, and tied to the system ([`map_systems`](#map_systems)), not to a node:
a system does not have to be drawn anywhere to have signatures. The catalogue of signature
groups and known wormhole types is [custom static reference](./static.md).

| Column            | Type             | Notes                                                       |
|-------------------|------------------|-------------------------------------------------------------|
| `id`              | pk               |                                                             |
| `map_id`          | fk maps          | always the root; a trigger rewrites a tab's id to it        |
| `solar_system_id` | int              | SDE `_key`, with `map_id` an fk to `map_systems`            |
| `signature_id`    | text             | in-game id, e.g. `ABC-123`                                  |
| `group`           | enum             | `wormhole`, `data`, `relic`, `gas`, `combat`, `ore`, `homefront`, `faction_warfare`, `unknown` |
| `signature_type_id` | fk signature_types, null | the matched catalog type ([static reference](./static.md)) |
| `name`            | text, null       | raw scanner type name when no catalog type matched          |
| `wormhole_id`     | fk wormholes, null | the hole this is one end of; set for `wormhole`, null otherwise |
| `created_at`      | timestamptz      |                                                             |
| `updated_at`      | timestamptz      | last real change; a paste that changes nothing leaves it    |
| `seen_at`         | timestamptz      | last scanned, named in a paste, or edited                   |

**Invariants & expected behaviour**

- Unique `(map_id, solar_system_id, signature_id)`.
- A `wormhole` signature always has a hole and nothing else ever does. Triggers see to
  it: a hole is made on insert or when the group becomes `wormhole`, and let go when the
  group changes away.
- Unique `(wormhole_id, solar_system_id)`: a hole has one signature per end.
- Mass, lifetime and size are the hole's. `tab_signatures` shows them beside the
  signature, with `connection_id`, the edge the tab draws for that hole.
- `signature_id` is exactly 7 characters (`ABC-123`), enforced on add and paste.
- **Paste is upsert-only** (legacy semantics): it adds new sigs and refreshes existing
  ones (`group` = pasted else keep; an existing wormhole `signature_type_id` always
  survives; a site row takes the pasted catalog match or is cleared when only an
  unmatched raw name was pasted; recategorizing a hole to a site drops its hole and so
  its link). It never deletes and never touches the hole's state. Rows missing from a
  scan are removed explicitly via the bulk delete. A pasted id that was set aside by a
  removal comes back as it was (see [removed rows](#what-a-removal-sets-aside)).
- **Delete cascade** (legacy): deleting a signature also deletes the edge drawn for its
  hole unless another signature *in the same system* is on that hole, and an edge that
  goes takes the signatures at both ends unless another tab still draws the hole
  (`maps::removal`). The bulk delete additionally removes the far end of each deleted
  connection when it is not pinned / home / rally and has no remaining connections. The
  system the signatures were in always stays.
- **Removing a system** takes its signatures unless another tab still draws it. They are
  set aside, not lost.
- **Expiry:** a background loop purges wormhole sigs older than 3 days whose hole has no
  edge on any tab, and other sigs not seen for 7 days (a paste refreshes `seen_at`,
  keeping live sites alive). A hole that is drawn never expires this way.

---

## `wormholes`

One row per hole: the single place its state is kept. The signatures at its ends and the
edges drawn for it all point here, so there is nothing to keep in step.

| Column          | Type                 | Notes                                                    |
|-----------------|----------------------|----------------------------------------------------------|
| `id`            | pk                   |                                                          |
| `map_id`        | fk maps              | the root                                                 |
| `mass_status`   | enum, null           | `stable`, `reduced` ("massed"), `critical`               |
| `time_status`   | enum, null           | `stable`, `eol` (≈ <4h), `critical` (≈ <1h, "super EOL"), `expired` (closure imminent) |
| `time_status_updated_at` | timestamptz, null | when `time_status` last changed (trigger-maintained) |
| `size`          | enum, null           | `xl`, `large`, `medium`, `small` (max-jumpable class)    |
| `preserve_mass` | bool                 | leave it to die instead of rolling it                    |
| `created_at`    | timestamptz          |                                                          |
| `updated_at`    | timestamptz          |                                                          |

A hole exists for as long as something points at it: a signature, an edge, or a row a
removal set aside. `null` state means unknown.

### Keeping a connection and its signatures consistent

They read the same row. What is left is deciding *which* row, and that happens in the
database (`migrations/0051_wormholes.sql`), so no write path can get it wrong:

- **A hole of its own.** A wormhole signature or a wormhole edge that is inserted without
  a hole gets a new one (`wormhole_new`).
- **Link is a merge** (`wormhole_link(signature, connection)`). The signature moves onto
  the edge's hole. The state becomes the **worst non-null value per field**: `mass`
  `stable < reduced < critical`; `time` `stable < eol < critical < expired`; `size`
  `xl < large < medium < small`. Worst-wins is order-independent, and the map never looks
  healthier than any observation of the hole. The ordered enums are mirrored in
  `src/maps/mod.rs`. A signature already on that side of the edge's hole is displaced
  onto a copy. What else was on the signature's old hole comes along, unless the tab
  already draws an edge for it, in which case the signature moves alone.
- **Unlink splits** (`wormhole_unlink(signature, tab)`). The signature gets a copy of the
  hole, so it keeps what it last knew, unless no tab draws the hole any more, in which
  case it simply keeps it.
- **Locked by type.** An identified wormhole type dictates `size`. When a signature of a
  hole that has an edge carries a catalog type with a maximum jump mass
  (`wormhole_types.max_mass_per_jump`; K162 carries none), the hole's `size` is the size
  that mass admits: `<= 5,000,000 kg` `small`, `<= 62,000,000` `medium`,
  `<= 375,000,000` `large`, else `xl` (the same thresholds as `sizeForJumpMass`
  client-side). The lock wins over any edit (`wormholes_before_update`). Should two
  signatures identify the hole with different masses, the most restrictive wins. Once
  nothing identifies it any more, the lock lifts and the hole keeps the size it has.
- **An orphan goes** (`wormhole_release`). When the last thing pointing at a hole is
  gone, so is the hole.

The relationship itself (one signature per end, one edge per tab) is held by unique
indexes.

---

## What a removal sets aside

Taking a system off the map is often undone hours later, when someone rolls back into the
chain. So a removal does not destroy what went with the system: a `before delete` trigger
on `map_solar_systems` moves it into three tables with the same columns as the live ones
plus `removed_at`; a set-aside edge also keeps `removal_id` (the transaction's id), which tells this removal's edges from an earlier one's.

| Table                 | Stored on | Holds                                                    |
|-----------------------|-----------|----------------------------------------------------------|
| `removed_nodes`       | the tab   | the node: position, alias, home and pinned marks         |
| `removed_connections` | the tab   | its edges to real systems, ends kept as solar system ids |
| `removed_signatures`  | the map   | the system's signatures, and those at the far ends of its holes |

- Only the removal of a system sets aside. A signature deleted by hand and a connection
  deleted alone (a rolled hole) are gone for good.
- A signature stays live while another tab still draws its system, and a hole's
  signatures stay while another tab still draws the hole.
- Ghosts are not set aside: they are raised again from the signature that implies them.
- A system put back comes back **empty**. `maps::removed::removed_offer` says what a
  restore from it would bring back. Its own `removed_nodes` row is what marks it as
  having come back, so the offer is made on that system only, until a restore, a
  dismissal (`DismissRemoved`, which drops the rows) or the cutoff ends it. The
  `RestoreRemoved` command brings it: every
  system reachable from it through set-aside edges, at its old position shifted onto the
  entered system's node, the edges between them, and their signatures. What is on the map
  again is passed over (no second node, no second edge for a hole, no second signature
  with the same id). Undo takes it away and sets it aside again, with the node of the
  system asked from, so the offer is back.
- A paste brings back the set-aside signatures whose ids it names, with their type, name
  and hole.
- Undoing the removal itself restores from the undo snapshot and drops the set-aside
  rows.
- What was set aside more than 48 hours ago (`removed::KEPT_HOURS`, the longest a hole
  lives) is neither offered nor restored. The expiry loop deletes it, and with it the
  holes nothing else points at.

---

## `map_watchlist`

Systems whose jump distance the navigation panel tracks (legacy
`map_route_solarsystems`). Map-scoped and shared; jump counts are computed
client-side, so the row is just membership plus the pin flag.

| Column | Type | Notes |
|---|---|---|
| `id` | pk | |
| `map_id` | fk maps | cascade |
| `solar_system_id` | fk solar_systems | unique per map |
| `is_pinned` | bool | pinned entries surface as route quick-picks |

Mutations are Member+, reads Viewer+; every change publishes
`MapEvent::WatchlistChanged`.

## `map_personal_watchlist`

One user's own watchlist on a map, seen by nobody else (after legacy PR #101). Same
columns as `map_watchlist` plus `user_id` (fk users, cascade), unique per map, user and
system. Any Viewer+ may keep one. Not a map command: no history, no undo, not exported;
a change only tells the user's own tabs, with `UserEvent::PersonalWatchlistChanged`.

---

## `map_ignored_solar_systems`

Systems the map as a whole keeps out of the way (legacy `map_ignored_solarsystems`):
the router steers around them for everyone, server-side searches (the Discord `route`
command, proximity and killmail alerts) never pass through them, and mapping as you fly
never places them. Map-scoped and shared, unlike the viewer's own route-around list,
which stays in the browser. The row is membership only.

| Column | Type | Notes |
|---|---|---|
| `id` | pk | |
| `map_id` | fk maps | cascade |
| `solar_system_id` | fk solar_systems | unique per map |

Mutations are Manager+ (the list changes what every pilot on the map sees and where
their jumps land), reads Viewer+; every change publishes
`MapEvent::IgnoredSystemsChanged`.

---

## `map_structures`

*Structures the map has written down*, whoever owns them. On the map rather than on a tab.

| Column | Type | Notes |
|---|---|---|
| `id` | pk | |
| `map_id` | fk maps | the root |
| `structure_id` | bigint, null | EVE's id, for one that came from a pilot's items, a pasted link or the public list |
| `solar_system_id`, `type_id`, `name`, `notes` | null | as members wrote them; notes are markdown |
| `owner_corporation_id`, `owner_alliance_id` | fk, null | who members say owns it, at most one of the two |
| `gone_at` | timestamptz, null | a member marked it as gone |
| `created_at`, `created_by`, `updated_at`, `updated_by` | | who wrote it and who changed it last |

**Invariants & expected behaviour**

- Unique `(map_id, structure_id)`.
- A blank column falls back to `map_structure_facts` or
  [`public_structures`](./universe.md#public_structures), whichever ESI said last, so one without a `structure_id` needs
  a `solar_system_id`.
- Every change is a map command with an undo, which puts authors and times back as well.

## `map_structure_facts`

What ESI said about a structure, keyed `(map_id, structure_id)`: `name`, `solar_system_id`,
`type_id`, `owner_corporation_id`, `described_at`. ESI describes a structure only to pilots
who may dock there, so this holds only what it told the characters of members who let this
map know of their items in it. Never filled from [`structures`](./universe.md#structures),
which everyone on the instance feeds. It stays when a member leaves or takes their items
back, and is not part of the history.

## `map_structure_seeds` and `asset_structures`

`asset_structures` is where a character has items in player structures, kept by the
[asset watch](../processes.md#asset-watch) and private to its user, with what ESI told that
character about each. A
`map_structure_seeds` row `(map_id, structure_id, character_id)` lets one map know of one of
them, and can be there before the item is, which is what pasting a link does. It is not part of the history, so nobody's undo shares what its pilot took back, and
it outlives the `map_structures` row for the same structure.

`map_user_settings.asset_structures_shared` says the same for all of a user's structures at
once. Nothing is written for those: the view `map_asset_sharers` has the characters it goes
for, and the map's list reads their `asset_structures` as they are, until a member writes
something about one and it gets a `map_structures` row and its facts. The view
`map_structure_watchers` has both kinds of sharing.

---

## `map_connection_jumps`

Every observed or manually logged transit through a wormhole connection, with the
ship's hull mass — the ledger behind the connection's mass-remaining estimate
(`jumps_count` / `jumps_mass_sum` aggregates on the connection payload).

| Column | Type | Notes |
|---|---|---|
| `id` | pk | |
| `map_id` | fk maps | cascade |
| `connection_id` | fk map_connections, null | null = pending (observed before the hole was mapped); cascade |
| `character_id` | fk characters, null | set null on character delete (the ledger survives) |
| `from_solar_system_id` / `to_solar_system_id` | fk solar_systems | transit direction |
| `ship_type_id` | fk types, null | set null |
| `ship_name` | text, null | |
| `mass` | bigint | hull mass in kg (`types.mass`); ±10% in game |
| `is_manual` | bool | manual entries; tracked jumps stay false even when corrected |

**Capture rules** (`src/maps/jumps.rs::record_transit`, called from the location
poller on every system change of a tracked character):

- Stargate pairs (per the `stargates` table) are never logged.
- Only maps where the character's user opted in (`map_user_settings.tracking_allowed`)
  and holds Member+ participate.
- A matching `wormhole` connection (either direction) claims the row immediately; a
  lone `stargate` edge means gate travel on that map → skip; no edge at all leaves a
  **pending** row (`connection_id` null) when the origin system is placed.
- A wormhole connection created within **120 s** claims matching pending rows;
  unclaimed rows are pruned after **10 minutes**. Claimed rows live until the
  connection (or map) dies, via cascade.
- The jump log endpoint returns a page at a time (50 rows, at most 200), sorted and
  filtered by the query; the aggregates are always full sums.
- The mass estimate is independent of the manual `mass_status` flag, and
  `preserve_mass` does not affect the math (display-only, matching legacy).

---

## `map_connections`

An edge between two nodes on one tab. A wormhole edge is the drawing of a
[hole](#wormholes); a stargate edge is just a known gate.

| Column          | Type                 | Notes                                                    |
|-----------------|----------------------|----------------------------------------------------------|
| `id`            | pk                   |                                                          |
| `map_id`        | fk maps              | the tab                                                  |
| `from_system`   | fk map_solar_systems |                                                          |
| `to_system`     | fk map_solar_systems |                                                          |
| `type`          | enum                 | `wormhole`, `stargate`                                   |
| `wormhole_id`   | fk wormholes, null   | set for `wormhole`, null for `stargate`                  |
| `created_at`    | timestamptz          |                                                          |
| `updated_at`    | timestamptz          |                                                          |

**Invariants & expected behaviour**

- Connects two **distinct** systems in the **same** map (`from <> to`).
- The same pair may be connected **more than once** — parallel edges are allowed (two
  separate holes between the same systems), so there is no uniqueness constraint on
  `(map_id, from_system, to_system)`.
- Mass, lifetime, size and `preserve_mass` are the hole's; `tab_connections` shows them
  beside the edge. A hole drawn before it is scanned has a hole row all the same, so it
  can be marked massed or EOL. Unique `(wormhole_id, map_id)`: a tab draws a hole once,
  and several tabs may each draw it.
- A `wormhole` connection has up to two signatures (those of its hole, one per end); a
  `stargate` connection has none.
- Removing either endpoint system deletes the connection. Its signatures keep the hole.

