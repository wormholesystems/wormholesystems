//! The way home, for the autopilot. The game only flies gates, so "home" cannot be the
//! home system itself when that lies down a chain of holes: the destination is the system
//! where the chain is entered, the last one the gates reach on the shortest way there.
//! From there the map shows which hole to take.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

use crate::api::{
    Client, ConnectionKind, MapSnapshot, MassStatus, RoutePreference, Routing, ScoutedHole,
    SystemHit, TimeStatus, WormholeSize,
};
use crate::near::{Atlas, StationRef};

/// Where to point the autopilot to get home.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entrance {
    /// The system to fly to by gate.
    pub solar_system_id: i64,
    pub name: String,
    /// The home it leads to.
    pub home: String,
    /// Gate jumps to the entrance, then holes from there home.
    pub gates: usize,
    pub holes: usize,
}

/// What typing "home" has to offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WayHome {
    /// Somewhere to fly to.
    Fly(Entrance),
    /// Nothing to set, and why.
    Stay(String),
}

/// A system the map draws, found by what the map calls it, and how the autopilot gets
/// there.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Mapped {
    pub alias: Option<String>,
    pub system: SystemHit,
    /// Where to fly by gate to get there. `None` when there is nothing for the autopilot
    /// to fly: no way on the map, already there, or the first step is a hole.
    pub way: Option<Entrance>,
    /// How many jumps it is when the way starts with a hole right here.
    pub from_here: Option<usize>,
}

/// One of the nearest systems that have what was asked for, and how the autopilot gets
/// there.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Near {
    /// What was asked for, as the list calls it.
    pub label: String,
    /// Listed before everything else: see `Wanted::leads`.
    pub leads: bool,
    pub system: SystemHit,
    /// The station there that has it, and how many more do; `None` when it is the system
    /// itself that was asked for.
    pub station: Option<StationRef>,
    pub more: usize,
    /// As for a system the map draws; both `None` is being there already.
    pub way: Option<Entrance>,
    pub from_here: Option<usize>,
}

/// A way to somewhere the gates reach that is shorter through the map's holes, or the
/// only one there is.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Shortcut {
    /// The systems to fly to by gate on the way, in order: each one where a hole is taken.
    /// Empty when the first hole is right here.
    pub stops: Vec<(i64, String)>,
    /// How many jumps the whole way is, and how many of them are holes.
    pub jumps: usize,
    pub holes: usize,
    /// How many it is by gate alone; `None` when the gates do not get there.
    pub by_gate: Option<usize>,
    /// The way in a few words: each run of gates, and each hole.
    pub legs: Vec<Leg>,
}

/// One stretch of a way: a run of gate jumps, or one hole.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Leg {
    pub hole: bool,
    pub jumps: usize,
    /// Where it ends, and what the map calls it there.
    pub to: i64,
    pub alias: Option<String>,
    /// What that system is. `None` until it is looked up, or when it could not be.
    pub system: Option<SystemHit>,
}

/// What the search for a way came to.
enum Way {
    Fly(Entrance),
    /// The first step is a hole right here, into the system named; and how many jumps the
    /// whole way is.
    HoleHere(String, usize),
    /// Already there.
    Arrived,
    Unreachable,
}

/// A hole the map draws between two systems, and the state it is in.
#[derive(Debug, Clone, Copy)]
struct Hole {
    a: i64,
    b: i64,
    mass: Option<MassStatus>,
    time: Option<TimeStatus>,
    size: Option<WormholeSize>,
    /// One of EVE Scout's rather than the map's own: it has its own switch.
    public: bool,
}

impl Hole {
    /// Whether a route may take it: not further gone than the settings allow, and not
    /// smaller. What nobody has said about it does not rule it out.
    fn taken(&self, routing: &Routing) -> bool {
        let time = |t: TimeStatus| match t {
            TimeStatus::Stable => 0,
            TimeStatus::Eol => 1,
            TimeStatus::Critical => 2,
            TimeStatus::Expired => 3,
        };
        let mass = |m: MassStatus| match m {
            MassStatus::Stable => 0,
            MassStatus::Reduced => 1,
            MassStatus::Critical => 2,
        };
        let size = |s: WormholeSize| match s {
            WormholeSize::Small => 0,
            WormholeSize::Medium => 1,
            WormholeSize::Large => 2,
            WormholeSize::Xl => 3,
        };
        (self.public || routing.holes)
            && self
                .time
                .is_none_or(|t| time(t) <= time(routing.worst_time))
            && self
                .mass
                .is_none_or(|m| mass(m) <= mass(routing.worst_mass))
            && self.size.is_none_or(|s| size(s) >= size(routing.min_size))
    }
}

