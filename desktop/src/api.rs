//! The few calls the app makes, with a personal access token. Blocking: the app runs them on
//! GPUI's background executor, and a handful of requests per jump needs nothing more.

use std::time::Duration;

use anyhow::{Context as _, Result, anyhow};
use serde::{Deserialize, Serialize};

use crate::scan::PastedSignature;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum MassStatus {
    Stable,
    Reduced,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TimeStatus {
    Stable,
    Eol,
    Critical,
    Expired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum WormholeSize {
    Xl,
    Large,
    Medium,
    Small,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ConnectionKind {
    Wormhole,
    Stargate,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct MapEntry {
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub is_archived: bool,
}

#[derive(Debug, Clone, Deserialize)]
struct AliasSuggestion {
    alias: Option<String>,
}

/// The question behind a signature's bookmark: where the hole is, where it leads, and what
/// is known of it. The server's naming strategy answers it.
#[derive(Debug, Clone, Default, Serialize)]
pub(crate) struct NameBookmark {
    /// The placement the bookmark is made in.
    pub near: i64,
    /// The node the hole leads to, ghost or system, when it is on the map.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destination: Option<i64>,
    pub suggest_alias: bool,
    pub claim_alias: bool,
    pub signature_id: Option<String>,
    pub signature_type_id: Option<i64>,
    pub size: Option<WormholeSize>,
    pub mass_status: Option<MassStatus>,
    pub time_status: Option<TimeStatus>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct BookmarkName {
    pub text: String,
    /// The alias suggested for a destination that had none.
    pub suggested_alias: Option<String>,
}

/// The bookmark leading to one end of a connection.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct EndBookmark {
    pub node: i64,
    pub text: String,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct MapInfo {
    /// The id this was read under: the map's, or one of its tabs'.
    #[serde(skip)]
    pub id: i64,
    pub name: String,
}

/// One of the canvases a map is split over. Its id is a map id like any other: its systems,
/// connections and signatures are read and written under it.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Tab {
    pub id: i64,
    pub name: String,
}

/// What another tab draws.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct TabNetwork {
    pub tab_id: i64,
    /// Solar system ids.
    #[serde(default)]
    pub systems: Vec<i64>,
}

/// A placed system. Ghosts (holes nobody has flown yet) are kept apart as [`Ghost`]s:
/// nothing can be jumped into one, but a jump can say which system it was.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct PlacedSystem {
    pub id: i64,
    pub solar_system_id: i64,
    pub name: String,
    pub alias: Option<String>,
    pub region: String,
    #[serde(default)]
    pub region_id: i64,
    #[serde(default)]
    pub constellation_id: i64,
    pub wormhole_class_id: Option<i64>,
    pub security_status: f64,
    #[serde(default)]
    pub position_x: f64,
    #[serde(default)]
    pub position_y: f64,
    #[serde(default)]
    pub statics: Vec<Static>,
    /// One of the map's homes.
    #[serde(default)]
    pub is_home: bool,
}

/// A wormhole a system always has.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Static {
    pub code: String,
}

/// A hole drawn on the map that nobody has been through, so its system is unknown.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Ghost {
    pub id: i64,
    pub alias: Option<String>,
    #[serde(default)]
    pub position_x: f64,
    #[serde(default)]
    pub position_y: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Connection {
    pub id: i64,
    pub from_system: i64,
    pub to_system: i64,
    pub kind: ConnectionKind,
    pub mass_status: Option<MassStatus>,
    pub time_status: Option<TimeStatus>,
    /// The biggest ship class it takes, once anyone has said.
    #[serde(default)]
    pub size: Option<WormholeSize>,
    /// Rolling it is off: the hole is kept for the way home.
    #[serde(default)]
    pub preserve_mass: bool,
    #[serde(default)]
    pub created_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[expect(
    clippy::struct_field_names,
    reason = "the server's JSON names these signature_id and signature_type_id"
)]
pub(crate) struct Signature {
    /// The row's key, which edits and deletes name.
    #[serde(default)]
    pub id: i64,
    /// The scanner id, `ABC-123`.
    pub signature_id: String,
    pub solar_system_id: i64,
    pub signature_type_id: Option<i64>,
    pub connection_id: Option<i64>,
    /// `wormhole`, `data`, …, `unknown` for one nobody has categorised.
    #[serde(default)]
    pub group: String,
    /// The scanner's type name when no catalog type matched.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub size: Option<WormholeSize>,
    #[serde(default)]
    pub mass_status: Option<MassStatus>,
    #[serde(default)]
    pub time_status: Option<TimeStatus>,
    #[serde(default)]
    pub created_at: chrono::DateTime<chrono::Utc>,
    #[serde(default)]
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct SignatureCategory {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct SignatureType {
    pub id: i64,
    /// The wormhole code, `H296`; `None` for anything that is not a wormhole.
    pub signature: Option<String>,
    pub name: String,
    pub signature_category_id: i64,
    /// Where a wormhole type leads, as a class id.
    pub target_class: Option<i64>,
    /// The heaviest ship it lets through, in kg; wormhole types only.
    #[serde(default)]
    pub max_jump_mass: Option<f64>,
    /// A note telling two types with the same code apart, shown after it.
    #[serde(default)]
    pub extra: Option<String>,
    /// The system classes it can appear in.
    #[serde(default)]
    pub spawn_areas: Vec<i64>,
    /// Where in known space it is limited to; both empty means anywhere.
    #[serde(default)]
    pub regions: Vec<i64>,
    #[serde(default)]
    pub constellations: Vec<i64>,
    /// Systems it is named for, where it replaces the rest of its category.
    #[serde(default)]
    pub systems: Vec<i64>,
}

impl SignatureType {
    /// Whether it can spawn in this system. Regions only count in known space: pirate
    /// sites in C1-C3 spawn whatever the region. An unknown class rules nothing out.
    pub(crate) fn spawns_in(&self, system: &PlacedSystem) -> bool {
        if self.names(system) {
            return true;
        }
        let Some(class) = system.wormhole_class_id else {
            return true;
        };
        if !self.spawn_areas.contains(&class) {
            return false;
        }
        if !(7..=9).contains(&class) || (self.regions.is_empty() && self.constellations.is_empty())
        {
            return true;
        }
        self.regions.contains(&system.region_id)
            || self.constellations.contains(&system.constellation_id)
    }

    /// Whether it is named for this system, as the Sansha sites are for the shattered
    /// wormholes Sansha's Nation holds.
    pub(crate) fn names(&self, system: &PlacedSystem) -> bool {
        self.systems.contains(&system.solar_system_id)
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct SignatureCatalog {
    pub categories: Vec<SignatureCategory>,
    pub types: Vec<SignatureType>,
}

/// Everything a bookmark needs from one map, fetched together after a jump.
#[derive(Debug, Clone)]
pub(crate) struct MapSnapshot {
    pub map: MapInfo,
    pub systems: Vec<PlacedSystem>,
    pub ghosts: Vec<Ghost>,
    pub connections: Vec<Connection>,
    pub signatures: Vec<Signature>,
    /// The map's tabs in bar order, this one among them; one or none for a map nobody split.
    pub tabs: Vec<Tab>,
    /// What the other tabs draw.
    pub elsewhere: Vec<TabNetwork>,
}

impl MapSnapshot {
    /// The map's name, with this tab's when the map has more than one.
    pub(crate) fn label(&self) -> String {
        match self.tab_name() {
            Some(tab) => format!("{} / {tab}", self.map.name),
            None => self.map.name.clone(),
        }
    }

    /// This tab's name, when the map has more than one.
    pub(crate) fn tab_name(&self) -> Option<&str> {
        (self.tabs.len() > 1)
            .then(|| self.tabs.iter().find(|t| t.id == self.map.id))
            .flatten()
            .map(|t| t.name.as_str())
    }

    /// The first other tab in bar order that draws a solar system.
    pub(crate) fn tab_drawing(&self, solar_system_id: i64) -> Option<i64> {
        self.tabs.iter().map(|t| t.id).find(|id| {
            self.elsewhere
                .iter()
                .any(|n| n.tab_id == *id && n.systems.contains(&solar_system_id))
        })
    }

    /// The placed system called `name`. The game writes names the way the SDE has them, but
    /// compare without case anyway.
    pub(crate) fn system_named(&self, name: &str) -> Option<&PlacedSystem> {
        self.systems
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(name))
    }

    /// The wormhole between two placed systems, in either direction.
    pub(crate) fn connection_between(&self, a: i64, b: i64) -> Option<&Connection> {
        self.connections.iter().find(|c| {
            c.kind == ConnectionKind::Wormhole
                && ((c.from_system == a && c.to_system == b)
                    || (c.from_system == b && c.to_system == a))
        })
    }

    pub(crate) fn connection(&self, id: i64) -> Option<&Connection> {
        self.connections.iter().find(|c| c.id == id)
    }

    /// The signature a connection was found as, on whichever side.
    pub(crate) fn signature_on(&self, connection_id: i64) -> Option<&Signature> {
        self.signatures
            .iter()
            .find(|s| s.connection_id == Some(connection_id))
    }
}

/// What a hotkey changes on a connection. Fields left `None` stay as they are.
#[derive(Debug, Clone, Default, Serialize)]
pub(crate) struct StatusChange {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mass_status: Option<MassStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_status: Option<TimeStatus>,
}

/// A system looked up by name, for one the map does not have yet.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub(crate) struct SystemHit {
    pub id: i64,
    pub name: String,
    pub security: f64,
    pub wormhole_class_id: Option<i64>,
    #[serde(default)]
    pub region: String,
    /// Who holds the system, where anyone does.
    #[serde(default)]
    pub sovereignty: Option<Sovereignty>,
}

/// Who holds sovereignty in a system.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub(crate) enum Sovereignty {
    Alliance { id: i64, name: String },
    Corporation { id: i64, name: String },
    Faction { id: i64, name: String },
}

impl Sovereignty {
    pub(crate) fn name(&self) -> &str {
        match self {
            Sovereignty::Alliance { name, .. }
            | Sovereignty::Corporation { name, .. }
            | Sovereignty::Faction { name, .. } => name,
        }
    }

    /// The holder's logo at CCP's image server. A faction's is kept with the corporations.
    pub(crate) fn logo(&self) -> String {
        match self {
            Sovereignty::Alliance { id, .. } => {
                format!("https://images.evetech.net/alliances/{id}/logo?size=64")
            }
            Sovereignty::Corporation { id, .. } | Sovereignty::Faction { id, .. } => {
                format!("https://images.evetech.net/corporations/{id}/logo?size=64")
            }
        }
    }
}

/// A station found by name, with the system it is in.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub(crate) struct StationHit {
    pub id: i64,
    pub name: String,
    /// The kind of station, for its icon. Absent from a server that does not say yet.
    #[serde(default)]
    pub type_id: Option<i64>,
    /// The system it is in. Absent from a server that does not say yet.
    #[serde(default)]
    pub solar_system_id: Option<i64>,
    pub system_name: String,
    pub security: f64,
    #[serde(default)]
    pub is_trade_hub: bool,
}

/// A pilot the map follows who is online, and the system they are in.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PilotHit {
    pub character_id: i64,
    pub name: String,
    pub ticker: String,
    pub system: SystemHit,
    /// The station or structure they are docked in, where the map can name it.
    pub docked_at: Option<String>,
}

/// A kind of ship found by name.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub(crate) struct ShipHit {
    pub id: i64,
    pub name: String,
    pub group_name: String,
}

