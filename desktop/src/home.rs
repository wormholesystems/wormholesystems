//! The way home, for the autopilot. The game only flies gates, so "home" cannot be the
//! home system itself when that lies down a chain of holes: the destination is the system
//! where the chain is entered, the last one the gates reach on the shortest way there.
//! From there the map shows which hole to take.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::api::{Client, ConnectionKind, MapSnapshot, MassStatus, TimeStatus};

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

/// A map's systems by solar system id, its homes, and its holes that can still be taken.
#[derive(Debug, Default)]
pub(crate) struct Chain {
    names: HashMap<i64, String>,
    homes: Vec<i64>,
    holes: Vec<(i64, i64)>,
}

impl Chain {
    /// Add what one tab draws. A hole at the end of its life or its mass is left out, as
    /// the website's routes leave it out by default.
    pub(crate) fn add(&mut self, snapshot: &MapSnapshot) {
        let placed: HashMap<i64, i64> = snapshot
            .systems
            .iter()
            .map(|s| (s.id, s.solar_system_id))
            .collect();
        for system in &snapshot.systems {
            let name = system
                .alias
                .as_deref()
                .filter(|a| !a.trim().is_empty())
                .map_or_else(|| system.name.clone(), |a| format!("{a} ({})", system.name));
            self.names.insert(system.solar_system_id, name);
            if system.is_home && !self.homes.contains(&system.solar_system_id) {
                self.homes.push(system.solar_system_id);
            }
        }
        for connection in &snapshot.connections {
            let spent = connection.time_status == Some(TimeStatus::Expired)
                || connection.mass_status == Some(MassStatus::Critical);
            if connection.kind != ConnectionKind::Wormhole || spent {
                continue;
            }
            // An end nobody has flown yet is a ghost, and leads nowhere known.
            if let (Some(&a), Some(&b)) = (
                placed.get(&connection.from_system),
                placed.get(&connection.to_system),
            ) {
                self.holes.push((a, b));
            }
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
        if self.homes.contains(&from) {
            return WayHome::Stay("You are home.".into());
        }
        let mut holes: HashMap<i64, Vec<i64>> = HashMap::new();
        for &(a, b) in &self.holes {
            holes.entry(a).or_default().push(b);
            holes.entry(b).or_default().push(a);
        }
        // Breadth first, gates before holes at each system, so among routes of one length
        // the one that stays on gates longest is found.
        let mut came_from: HashMap<i64, (i64, bool)> = HashMap::new();
        let mut seen: HashSet<i64> = HashSet::from([from]);
        let mut queue = VecDeque::from([from]);
        let mut reached = None;
        while let Some(at) = queue.pop_front() {
            if self.homes.contains(&at) {
                reached = Some(at);
                break;
            }
            let by_gate = gates.get(&at).into_iter().flatten().map(|&to| (to, false));
            let by_hole = holes.get(&at).into_iter().flatten().map(|&to| (to, true));
            for (to, hole) in by_gate.chain(by_hole) {
                if seen.insert(to) {
                    came_from.insert(to, (at, hole));
                    queue.push_back(to);
                }
            }
        }
        let Some(home) = reached else {
            return WayHome::Stay("No way home on the map from here.".into());
        };
        // Back from home to here, then forward: the steps as flown.
        let mut steps = Vec::new();
        let mut at = home;
        while let Some(&(before, hole)) = came_from.get(&at) {
            steps.push((before, at, hole));
            at = before;
        }
        steps.reverse();
        let gates_first = steps.iter().take_while(|(_, _, hole)| !hole).count();
        let holes_after = steps.len() - gates_first;
        if gates_first == 0 {
            let next = steps.first().map_or(home, |&(_, to, _)| to);
            return WayHome::Stay(format!(
                "The hole to {} is here: nothing for the autopilot to fly.",
                self.name(next)
            ));
        }
        let entrance = steps[gates_first - 1].1;
        WayHome::Fly(Entrance {
            solar_system_id: entrance,
            name: self.name(entrance),
            home: self.name(home),
            gates: gates_first,
            holes: holes_after,
        })
    }
}

/// Work out the way home for a pilot in the system called `here`: read every tab of the
/// map, since home may be drawn on another one than the pilot is on. Blocking.
pub(crate) fn find(
    client: &Client,
    current: &MapSnapshot,
    here: &str,
    gates: &HashMap<i64, Vec<i64>>,
) -> WayHome {
    let mut chain = Chain::default();
    chain.add(current);
    for tab in &current.tabs {
        if tab.id == current.map.id {
            continue;
        }
        // A tab that cannot be read is a part of the map left out, not a reason to give up.
        if let Ok(other) = client.snapshot(tab.id) {
            chain.add(&other);
        }
    }
    let from = current
        .system_named(here)
        .map(|s| s.solar_system_id)
        .or_else(|| client.find_system(here).ok().flatten().map(|hit| hit.id));
    match from {
        Some(from) => chain.way_home(from, gates),
        None => WayHome::Stay(format!("No idea where {here} is.")),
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
            homes: homes.to_vec(),
            holes: links.to_vec(),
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
}