/// What one more jump costs a search, into a system of this security: one, or by the
/// preference more for the kind of space it would rather stay out of. As the website
/// counts it.
fn cost(routing: &Routing, security: Option<f64>) -> f64 {
    let penalty = (0.15 * f64::from(routing.penalty)).exp();
    let security = security.unwrap_or(0.0);
    match routing.preference {
        RoutePreference::Shorter => 1.0,
        _ if security <= 0.0 => 2.0 * penalty,
        RoutePreference::Safer if security < 0.45 => penalty,
        RoutePreference::LessSecure if security >= 0.45 => penalty,
        RoutePreference::Safer | RoutePreference::LessSecure => 0.9,
    }
}

/// A map's systems by solar system id, its homes, its holes, and how its user wants routes
/// chosen.
#[derive(Debug, Default)]
pub(crate) struct Chain {
    names: HashMap<i64, String>,
    /// Every system drawn, once, as a search lists it; the alias beside it.
    placed: Vec<(Option<String>, SystemHit)>,
    homes: Vec<i64>,
    holes: Vec<Hole>,
    routing: Routing,
    /// Security by system, for a preference that weighs it.
    atlas: Option<Arc<Atlas>>,
}

impl Chain {
    /// Add what one tab draws.
    pub(crate) fn add(&mut self, snapshot: &MapSnapshot) {
        let placed: HashMap<i64, i64> = snapshot
            .systems
            .iter()
            .map(|s| (s.id, s.solar_system_id))
            .collect();
        for system in &snapshot.systems {
            let alias = system.alias.as_deref().filter(|a| !a.trim().is_empty());
            let name =
                alias.map_or_else(|| system.name.clone(), |a| format!("{a} ({})", system.name));
            // A system two tabs draw is listed once, under the first name it was given.
            if !self.names.contains_key(&system.solar_system_id) {
                self.placed.push((
                    alias.map(str::to_string),
                    SystemHit {
                        id: system.solar_system_id,
                        name: system.name.clone(),
                        security: system.security_status,
                        wormhole_class_id: system.wormhole_class_id,
                        region: system.region.clone(),
                        sovereignty: None,
                    },
                ));
            }
            self.names.entry(system.solar_system_id).or_insert(name);
            if system.is_home && !self.homes.contains(&system.solar_system_id) {
                self.homes.push(system.solar_system_id);
            }
        }
        for connection in &snapshot.connections {
            if connection.kind != ConnectionKind::Wormhole {
                continue;
            }
            // An end nobody has flown yet is a ghost, and leads nowhere known.
            if let (Some(&a), Some(&b)) = (
                placed.get(&connection.from_system),
                placed.get(&connection.to_system),
            ) {
                self.holes.push(Hole {
                    a,
                    b,
                    mass: connection.mass_status,
                    time: connection.time_status,
                    size: connection.size,
                    public: false,
                });
            }
        }
    }

    /// Add EVE Scout's public holes, and what the systems they join are called.
    fn add_scouted(&mut self, holes: &[ScoutedHole], systems: &[SystemHit]) {
        for hole in holes {
            self.holes.push(Hole {
                a: hole.hub_solar_system_id,
                b: hole.solar_system_id,
                mass: Some(hole.mass_status),
                time: Some(hole.time_status),
                size: hole.size(),
                public: true,
            });
        }
        for system in systems {
            self.names
                .entry(system.id)
                .or_insert_with(|| system.name.clone());
        }
    }

    fn name(&self, solar_system_id: i64) -> String {
        self.names
            .get(&solar_system_id)
            .cloned()
            .unwrap_or_else(|| format!("system {solar_system_id}"))
    }

    /// The shortest way from `from` to the nearest home over gates and holes, read for the
    /// autopilot: the system where it first leaves the gates.
    pub(crate) fn way_home(&self, from: i64, gates: &HashMap<i64, Vec<i64>>) -> WayHome {
        if self.homes.is_empty() {
            return WayHome::Stay("The map has no home system set.".into());
        }
        match self.way(from, &self.homes, gates) {
            Way::Fly(entrance) => WayHome::Fly(entrance),
            Way::Arrived => WayHome::Stay("You are home.".into()),
            Way::Unreachable => WayHome::Stay("No way home on the map from here.".into()),
            Way::HoleHere(next, _) => WayHome::Stay(format!(
                "The hole to {next} is here: nothing for the autopilot to fly."
            )),
        }
    }