/// A pilot, corporation or alliance found by name.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub(crate) struct Subject {
    #[serde(rename = "subject_type")]
    pub kind: SubjectKind,
    #[serde(rename = "subject_id")]
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub ticker: Option<String>,
    /// A pilot's corporation, a corporation's alliance.
    #[serde(default)]
    pub member_of: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum SubjectKind {
    Character,
    Corporation,
    Alliance,
}

/// What a search found after EVE was asked as well.
#[derive(Debug, Deserialize)]
pub(crate) struct SubjectLookup {
    pub subjects: Vec<Subject>,
    /// Whether EVE could search by part of a name, or only for this exact one.
    pub by_part: bool,
}

/// A pilot as the map lists them: where they are is only an id.
#[derive(Debug, Deserialize)]
struct MapCharacter {
    character_id: i64,
    name: String,
    corporation_ticker: String,
    solar_system_id: Option<i64>,
    docked_at: Option<String>,
}

/// One of the account's characters, as the server lists them.
#[derive(Debug, Clone, Deserialize)]
struct CharacterRef {
    character_id: i64,
    name: String,
    /// Not said by a server from before it looked.
    #[serde(default)]
    in_capsule: bool,
}

/// The per-user map settings the app follows.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct UserSettings {
    #[serde(default)]
    pub suggest_alias: bool,
    /// Map jumps made in a capsule too.
    #[serde(default)]
    pub track_capsules: bool,
    /// List a system's statics first when picking a wormhole's type.
    #[serde(default)]
    pub show_statics_first: bool,
    /// How routes are chosen, as the website's route settings have it.
    #[serde(flatten)]
    pub routing: Routing,
}