    /// The systems the map draws that are called like `query`, by alias or by name, those
    /// that start with it first, each with the way there from `from`. A system found by
    /// name only is listed when the way goes through a hole: one the gates reach is
    /// what the plain system search is for.
    pub(crate) fn called(
        &self,
        query: &str,
        from: Option<i64>,
        gates: &HashMap<i64, Vec<i64>>,
    ) -> Vec<Mapped> {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Vec::new();
        }
        let mut found: Vec<(bool, Mapped)> = Vec::new();
        for (alias, system) in &self.placed {
            let alias_at = alias.as_ref().and_then(|a| a.to_lowercase().find(&query));
            let name_at = system.name.to_lowercase().find(&query);
            if alias_at.is_none() && name_at.is_none() {
                continue;
            }
            let (way, from_here) = match from.map(|from| self.way(from, &[system.id], gates)) {
                Some(Way::Fly(entrance)) => (Some(entrance), None),
                Some(Way::HoleHere(_, jumps)) => (None, Some(jumps)),
                Some(Way::Arrived | Way::Unreachable) | None => (None, None),
            };
            let through_holes =
                from_here.is_some() || way.as_ref().is_some_and(|way| way.holes > 0);
            if alias_at.is_none() && !through_holes {
                continue;
            }
            let starts = alias_at == Some(0) || name_at == Some(0);
            found.push((
                !starts,
                Mapped {
                    alias: alias.clone(),
                    system: system.clone(),
                    way,
                    from_here,
                },
            ));
        }
        found.sort_by_key(|(inside, _)| *inside);
        found.into_iter().map(|(_, mapped)| mapped).collect()
    }

    /// The shortest way from `from` to the nearest of `targets` over gates and holes.
    fn way(&self, from: i64, targets: &[i64], gates: &HashMap<i64, Vec<i64>>) -> Way {
        self.reach(from, &|id| targets.contains(&id), 1, gates)
            .pop()
            .map_or(Way::Unreachable, |(_, way)| way)
    }

    /// The `limit` nearest systems `wanted` holds for, nearest first, each with the
    /// shortest way there from `from` over gates and holes.
    fn reach(
        &self,
        from: i64,
        wanted: &dyn Fn(i64) -> bool,
        limit: usize,
        gates: &HashMap<i64, Vec<i64>>,
    ) -> Vec<(i64, Way)> {
        let (reached, came_from) = self.explore(from, wanted, limit, gates);
        reached
            .into_iter()
            .map(|to| (to, self.read(from, to, &came_from)))
            .collect()
    }

    /// The way from `from` to `to` when it is shorter through holes than by gate, or the
    /// gates do not get there at all.
    pub(crate) fn shortcut(
        &self,
        from: i64,
        to: i64,
        gates: &HashMap<i64, Vec<i64>>,
    ) -> Option<Shortcut> {
        let is = |id: i64| id == to;
        let (reached, came_from) = self.explore(from, &is, 1, gates);
        reached.first()?;
        let path = steps(to, &came_from);
        let holes = path.iter().filter(|(_, _, hole)| *hole).count();
        let gates_only = Chain {
            routing: self.routing.clone(),
            atlas: self.atlas.clone(),
            ..Chain::default()
        };
        let (there, by_gates) = gates_only.explore(from, &is, 1, gates);
        let by_gate = there.first().map(|_| steps_len(to, &by_gates));
        // By the count of jumps when that is what is asked for; under another preference
        // the search has weighed it, and took the holes because they are the better way.
        let counted = self.routing.preference == RoutePreference::Shorter;
        if holes == 0 || (counted && by_gate.is_some_and(|by_gate| by_gate <= path.len())) {
            return None;
        }
        // Where the gates end before each hole; never here, where there is nothing to fly.
        let stops = path
            .iter()
            .filter(|(at, _, hole)| *hole && *at != from && gates.contains_key(at))
            .map(|&(at, _, _)| (at, self.name(at)))
            .collect();
        let mut legs: Vec<Leg> = Vec::new();
        for &(_, at, hole) in &path {
            let placed = self.placed.iter().find(|(_, system)| system.id == at);
            let alias = placed.and_then(|(alias, _)| alias.clone());
            let system = placed.map(|(_, system)| system.clone());
            match legs.last_mut() {
                Some(leg) if !hole && !leg.hole => {
                    leg.jumps += 1;
                    (leg.to, leg.alias, leg.system) = (at, alias, system);
                }
                _ => legs.push(Leg {
                    hole,
                    jumps: 1,
                    to: at,
                    alias,
                    system,
                }),
            }
        }
        Some(Shortcut {
            legs,
            stops,
            jumps: path.len(),
            holes,
            by_gate,
        })
    }

    /// The whole way from `from` to `to` as it is flown, one leg for every jump. `None`
    /// when there is no way.
    pub(crate) fn route(
        &self,
        from: i64,
        to: i64,
        gates: &HashMap<i64, Vec<i64>>,
    ) -> Option<Vec<Leg>> {
        let (reached, came_from) = self.explore(from, &|id| id == to, 1, gates);
        reached.first()?;
        let legs = steps(to, &came_from)
            .into_iter()
            .map(|(_, at, hole)| {
                let placed = self.placed.iter().find(|(_, system)| system.id == at);
                Leg {
                    hole,
                    jumps: 1,
                    to: at,
                    alias: placed.and_then(|(alias, _)| alias.clone()),
                    system: placed.map(|(_, system)| system.clone()),
                }
            })
            .collect();
        Some(legs)
    }

    /// Outward from `from`, cheapest first, until `limit` systems `wanted` holds for are
    /// reached: those, nearest first, and for every system settled where it was come from
    /// and whether by hole. Among ways that cost the same, the one with fewer holes.
    fn explore(
        &self,
        from: i64,
        wanted: &dyn Fn(i64) -> bool,
        limit: usize,
        gates: &HashMap<i64, Vec<i64>>,
    ) -> (Vec<i64>, HashMap<i64, (i64, bool)>) {
        let mut holes: HashMap<i64, Vec<i64>> = HashMap::new();
        for hole in self.holes.iter().filter(|hole| hole.taken(&self.routing)) {
            holes.entry(hole.a).or_default().push(hole.b);
            holes.entry(hole.b).or_default().push(hole.a);
        }
        let security = |id: i64| {
            self.atlas
                .as_ref()
                .and_then(|a| a.security.get(&id).copied())
        };
        let mut came_from: HashMap<i64, (i64, bool)> = HashMap::new();
        let mut best: HashMap<i64, (u64, u32)> = HashMap::from([(from, (0, 0))]);
        let mut queue = BinaryHeap::from([Reverse((0_u64, 0_u32, from))]);
        let mut reached = Vec::new();
        while let Some(Reverse((spent, through, at))) = queue.pop() {
            // Left behind by a cheaper way found since it was queued.
            if best.get(&at).is_some_and(|&known| known < (spent, through)) {
                continue;
            }
            if wanted(at) {
                reached.push(at);
                if reached.len() >= limit {
                    break;
                }
            }
            let by_gate = gates.get(&at).into_iter().flatten().map(|&to| (to, false));
            let by_hole = holes.get(&at).into_iter().flatten().map(|&to| (to, true));
            for (to, hole) in by_gate.chain(by_hole) {
                // A cost is never negative, and such floats sort as their bits do.
                let further = f64::from_bits(spent) + cost(&self.routing, security(to));
                let there = (further.to_bits(), through + u32::from(hole));
                if best.get(&to).is_none_or(|&known| there < known) {
                    best.insert(to, there);
                    came_from.insert(to, (at, hole));
                    queue.push(Reverse((there.0, there.1, to)));
                }
            }
        }
        (reached, came_from)
    }

    /// The way to `home` as the search found it, read for the autopilot.
    fn read(&self, from: i64, home: i64, came_from: &HashMap<i64, (i64, bool)>) -> Way {
        if home == from {
            return Way::Arrived;
        }
        let steps = steps(home, came_from);
        let gates_first = steps.iter().take_while(|(_, _, hole)| !hole).count();
        let holes_after = steps.len() - gates_first;
        if gates_first == 0 {
            let next = steps.first().map_or(home, |&(_, to, _)| to);
            return Way::HoleHere(self.name(next), steps.len());
        }
        let entrance = steps[gates_first - 1].1;
        Way::Fly(Entrance {
            solar_system_id: entrance,
            name: self.name(entrance),
            home: self.name(home),
            gates: gates_first,
            holes: holes_after,
        })
    }
}

/// The steps to `to` as flown, each from, to and whether by hole: back from there to the
/// start, then forward.
fn steps(to: i64, came_from: &HashMap<i64, (i64, bool)>) -> Vec<(i64, i64, bool)> {
    let mut steps = Vec::new();
    let mut at = to;
    while let Some(&(before, hole)) = came_from.get(&at) {
        steps.push((before, at, hole));
        at = before;
    }
    steps.reverse();
    steps
}

fn steps_len(to: i64, came_from: &HashMap<i64, (i64, bool)>) -> usize {
    steps(to, came_from).len()
}

/// The ways the destination search asks for, worked out for one opening of it: the map is
/// read once, every tab of it, since home or an alias may be drawn on another tab than the
/// pilot is on. Everything here blocks, so it is asked off the main thread.
pub(crate) struct Ways {
    client: Client,
    snapshot: Option<Arc<MapSnapshot>>,
    /// Where the chat logs last put each pilot, by name.
    places: HashMap<String, String>,
    gates: Arc<HashMap<i64, Vec<i64>>>,
    atlas: Arc<Atlas>,
    /// The route settings to go by, when they are known here better than on the server:
    /// they were just changed, and the change may still be on its way there.
    routing: Option<Routing>,
    chain: OnceLock<Chain>,
    /// The solar system each of those places turned out to be.
    located: Mutex<HashMap<String, Option<i64>>>,
}