/// Which of two ways is the better one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RoutePreference {
    Shorter,
    Safer,
    LessSecure,
}

/// A user's route settings for a map. What a server from before one of them leaves out is
/// what the website starts everyone with.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Routing {
    #[serde(default = "Routing::shorter", rename = "route_preference")]
    pub preference: RoutePreference,
    /// 0 to 100: how hard the safer and less secure preferences lean.
    #[serde(default = "Routing::half", rename = "security_penalty")]
    pub penalty: i32,
    /// The worst lifetime and mass of a hole still taken.
    #[serde(default = "Routing::critical", rename = "route_allow_time_status")]
    pub worst_time: TimeStatus,
    #[serde(default = "Routing::reduced", rename = "route_allow_mass_status")]
    pub worst_mass: MassStatus,
    /// Whether the map's holes are taken at all.
    #[serde(default = "Routing::yes", rename = "route_use_wormholes")]
    pub holes: bool,
    /// The smallest hole still taken. One nobody has sized is taken whatever this says.
    #[serde(default = "Routing::small", rename = "route_min_size")]
    pub min_size: WormholeSize,
    /// Whether EVE Scout's public holes out of Thera and Turnur are taken too.
    #[serde(default, rename = "route_use_evescout")]
    pub eve_scout: bool,
}