impl Ways {
    pub(crate) fn new(
        client: Client,
        snapshot: Option<Arc<MapSnapshot>>,
        places: HashMap<String, String>,
        gates: Arc<HashMap<i64, Vec<i64>>>,
        atlas: Arc<Atlas>,
    ) -> Ways {
        Ways {
            client,
            snapshot,
            places,
            gates,
            atlas,
            routing: None,
            chain: OnceLock::new(),
            located: Mutex::default(),
        }
    }

    fn chain(&self, current: &MapSnapshot) -> &Chain {
        self.chain.get_or_init(|| {
            // The route settings are the user's for this map, as the website's routes read
            // them; without them, what the website starts everyone with.
            let routing = self.routing.clone().unwrap_or_else(|| {
                let settings = self.client.user_settings(current.map.id);
                settings.map_or_default(|settings| settings.routing)
            });
            let scouted = routing.eve_scout;
            let mut chain = Chain {
                routing,
                atlas: Some(Arc::clone(&self.atlas)),
                ..Chain::default()
            };
            chain.add(current);
            for tab in &current.tabs {
                if tab.id == current.map.id {
                    continue;
                }
                // A tab that cannot be read is a part of the map left out, not a reason to
                // give up.
                if let Ok(other) = self.client.snapshot(tab.id) {
                    chain.add(&other);
                }
            }
            // A feed that cannot be read is a few holes fewer, not a reason to give up.
            if scouted && let Ok(holes) = self.client.eve_scout() {
                let ends = holes
                    .iter()
                    .flat_map(|h| [h.hub_solar_system_id, h.solar_system_id]);
                let mut ids: Vec<i64> = ends.collect();
                ids.sort_unstable();
                ids.dedup();
                let systems = self.client.resolve_systems(&ids).unwrap_or_default();
                chain.add_scouted(&holes, &systems);
            }
            chain
        })
    }

    /// The same ways under other route settings: the map is read again and gone by them.
    pub(crate) fn under(&self, routing: Routing) -> Ways {
        Ways {
            client: self.client.clone(),
            snapshot: self.snapshot.clone(),
            places: self.places.clone(),
            gates: Arc::clone(&self.gates),
            atlas: Arc::clone(&self.atlas),
            routing: Some(routing),
            chain: OnceLock::new(),
            located: Mutex::default(),
        }
    }

    /// The route settings these ways go by. Reads the map, as the ways do.
    pub(crate) fn routing(&self) -> Routing {
        match &self.snapshot {
            Some(current) => self.chain(current).routing.clone(),
            None => self.routing.clone().unwrap_or_default(),
        }
    }

    /// The solar system the system called `here` is, asked once.
    fn locate(&self, current: &MapSnapshot, here: &str) -> Option<i64> {
        let mut located = self
            .located
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *located.entry(here.to_string()).or_insert_with(|| {
            current
                .system_named(here)
                .map(|s| s.solar_system_id)
                .or_else(|| {
                    self.client
                        .find_system(here)
                        .ok()
                        .flatten()
                        .map(|hit| hit.id)
                })
        })
    }

    /// The way home for `pilot`, from where the chat logs last put them.
    pub(crate) fn home(&self, pilot: Option<&str>) -> WayHome {
        let (Some(here), Some(current)) = (pilot.and_then(|p| self.places.get(p)), &self.snapshot)
        else {
            return WayHome::Stay(match self.snapshot {
                Some(_) => "No idea where you are yet.".into(),
                None => "The map has not been read yet.".into(),
            });
        };
        match self.locate(current, here) {
            Some(from) => self.chain(current).way_home(from, &self.gates),
            None => WayHome::Stay(format!("No idea where {here} is.")),
        }
    }

    /// The systems the map calls like `query`, with the way there for `pilot`.
    pub(crate) fn called(&self, query: &str, pilot: Option<&str>) -> Vec<Mapped> {
        let Some(current) = &self.snapshot else {
            return Vec::new();
        };
        let from = pilot
            .and_then(|p| self.places.get(p))
            .and_then(|here| self.locate(current, here));
        self.chain(current).called(query, from, &self.gates)
    }

    /// The shortcuts through the map there are for `pilot` to each of `systems`.
    pub(crate) fn shortcuts(&self, systems: &[i64], pilot: Option<&str>) -> HashMap<i64, Shortcut> {
        let Some(current) = &self.snapshot else {
            return HashMap::new();
        };
        let Some(from) = pilot
            .and_then(|p| self.places.get(p))
            .and_then(|here| self.locate(current, here))
        else {
            return HashMap::new();
        };
        let chain = self.chain(current);
        let mut shortcuts: HashMap<i64, Shortcut> = systems
            .iter()
            .filter_map(|&to| Some((to, chain.shortcut(from, to, &self.gates)?)))
            .collect();
        // What each stop on the way is, and who holds it: the map only knows its own.
        let mut ids: Vec<i64> = shortcuts
            .values()
            .flat_map(|shortcut| shortcut.legs.iter().map(|leg| leg.to))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        let known = self.client.resolve_systems(&ids).unwrap_or_default();
        for leg in shortcuts.values_mut().flat_map(|s| s.legs.iter_mut()) {
            if let Some(system) = known.iter().find(|system| system.id == leg.to) {
                leg.system = Some(system.clone());
            }
        }
        shortcuts
    }

    /// The whole way for `pilot` to the system `to`, every jump of it, each with what the
    /// system it lands in is. `None` when there is no way or nobody knows where they are.
    pub(crate) fn route(&self, to: i64, pilot: Option<&str>) -> Option<Vec<Leg>> {
        let current = self.snapshot.as_ref()?;
        let from = pilot
            .and_then(|p| self.places.get(p))
            .and_then(|here| self.locate(current, here))?;
        let mut legs = self.chain(current).route(from, to, &self.gates)?;
        let ids: Vec<i64> = legs.iter().map(|leg| leg.to).collect();
        // The server names so many at once.
        for some in ids.chunks(200) {
            let known = self.client.resolve_systems(some).unwrap_or_default();
            for leg in &mut legs {
                if let Some(system) = known.iter().find(|system| system.id == leg.to) {
                    leg.system = Some(system.clone());
                }
            }
        }
        Some(legs)
    }