/// A public hole out of Thera or Turnur, as EVE Scout's scouts have it.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ScoutedHole {
    pub hub_solar_system_id: i64,
    pub solar_system_id: i64,
    pub mass_status: MassStatus,
    pub time_status: TimeStatus,
    /// `frigate`, `medium`, `large` or `capital`.
    #[serde(default)]
    pub max_ship_size: Option<String>,
}

impl ScoutedHole {
    /// Its size in the map's own words, where EVE Scout says one of them.
    pub(crate) fn size(&self) -> Option<WormholeSize> {
        match self.max_ship_size.as_deref()? {
            "frigate" => Some(WormholeSize::Small),
            "medium" => Some(WormholeSize::Medium),
            "large" => Some(WormholeSize::Large),
            "capital" => Some(WormholeSize::Xl),
            _ => None,
        }
    }
}

impl Routing {
    fn shorter() -> RoutePreference {
        RoutePreference::Shorter
    }
    fn half() -> i32 {
        50
    }
    fn critical() -> TimeStatus {
        TimeStatus::Critical
    }
    fn reduced() -> MassStatus {
        MassStatus::Reduced
    }
    fn yes() -> bool {
        true
    }
    fn small() -> WormholeSize {
        WormholeSize::Small
    }
}

impl Default for Routing {
    fn default() -> Self {
        Routing {
            preference: Routing::shorter(),
            penalty: Routing::half(),
            worst_time: Routing::critical(),
            worst_mass: Routing::reduced(),
            holes: true,
            min_size: Routing::small(),
            eve_scout: false,
        }
    }
}

/// One change to a signature, as the website's row makes it.
#[derive(Debug, Clone)]
pub(crate) enum SignatureEdit {
    Group(String),
    /// `None` for not known.
    Type(Option<i64>),
    Link(i64),
    Unlink,
    /// `None` for not known, the website's "fresh".
    Mass(Option<MassStatus>),
    /// `None` for healthy.
    Time(Option<TimeStatus>),
    /// On the signature's connection, not the signature.
    PreserveMass {
        connection: i64,
        on: bool,
    },
}

/// Record a jump: place the system, connect it and link the signature, as one undo.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct TrackJump {
    pub map_id: i64,
    pub from_map_solar_system_id: i64,
    pub to_solar_system_id: i64,
    pub x: f64,
    pub y: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signature_pk: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<WormholeSize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mass_status: Option<MassStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_status: Option<TimeStatus>,
}

/// Say which system a ghost turned out to be, with what the jump taught about the hole.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct ResolveGhost {
    pub map_id: i64,
    pub map_solar_system_id: i64,
    pub solar_system_id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<WormholeSize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mass_status: Option<MassStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_status: Option<TimeStatus>,
}

#[derive(Deserialize)]
struct RoutingGraph {
    adjacency: std::collections::HashMap<String, Vec<i64>>,
    #[serde(default)]
    security: std::collections::HashMap<String, f64>,
    #[serde(default)]
    jove: Vec<i64>,
    #[serde(default)]
    services: Vec<crate::near::Group>,
    #[serde(default)]
    corporations: Vec<crate::near::Group>,
}

#[derive(Deserialize)]
struct IgnoredSystem {
    solar_system_id: i64,
}

#[derive(Deserialize)]
struct MapView {
    map: MapInfo,
    systems: Vec<serde_json::Value>,
    connections: Vec<Connection>,
    // A server from before tabs sends neither.
    #[serde(default)]
    tabs: Vec<Tab>,
    #[serde(default)]
    elsewhere: Vec<TabNetwork>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Me {
    pub name: String,
}

#[derive(Deserialize)]
struct ApiErrorBody {
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    message: Option<String>,
}

/// What a heartbeat says about the characters it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Beat {
    /// This app maps their jumps.
    Hold,
    /// It no longer does.
    Release,
}

#[derive(Clone)]
pub(crate) struct Client {
    base: String,
    token: String,
    agent: ureq::Agent,
}

impl Client {
    pub(crate) fn new(base: &str, token: &str) -> Client {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(15)))
            .http_status_as_error(false)
            // The system's roots, so a local or company CA it trusts works here too.
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                    .build(),
            )
            .user_agent(crate::USER_AGENT)
            .build()
            .new_agent();
        Client {
            base: base.trim().trim_end_matches('/').to_string(),
            token: token.trim().to_string(),
            agent,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    fn read<T: serde::de::DeserializeOwned>(
        path: &str,
        mut response: ureq::http::Response<ureq::Body>,
    ) -> Result<T> {
        let status = response.status();
        if status.is_success() {
            return response
                .body_mut()
                .read_json::<T>()
                .with_context(|| format!("could not read the reply to {path}"));
        }
        let body = response.body_mut().read_json::<ApiErrorBody>().ok();
        let reason = body.and_then(|b| b.message.or(b.error));
        Err(match (status.as_u16(), reason) {
            (401, _) => anyhow!("the server did not accept the token"),
            (403, _) => anyhow!("this token has no access to that map"),
            (_, Some(reason)) => anyhow!("{path}: {reason}"),
            (code, None) => anyhow!("{path}: HTTP {code}"),
        })
    }

    fn get<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T> {
        let response = self
            .agent
            .get(&self.url(path))
            .header("Authorization", &format!("Bearer {}", self.token))
            .call()
            .with_context(|| format!("could not reach {}", self.base))?;
        Self::read(path, response)
    }

    fn post<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        body: &serde_json::Value,
    ) -> Result<T> {
        let response = self
            .agent
            .post(&self.url(path))
            .header("Authorization", &format!("Bearer {}", self.token))
            .send_json(body)
            .with_context(|| format!("could not reach {}", self.base))?;
        Self::read(path, response)
    }

    /// Who the token belongs to. `/api/me` answers `null` for nobody, which a token never is.
    pub(crate) fn me(&self) -> Result<Me> {
        self.get::<Option<Me>>("/api/me")?
            .ok_or_else(|| anyhow!("the server did not accept the token"))
    }

    pub(crate) fn maps(&self) -> Result<Vec<MapEntry>> {
        let mut maps: Vec<MapEntry> = self.get("/api/maps")?;
        maps.retain(|m| !m.is_archived);
        Ok(maps)
    }

    pub(crate) fn catalog(&self) -> Result<SignatureCatalog> {
        self.get("/api/signature-types")
    }

    pub(crate) fn snapshot(&self, map_id: i64) -> Result<MapSnapshot> {
        let view: MapView = self.get(&format!("/api/maps/{map_id}"))?;
        // Ghosts (holes nobody has been through) have no solar system to scan or jump to.
        let mut systems = Vec::new();
        let mut ghosts = Vec::new();
        let mut unreadable = 0;
        for s in view.systems {
            let id = s.get("id").cloned().unwrap_or_default();
            let read = match s.get("kind").and_then(|k| k.as_str()) {
                Some("system") => serde_json::from_value(s).map(|s| systems.push(s)),
                Some("ghost") => serde_json::from_value(s).map(|g| ghosts.push(g)),
                _ => Ok(()),
            };
            if let Err(err) = read {
                crate::log(format_args!("map {map_id}: skipped system {id}: {err}"));
                unreadable += 1;
            }
        }
        // Every one failing is the server's format changing, not one odd row.
        if unreadable > 0 && systems.is_empty() && ghosts.is_empty() {
            return Err(anyhow!(
                "could not read any of the map's {unreadable} systems; is the app out of date?"
            ));
        }
        let signatures = self.get(&format!("/api/maps/{map_id}/signatures"))?;
        Ok(MapSnapshot {
            map: MapInfo {
                id: map_id,
                ..view.map
            },
            systems,
            ghosts,
            connections: view.connections,
            signatures,
            tabs: view.tabs,
            elsewhere: view.elsewhere,
        })
    }

    /// The snapshot to work on, and the tab it is of. That is `tab`, unless `tab` is gone
    /// (then the map itself, `root`), or `here` names a system `tab` does not draw and
    /// another tab does: signatures and jumps belong on the tab the system is on.
    pub(crate) fn follow(
        &self,
        root: i64,
        tab: i64,
        here: Option<&str>,
    ) -> Result<(i64, MapSnapshot)> {
        let snapshot = match self.snapshot(tab) {
            Ok(snapshot) => snapshot,
            Err(err) if tab == root => return Err(err),
            Err(err) => {
                return match self.snapshot(root) {
                    Ok(map) if !map.tabs.iter().any(|t| t.id == tab) => Ok((root, map)),
                    _ => Err(err),
                };
            }
        };
        let elsewhere = here
            .filter(|here| snapshot.system_named(here).is_none() && !snapshot.elsewhere.is_empty())
            // Not finding the system only means staying put.
            .and_then(|here| self.find_system(here).ok().flatten())
            .and_then(|hit| snapshot.tab_drawing(hit.id));
        match elsewhere {
            Some(other) => Ok((other, self.snapshot(other)?)),
            None => Ok((tab, snapshot)),
        }
    }

    /// The system called `name` as the map knows it without drawing it, for its signatures.
    /// `None` when there is no such system, or the server is too old to say.
    pub(crate) fn unplaced_system(&self, map_id: i64, name: &str) -> Option<PlacedSystem> {
        let hit = self.find_system(name).ok().flatten()?;
        self.get(&format!("/api/maps/{map_id}/systems/unplaced/{}", hit.id))
            .ok()
    }

    /// Upsert a scan into a system's signatures. Never deletes: what the scan no longer sees
    /// is left for [`Client::remove_signatures`].
    pub(crate) fn paste(
        &self,
        map_id: i64,
        solar_system_id: i64,
        signatures: &[PastedSignature],
    ) -> Result<()> {
        self.post::<serde_json::Value>(
            &format!("/api/maps/{map_id}/signatures/paste"),
            &serde_json::json!({
                "map_id": map_id,
                "solar_system_id": solar_system_id,
                "signatures": signatures,
            }),
        )?;
        Ok(())
    }

    /// Delete signatures by row key, with the website's cascade: a hole left without a
    /// signature on that side goes, and so does a far system left with nothing.
    pub(crate) fn remove_signatures(&self, map_id: i64, keys: &[i64]) -> Result<()> {
        self.post::<serde_json::Value>(
            &format!("/api/maps/{map_id}/signatures/remove-bulk"),
            &serde_json::json!({ "map_id": map_id, "signature_pks": keys }),
        )?;
        Ok(())
    }

    pub(crate) fn grid(&self) -> Result<crate::jump::Grid> {
        self.get("/api/grid-config")
    }

    /// Which systems each system has a stargate to (a jump along one is travel, never a
    /// new hole), and the tables a nearest search reads.
    pub(crate) fn routing(
        &self,
    ) -> Result<(std::collections::HashMap<i64, Vec<i64>>, crate::near::Atlas)> {
        let graph: RoutingGraph = self.get("/api/routing-graph")?;
        let gates = graph
            .adjacency
            .into_iter()
            .filter_map(|(k, v)| Some((k.parse().ok()?, v)))
            .collect();
        let atlas = crate::near::Atlas {
            jove: graph.jove.into_iter().collect(),
            security: graph
                .security
                .into_iter()
                .filter_map(|(k, v)| Some((k.parse().ok()?, v)))
                .collect(),
            services: graph.services,
            owners: graph.corporations,
        };
        Ok((gates, atlas))
    }

    /// The systems with these ids, as a search would list them.
    pub(crate) fn resolve_systems(&self, ids: &[i64]) -> Result<Vec<SystemHit>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
        self.get(&format!("/api/systems/resolve?ids={}", ids.join(",")))
    }

    /// EVE Scout's public holes, as the server last read them.
    pub(crate) fn eve_scout(&self) -> Result<Vec<ScoutedHole>> {
        self.get("/api/evescout")
    }

    /// Change some of the user's settings for a map: what is left out stays as it is.
    pub(crate) fn save_user_settings(&self, map_id: i64, change: &serde_json::Value) -> Result<()> {
        self.post::<serde_json::Value>(&format!("/api/maps/{map_id}/settings/user"), change)?;
        Ok(())
    }

    pub(crate) fn user_settings(&self, map_id: i64) -> Result<UserSettings> {
        self.get(&format!("/api/maps/{map_id}/settings/user"))
    }

    /// The systems the map keeps off: a jump into one is flown, not mapped.
    pub(crate) fn ignored(&self, map_id: i64) -> Result<Vec<i64>> {
        let list: Vec<IgnoredSystem> = self.get(&format!("/api/maps/{map_id}/ignored"))?;
        Ok(list.into_iter().map(|i| i.solar_system_id).collect())
    }

    fn search<T: serde::de::DeserializeOwned>(&self, path: &str, q: &str) -> Result<T> {
        self.agent
            .get(&self.url(path))
            .query("q", q)
            .header("Authorization", &format!("Bearer {}", self.token))
            .call()
            .with_context(|| format!("could not reach {}", self.base))
            .and_then(|r| Self::read(path, r))
    }

    /// The systems named like `q`, best match first.
    pub(crate) fn search_systems(&self, q: &str) -> Result<Vec<SystemHit>> {
        self.search("/api/systems/search", q)
    }

    /// The stations whose name holds every word of `q`.
    pub(crate) fn search_stations(&self, q: &str) -> Result<Vec<StationHit>> {
        self.search("/api/stations/search", q)
    }

    /// The kinds of ship with `q` in their name.
    pub(crate) fn search_ships(&self, q: &str) -> Result<Vec<ShipHit>> {
        self.search("/api/ships/search", q)
    }

    /// The pilots, corporations and alliances the server knows by a name like `q`.
    pub(crate) fn search_subjects(&self, q: &str) -> Result<Vec<Subject>> {
        self.search("/api/access-subjects/search", q)
    }

    /// The same after asking EVE for the ones the server has not met, which takes longer.
    pub(crate) fn lookup_subjects(&self, q: &str) -> Result<SubjectLookup> {
        self.search("/api/access-subjects/lookup", q)
    }

    /// The pilots the map follows who are online somewhere, with the system each is in.
    /// Members only, as on the website.
    pub(crate) fn pilots(&self, map_id: i64) -> Result<Vec<PilotHit>> {
        let listed: Vec<MapCharacter> = self.get(&format!("/api/maps/{map_id}/characters"))?;
        let mut ids: Vec<i64> = listed.iter().filter_map(|c| c.solar_system_id).collect();
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
        let systems: Vec<SystemHit> =
            self.get(&format!("/api/systems/resolve?ids={}", ids.join(",")))?;
        Ok(listed
            .into_iter()
            .filter_map(|c| {
                let system = systems.iter().find(|s| Some(s.id) == c.solar_system_id)?;
                Some(PilotHit {
                    character_id: c.character_id,
                    name: c.name,
                    ticker: c.corporation_ticker,
                    system: system.clone(),
                    docked_at: c.docked_at,
                })
            })
            .collect())
    }

    /// The system called exactly `name`, ignoring case.
    pub(crate) fn find_system(&self, name: &str) -> Result<Option<SystemHit>> {
        let hits = self.search_systems(name)?;
        Ok(hits.into_iter().find(|h| h.name.eq_ignore_ascii_case(name)))
    }

    /// Point the autopilot of `character` at a system or station, or of every character
    /// that is online when there is no telling which one is flying.
    pub(crate) fn set_destination(
        &self,
        character: Option<&str>,
        destination_id: i64,
        route: crate::destination::Route,
    ) -> Result<()> {
        let mut body = serde_json::json!({
            "destination_id": destination_id,
            "clear_other_waypoints": route == crate::destination::Route::Replace,
        });
        let path = match character {
            Some(name) => {
                let mine: Vec<CharacterRef> = self.get("/api/me/characters")?;
                let id = mine
                    .iter()
                    .find(|c| c.name.eq_ignore_ascii_case(name))
                    .map(|c| c.character_id)
                    .ok_or_else(|| anyhow!("{name} is not on this account"))?;
                body["character_id"] = id.into();
                "/api/waypoints"
            }
            None => "/api/waypoints/all",
        };
        self.post::<serde_json::Value>(path, &body)?;
        Ok(())
    }

    /// Whether the server last saw `character` flying a capsule.
    pub(crate) fn in_capsule(&self, character: &str) -> Result<bool> {
        let mine: Vec<CharacterRef> = self.get("/api/me/characters")?;
        Ok(mine
            .iter()
            .any(|c| c.in_capsule && c.name.eq_ignore_ascii_case(character)))
    }

    /// Tell the server which characters' jumps this app maps onto `map_id`, so the website
    /// leaves them to it, or hand them back.
    pub(crate) fn desktop_heartbeat(
        &self,
        map_id: i64,
        characters: &[String],
        beat: Beat,
    ) -> Result<()> {
        self.post::<serde_json::Value>(
            "/api/desktop/heartbeat",
            &serde_json::json!({
                "map_id": map_id,
                "characters": characters,
                "active": beat == Beat::Hold,
            }),
        )?;
        Ok(())
    }

    pub(crate) fn track_jump(&self, cmd: &TrackJump) -> Result<()> {
        self.post::<serde_json::Value>(
            &format!("/api/maps/{}/track-jump", cmd.map_id),
            &serde_json::to_value(cmd)?,
        )?;
        Ok(())
    }

    pub(crate) fn resolve_ghost(&self, cmd: &ResolveGhost) -> Result<()> {
        self.post::<serde_json::Value>(
            &format!("/api/maps/{}/systems/resolve-ghost", cmd.map_id),
            &serde_json::to_value(cmd)?,
        )?;
        Ok(())
    }

    /// The alias the map's naming strategy gives a system reached from placement `origin`.
    pub(crate) fn suggest_alias(
        &self,
        map_id: i64,
        origin: i64,
        target_system: i64,
    ) -> Result<Option<String>> {
        let path = format!(
            "/api/maps/{map_id}/naming/alias?origin={origin}&target_system={target_system}"
        );
        Ok(self.get::<AliasSuggestion>(&path)?.alias)
    }

    /// The bookmark name the map's naming strategy gives a hole.
    pub(crate) fn name_bookmark(&self, map_id: i64, cmd: &NameBookmark) -> Result<BookmarkName> {
        self.post(
            &format!("/api/maps/{map_id}/naming/bookmark"),
            &serde_json::to_value(cmd)?,
        )
    }

    /// The bookmark for each end of a connection, as the map's naming strategy writes it.
    pub(crate) fn connection_bookmarks(
        &self,
        map_id: i64,
        connection_id: i64,
    ) -> Result<Vec<EndBookmark>> {
        self.get(&format!(
            "/api/maps/{map_id}/connections/{connection_id}/bookmarks"
        ))
    }

    /// Set a placement's alias; blank clears it.
    pub(crate) fn set_alias(
        &self,
        map_id: i64,
        map_solar_system_id: i64,
        alias: &str,
    ) -> Result<()> {
        let alias = alias.trim();
        self.post::<serde_json::Value>(
            &format!("/api/maps/{map_id}/systems/set-alias"),
            &serde_json::json!({
                "map_id": map_id,
                "map_solar_system_id": map_solar_system_id,
                "alias": (!alias.is_empty()).then_some(alias),
            }),
        )?;
        Ok(())
    }

    pub(crate) fn edit_signature(&self, map_id: i64, key: i64, edit: &SignatureEdit) -> Result<()> {
        let mut body = serde_json::json!({ "map_id": map_id, "signature_pk": key });
        let path = match edit {
            SignatureEdit::Group(group) => {
                body["group"] = group.as_str().into();
                "update"
            }
            SignatureEdit::Type(id) => {
                body["signature_type_id"] = serde_json::to_value(id)?;
                "update"
            }
            SignatureEdit::Link(connection) => {
                body["connection_id"] = (*connection).into();
                "link"
            }
            SignatureEdit::Unlink => "unlink",
            SignatureEdit::Mass(mass) => {
                body["mass_status"] = serde_json::to_value(mass)?;
                "update"
            }
            SignatureEdit::Time(time) => {
                body["time_status"] = serde_json::to_value(time)?;
                "update"
            }
            SignatureEdit::PreserveMass { connection, on } => {
                self.post::<serde_json::Value>(
                    &format!("/api/maps/{map_id}/connections/set-status"),
                    &serde_json::json!({
                        "map_id": map_id,
                        "connection_id": connection,
                        "preserve_mass": on,
                    }),
                )?;
                return Ok(());
            }
        };
        self.post::<serde_json::Value>(&format!("/api/maps/{map_id}/signatures/{path}"), &body)?;
        Ok(())
    }

    pub(crate) fn set_status(
        &self,
        map_id: i64,
        connection_id: i64,
        change: &StatusChange,
    ) -> Result<()> {
        let mut body = serde_json::to_value(change)?;
        body["map_id"] = map_id.into();
        body["connection_id"] = connection_id.into();
        self.post::<serde_json::Value>(
            &format!("/api/maps/{map_id}/connections/set-status"),
            &body,
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn system(class: i64, region_id: i64, constellation_id: i64) -> PlacedSystem {
        PlacedSystem {
            id: 1,
            solar_system_id: 1,
            name: "Somewhere".into(),
            alias: None,
            region: String::new(),
            region_id,
            constellation_id,
            wormhole_class_id: Some(class),
            security_status: 0.0,
            position_x: 0.0,
            position_y: 0.0,
            statics: Vec::new(),
            is_home: false,
        }
    }

    fn site(spawn_areas: Vec<i64>, regions: Vec<i64>, constellations: Vec<i64>) -> SignatureType {
        SignatureType {
            id: 1,
            signature: None,
            name: "Central Guristas Survey Site".into(),
            signature_category_id: 2,
            target_class: None,
            max_jump_mass: None,
            extra: None,
            spawn_areas,
            regions,
            constellations,
            systems: Vec::new(),
        }
    }

    #[test]
    fn regions_only_narrow_known_space() {
        let guristas = site(vec![2, 9], vec![10], Vec::new());
        assert!(guristas.spawns_in(&system(9, 10, 100)));
        assert!(!guristas.spawns_in(&system(9, 11, 110)));
        assert!(guristas.spawns_in(&system(2, 11, 110)));
        assert!(!guristas.spawns_in(&system(8, 10, 100)));
    }

    #[test]
    fn a_named_system_needs_no_class_or_region() {
        let haven = SignatureType {
            systems: vec![1],
            ..site(vec![9], vec![10], Vec::new())
        };
        assert!(haven.spawns_in(&system(4, 11, 110)));
    }

    #[test]
    fn a_constellation_matches_on_its_own() {
        let nebula = site(vec![9], Vec::new(), vec![100]);
        assert!(nebula.spawns_in(&system(9, 10, 100)));
        assert!(!nebula.spawns_in(&system(9, 10, 101)));
    }
}