    /// The `limit` nearest of what `query` asks for, from where `pilot` is. Nothing when
    /// it asks for none of what there is, or nobody knows where the pilot is.
    pub(crate) fn nearest(&self, query: &str, pilot: Option<&str>, limit: usize) -> Vec<Near> {
        let Some(current) = &self.snapshot else {
            return Vec::new();
        };
        let Some(wanted) = self.atlas.wanted(query, &self.gates) else {
            return Vec::new();
        };
        let Some(from) = pilot
            .and_then(|p| self.places.get(p))
            .and_then(|here| self.locate(current, here))
        else {
            return Vec::new();
        };
        let has = |id: i64| wanted.systems.contains_key(&id);
        let reached = self.chain(current).reach(from, &has, limit, &self.gates);
        let ids: Vec<i64> = reached.iter().map(|(id, _)| *id).collect();
        let systems = self.client.resolve_systems(&ids).unwrap_or_default();
        reached
            .into_iter()
            .filter_map(|(id, way)| {
                let system = systems.iter().find(|s| s.id == id)?.clone();
                let (way, from_here) = match way {
                    Way::Fly(entrance) => (Some(entrance), None),
                    Way::HoleHere(_, jumps) => (None, Some(jumps)),
                    Way::Arrived | Way::Unreachable => (None, None),
                };
                let stations = wanted.systems.get(&id).map_or(&[][..], Vec::as_slice);
                Some(Near {
                    label: wanted.label.clone(),
                    leads: wanted.leads,
                    system,
                    station: stations.first().cloned(),
                    more: stations.len().saturating_sub(1),
                    way,
                    from_here,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const JITA: i64 = 1;
    const PERIMETER: i64 = 2;
    const URLEN: i64 = 3;
    const HOLE: i64 = 10;
    const HOME: i64 = 11;

    fn gates() -> HashMap<i64, Vec<i64>> {
        HashMap::from([
            (JITA, vec![PERIMETER]),
            (PERIMETER, vec![JITA, URLEN]),
            (URLEN, vec![PERIMETER]),
        ])
    }

    fn chain(homes: &[i64], links: &[(i64, i64)]) -> Chain {
        Chain {
            names: HashMap::from([
                (JITA, "Jita".into()),
                (PERIMETER, "Perimeter".into()),
                (URLEN, "Urlen".into()),
                (HOLE, "J100001".into()),
                (HOME, "Home".into()),
            ]),
            placed: Vec::new(),
            homes: homes.to_vec(),
            holes: links
                .iter()
                .map(|&(a, b)| Hole {
                    a,
                    b,
                    mass: None,
                    time: None,
                    size: None,
                    public: false,
                })
                .collect(),
            routing: Routing::default(),
            atlas: None,
        }
    }

    #[test]
    fn the_destination_is_where_the_gates_end() {
        let chain = chain(&[HOME], &[(URLEN, HOLE), (HOLE, HOME)]);
        assert_eq!(
            chain.way_home(JITA, &gates()),
            WayHome::Fly(Entrance {
                solar_system_id: URLEN,
                name: "Urlen".into(),
                home: "Home".into(),
                gates: 2,
                holes: 2,
            })
        );
    }

    #[test]
    fn the_nearest_entrance_wins() {
        // A hole right next door beats the one two jumps out.
        let chain = chain(&[HOME], &[(URLEN, HOLE), (HOLE, HOME), (PERIMETER, HOME)]);
        let WayHome::Fly(entrance) = chain.way_home(JITA, &gates()) else {
            panic!("there is a way home");
        };
        assert_eq!(entrance.solar_system_id, PERIMETER);
        assert_eq!((entrance.gates, entrance.holes), (1, 1));
    }

    #[test]
    fn a_home_the_gates_reach_is_the_destination_itself() {
        let chain = chain(&[URLEN], &[]);
        let WayHome::Fly(entrance) = chain.way_home(JITA, &gates()) else {
            panic!("there is a way home");
        };
        assert_eq!(entrance.solar_system_id, URLEN);
        assert_eq!((entrance.gates, entrance.holes), (2, 0));
    }

    #[test]
    fn at_the_hole_there_is_nothing_to_fly() {
        let chain = chain(&[HOME], &[(JITA, HOME)]);
        assert_eq!(
            chain.way_home(JITA, &gates()),
            WayHome::Stay("The hole to Home is here: nothing for the autopilot to fly.".into())
        );
    }

    #[test]
    fn says_why_when_there_is_no_way() {
        assert_eq!(
            chain(&[], &[]).way_home(JITA, &gates()),
            WayHome::Stay("The map has no home system set.".into())
        );
        assert_eq!(
            chain(&[HOME], &[]).way_home(JITA, &gates()),
            WayHome::Stay("No way home on the map from here.".into())
        );
        assert_eq!(
            chain(&[JITA], &[]).way_home(JITA, &gates()),
            WayHome::Stay("You are home.".into())
        );
    }

    fn placed(id: i64, name: &str, alias: Option<&str>) -> (Option<String>, SystemHit) {
        (
            alias.map(str::to_string),
            SystemHit {
                id,
                name: name.into(),
                security: -1.0,
                wormhole_class_id: None,
                region: String::new(),
                sovereignty: None,
            },
        )
    }

    #[test]
    fn a_hole_the_settings_rule_out_is_not_taken() {
        let mut chain = chain(&[HOME], &[(URLEN, HOME)]);
        let entrance = |chain: &Chain| matches!(chain.way_home(JITA, &gates()), WayHome::Fly(_));
        assert!(entrance(&chain));
        // Too small for the ship.
        chain.holes[0].size = Some(WormholeSize::Small);
        assert!(entrance(&chain));
        chain.routing.min_size = WormholeSize::Medium;
        assert!(!entrance(&chain));
        chain.holes[0].size = Some(WormholeSize::Large);
        assert!(entrance(&chain));
        // Too far gone, until the settings take it anyway.
        chain.holes[0].time = Some(TimeStatus::Expired);
        assert!(!entrance(&chain));
        chain.routing.worst_time = TimeStatus::Expired;
        assert!(entrance(&chain));
        // And no hole at all with the map's holes switched off.
        chain.routing.holes = false;
        assert!(!entrance(&chain));
        // But one of EVE Scout's still, which has its own switch.
        chain.holes[0].public = true;
        assert!(entrance(&chain));
    }

    #[test]
    fn a_safer_route_goes_round_low_security() {
        const LOW: i64 = 5;
        const ROUND: i64 = 6;
        // Jita to Urlen: two jumps through Low, or three round by Perimeter.
        let gates = HashMap::from([
            (JITA, vec![PERIMETER, LOW]),
            (LOW, vec![JITA, URLEN]),
            (PERIMETER, vec![JITA, ROUND]),
            (ROUND, vec![PERIMETER, URLEN]),
            (URLEN, vec![LOW, ROUND]),
        ]);
        let atlas = Atlas {
            security: HashMap::from([
                (JITA, 0.9),
                (PERIMETER, 0.9),
                (URLEN, 0.9),
                (LOW, 0.3),
                (ROUND, 0.9),
            ]),
            ..Atlas::default()
        };
        let mut chain = chain(&[], &[]);
        chain.atlas = Some(Arc::new(atlas));
        let through = |chain: &Chain| {
            let (_, came_from) = chain.explore(JITA, &|id| id == URLEN, 1, &gates);
            came_from[&URLEN].0
        };
        assert_eq!(through(&chain), LOW);
        chain.routing.preference = RoutePreference::Safer;
        assert_eq!(through(&chain), ROUND);
    }

    #[test]
    fn a_shortcut_is_offered_only_when_the_holes_are_shorter() {
        const FAR: i64 = 4;
        let mut gates = gates();
        gates.insert(URLEN, vec![PERIMETER, FAR]);
        gates.insert(FAR, vec![URLEN]);
        // Jita to Far is three gates; through Perimeter's hole it is as many, so no.
        let even = chain(&[], &[(PERIMETER, HOLE), (HOLE, FAR)]);
        assert_eq!(even.shortcut(JITA, FAR, &gates), None);
        // A hole from Perimeter straight there is two.
        let shorter = chain(&[], &[(PERIMETER, FAR)]);
        assert_eq!(
            shorter.shortcut(JITA, FAR, &gates),
            Some(Shortcut {
                stops: vec![(PERIMETER, "Perimeter".into())],
                jumps: 2,
                holes: 1,
                by_gate: Some(3),
                legs: vec![
                    Leg {
                        hole: false,
                        jumps: 1,
                        to: PERIMETER,
                        alias: None,
                        system: None,
                    },
                    Leg {
                        hole: true,
                        jumps: 1,
                        to: FAR,
                        alias: None,
                        system: None,
                    },
                ],
            })
        );
        // From inside the chain the gates do not get there, and the first hole is here.
        let inside = chain(&[], &[(HOME, HOLE), (HOLE, URLEN)]);
        let out = inside.shortcut(HOME, JITA, &gates).expect("a way out");
        assert_eq!((out.stops.len(), out.jumps, out.by_gate), (0, 4, None));
    }

    #[test]
    fn the_nearest_come_in_order_over_gates_and_holes() {
        let chain = chain(&[], &[(JITA, HOLE), (HOLE, HOME)]);
        let wanted = |id| [JITA, URLEN, HOME].contains(&id);
        let reached = chain.reach(JITA, &wanted, 3, &gates());
        let ids: Vec<i64> = reached.iter().map(|(id, _)| *id).collect();
        // Here, then two jumps either way: the gates are tried before the holes.
        assert_eq!(ids, [JITA, URLEN, HOME]);
        assert!(matches!(reached[0].1, Way::Arrived));
        assert!(matches!(&reached[1].1, Way::Fly(way) if (way.gates, way.holes) == (2, 0)));
        assert!(matches!(reached[2].1, Way::HoleHere(_, 2)));
        assert_eq!(chain.reach(JITA, &wanted, 2, &gates()).len(), 2);
    }

    #[test]
    fn a_system_is_found_by_its_alias_with_the_way_there() {
        let mut chain = chain(&[], &[(URLEN, HOLE), (HOLE, HOME)]);
        chain.placed = vec![
            placed(HOLE, "J100001", Some("C3a")),
            placed(HOME, "J200002", Some("Farm")),
            placed(URLEN, "Urlen", None),
        ];
        let found = chain.called("c3", Some(JITA), &gates());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].alias.as_deref(), Some("C3a"));
        let way = found[0].way.as_ref().expect("a way there");
        assert_eq!(way.solar_system_id, URLEN);
        assert_eq!((way.gates, way.holes), (2, 1));
    }

    #[test]
    fn a_name_alone_finds_only_what_lies_down_a_hole() {
        let mut chain = chain(&[], &[(URLEN, HOLE)]);
        chain.placed = vec![placed(HOLE, "J100001", None), placed(URLEN, "Urlen", None)];
        // Down a hole: the plain system search could not fly there.
        assert_eq!(chain.called("j100", Some(JITA), &gates()).len(), 1);
        // On the gates: the plain system search has it.
        assert_eq!(chain.called("url", Some(JITA), &gates()), Vec::new());
        // Nobody to fly: nothing known of the way, so the name alone is not enough.
        assert_eq!(chain.called("j100", None, &gates()), Vec::new());
    }

    #[test]
    fn a_way_that_starts_with_a_hole_is_counted_but_not_flown() {
        let mut chain = chain(&[], &[(JITA, HOLE), (HOLE, HOME)]);
        chain.placed = vec![placed(HOME, "J200002", Some("Farm"))];
        let found = chain.called("farm", Some(JITA), &gates());
        assert_eq!(found[0].way, None);
        assert_eq!(found[0].from_here, Some(2));
    }
}
