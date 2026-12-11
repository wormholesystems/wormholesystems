//! The way from an alert's starting point to its target, chosen the way the map's route
//! planner chooses one.
//!
//! The planner runs in the browser, with each viewer's own settings. An alert has no
//! viewer, so it carries the same settings itself: which holes it still takes, by
//! lifetime, mass and size, and whether it would rather be short, safe or out of sight.
//!
//! One thing stays the alert's own. It counts gate jumps, and a wormhole is free: "is Jita
//! within five jumps of home" is about the gates beyond the exit, however deep the chain
//! runs. The security preference therefore weighs the gate jumps, and the hole settings
//! decide which holes are there to be taken at all.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::proximity::Universe;
use crate::maps::{MassStatus, RoutePreference, TimeStatus, WormholeSize};
use crate::util::security::ccp_round_security;

/// How a proximity alert with a starting point picks its route. The defaults take every
/// hole and the fewest gate jumps, which is what such an alert did before it could choose.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS, utoipa::ToSchema,
)]
#[serde(default)]
#[ts(export)]
pub struct AlertRoute {
    pub preference: RoutePreference,
    /// 0-100, how much the security preference weighs, as in the route planner.
    pub security_penalty: i32,
    /// Worst wormhole lifetime still routed through.
    pub allow_time_status: TimeStatus,
    /// Worst wormhole mass still routed through.
    pub allow_mass_status: MassStatus,
    /// The smallest wormhole still routed through: `small` takes every hole. One nobody
    /// has sized yet is taken whatever this says.
    pub min_size: WormholeSize,
    /// Whether the chain's own holes are route edges. Off routes over stargates alone.
    pub use_wormholes: bool,
    /// Whether EVE Scout's public holes out of Thera and Turnur are route edges.
    pub use_evescout: bool,
}

impl Default for AlertRoute {
    fn default() -> Self {
        AlertRoute {
            preference: RoutePreference::Shorter,
            security_penalty: 50,
            allow_time_status: TimeStatus::Expired,
            allow_mass_status: MassStatus::Critical,
            min_size: WormholeSize::Small,
            use_wormholes: true,
            use_evescout: false,
        }
    }
}

impl AlertRoute {
    /// Whether a route may cross this edge. A hole with no state on record is healthy,
    /// and one nobody has sized is taken: leaving it out would hide most of a fresh chain.
    fn takes(&self, edge: &Edge) -> bool {
        match edge.via {
            // Drawn by hand to stand for a gate or a bridge: nothing about it can go bad.
            Via::Bridge => return true,
            Via::Wormhole if !self.use_wormholes => return false,
            Via::EveScout if !self.use_evescout => return false,
            Via::Wormhole | Via::EveScout => {}
        }
        // Sizes are ordered biggest first, so a hole fits when it is no later than the limit.
        edge.size.is_none_or(|size| size <= self.min_size)
            && edge.time.unwrap_or(TimeStatus::Stable) <= self.allow_time_status
            && edge.mass.unwrap_or(MassStatus::Stable) <= self.allow_mass_status
    }

    /// What one gate jump into a system of this security costs: the planner's own figures.
    fn gate_cost(&self, security: f64) -> f64 {
        if self.preference == RoutePreference::Shorter {
            return 1.0;
        }
        let penalty = (0.15 * f64::from(self.security_penalty)).exp();
        let security = ccp_round_security(security);
        let (low, high) = if self.preference == RoutePreference::Safer {
            (penalty, 0.9)
        } else {
            (0.9, penalty)
        };
        if security <= 0.0 {
            2.0 * penalty
        } else if security < 0.45 {
            low
        } else {
            high
        }
    }
}

/// What kind of edge the chain adds to the stargates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    Wormhole,
    /// A connection drawn as a stargate, to stand for a gate or an Ansiblex.
    Bridge,
    EveScout,
}

/// One edge the stargate graph does not have, with what is known of the hole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edge {
    pub a: i64,
    pub b: i64,
    pub via: Via,
    pub mass: Option<MassStatus>,
    pub time: Option<TimeStatus>,
    pub size: Option<WormholeSize>,
}

impl Edge {
    /// A plain wormhole with nothing known of it.
    pub fn wormhole(a: i64, b: i64) -> Edge {
        Edge {
            a,
            b,
            via: Via::Wormhole,
            mass: None,
            time: None,
            size: None,
        }
    }

    /// What a pilot would want to hear before taking it, worst news first. Empty for a
    /// hole that is healthy and takes a battleship.
    pub fn hazards(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        match self.time {
            Some(TimeStatus::Expired) => out.push("expired, closing any moment"),
            Some(TimeStatus::Critical) => out.push("critical, under an hour left"),
            Some(TimeStatus::Eol) => out.push("end of life"),
            Some(TimeStatus::Stable) | None => {}
        }
        match self.mass {
            Some(MassStatus::Critical) => out.push("mass critical"),
            Some(MassStatus::Reduced) => out.push("mass reduced"),
            Some(MassStatus::Stable) | None => {}
        }
        match self.size {
            Some(WormholeSize::Small) => out.push("frigate hole"),
            Some(WormholeSize::Medium) => out.push("medium hole"),
            Some(WormholeSize::Large | WormholeSize::Xl) | None => {}
        }
        out
    }
}

/// The route found: how many gate jumps, the systems on the way, and the holes crossed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub jumps: i32,
    /// Every system on the way, from the starting point to the target.
    pub systems: Vec<i64>,
    /// The chain edges crossed, in route order and turned the way they are travelled.
    pub crossings: Vec<Edge>,
}

/// The best route from `from` to `target` under `options`, if it is within `max_jumps`
/// gate jumps.
///
/// Best by the preference, as the planner has it: with one for security, a safe route
/// that is too long is no route, even where a shorter and worse one would be in range.
///
/// `avoid` is the map's ignore list, never stepped into on the way. The two ends are
/// exempt: a search that starts or ends in one is asking about it on purpose.
pub fn find(
    universe: &Universe,
    from: i64,
    target: i64,
    edges: &[Edge],
    avoid: &[i64],
    options: &AlertRoute,
    max_jumps: i32,
) -> Option<Route> {
    if max_jumps < 0 {
        return None;
    }
    let mut chain: HashMap<i64, Vec<(i64, usize)>> = HashMap::new();
    for (index, edge) in edges.iter().enumerate() {
        if edge.a == edge.b || !options.takes(edge) {
            continue;
        }
        chain.entry(edge.a).or_default().push((edge.b, index));
        chain.entry(edge.b).or_default().push((edge.a, index));
    }
    let blocked: HashSet<i64> = avoid
        .iter()
        .copied()
        .filter(|id| *id != target && *id != from)
        .collect();
    // With nothing but the count to go on, a path past the limit can be dropped as it
    // grows. With a preference the best path has to be found first and measured after.
    let prune = options.preference == RoutePreference::Shorter;

    let mut search = Search::default();
    search.reach(
        from,
        Label {
            cost: 0.0,
            jumps: 0,
            via: None,
        },
    );
    while let Some(Queued { cost, system, .. }) = search.queue.pop() {
        if !search.settled.insert(system) {
            continue;
        }
        if system == target {
            break;
        }
        let jumps = search.best[&system].jumps;
        for (next, index) in chain.get(&system).map_or(&[][..], Vec::as_slice) {
            if blocked.contains(next) {
                continue;
            }
            search.reach(
                *next,
                Label {
                    cost,
                    jumps,
                    via: Some((system, Some(*index))),
                },
            );
        }
        if prune && jumps >= max_jumps {
            continue;
        }
        for next in universe.neighbours(system) {
            if blocked.contains(next) {
                continue;
            }
            search.reach(
                *next,
                Label {
                    cost: cost + options.gate_cost(universe.security(*next)),
                    jumps: jumps + 1,
                    via: Some((system, None)),
                },
            );
        }
    }

    let found = search.best.get(&target)?;
    if !search.settled.contains(&target) || found.jumps > max_jumps {
        return None;
    }
    let mut systems = vec![target];
    let mut crossings = Vec::new();
    let mut at = target;
    while let Some((previous, index)) = search.best[&at].via {
        if let Some(index) = index {
            crossings.push(Edge {
                a: previous,
                b: at,
                ..edges[index]
            });
        }
        systems.push(previous);
        at = previous;
    }
    systems.reverse();
    crossings.reverse();
    Some(Route {
        jumps: found.jumps,
        systems,
        crossings,
    })
}

/// The cheapest known way to a system: what it costs, how many gates, and the step that
/// got there, with the chain edge it crossed if it crossed one.
#[derive(Debug, Clone, Copy)]
struct Label {
    cost: f64,
    jumps: i32,
    via: Option<(i64, Option<usize>)>,
}

#[derive(Default)]
struct Search {
    best: HashMap<i64, Label>,
    settled: HashSet<i64>,
    queue: BinaryHeap<Queued>,
    queued: u64,
}

impl Search {
    /// Take a way to `system` if it is cheaper than the one known.
    fn reach(&mut self, system: i64, label: Label) {
        if self.settled.contains(&system) {
            return;
        }
        if self
            .best
            .get(&system)
            .is_some_and(|known| known.cost <= label.cost)
        {
            return;
        }
        self.best.insert(system, label);
        self.queued += 1;
        self.queue.push(Queued {
            cost: label.cost,
            order: self.queued,
            system,
        });
    }
}

/// A system waiting to be settled. The heap gives the cheapest first, and among equals
/// the one found first, so equal routes come out in the order a breadth-first search
/// would find them.
struct Queued {
    cost: f64,
    order: u64,
    system: i64,
}

impl Ord for Queued {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .cost
            .total_cmp(&self.cost)
            .then_with(|| other.order.cmp(&self.order))
    }
}

impl PartialOrd for Queued {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Queued {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Queued {}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line of five high-security systems: 1 - 2 - 3 - 4 - 5.
    fn line() -> Universe {
        Universe::of(&[(1, 2), (2, 3), (3, 4), (4, 5)], &[])
    }

    fn any() -> AlertRoute {
        AlertRoute::default()
    }

    fn hole(a: i64, b: i64) -> Edge {
        Edge::wormhole(a, b)
    }

    #[test]
    fn counts_gate_jumps_and_stops_at_the_limit() {
        let found = find(&line(), 1, 5, &[], &[], &any(), 4).unwrap();
        assert_eq!(found.jumps, 4);
        assert_eq!(found.systems, vec![1, 2, 3, 4, 5]);
        assert_eq!(found.crossings, []);
        assert!(find(&line(), 1, 5, &[], &[], &any(), 3).is_none());
    }

    #[test]
    fn the_starting_point_is_zero_jumps_from_itself() {
        let found = find(&line(), 3, 3, &[], &[], &any(), 0).unwrap();
        assert_eq!(found.jumps, 0);
        assert_eq!(found.systems, vec![3]);
    }

    /// A wormhole is free wherever it sits on the way, and the route says it was crossed
    /// and in which direction.
    #[test]
    fn a_wormhole_is_free_and_is_reported() {
        let found = find(&line(), 1, 5, &[hole(4, 2)], &[], &any(), 2).unwrap();
        assert_eq!(found.jumps, 2);
        assert_eq!(found.systems, vec![1, 2, 4, 5]);
        assert_eq!(found.crossings, vec![hole(2, 4)]);
    }

    #[test]
    fn an_ignored_system_is_never_stepped_into() {
        assert!(find(&line(), 1, 5, &[], &[3], &any(), 10).is_none());
        assert!(find(&line(), 1, 5, &[hole(1, 3)], &[3], &any(), 10).is_none());
        let found = find(&line(), 1, 5, &[hole(1, 4)], &[3], &any(), 10).unwrap();
        assert_eq!(found.systems, vec![1, 4, 5]);
        // The ends are exempt.
        assert_eq!(find(&line(), 1, 3, &[], &[3], &any(), 10).unwrap().jumps, 2);
        assert_eq!(find(&line(), 3, 1, &[], &[3], &any(), 10).unwrap().jumps, 2);
    }

    /// A hole the alert does not take is not there: the route goes the long way, or
    /// nowhere.
    #[test]
    fn a_hole_past_the_limits_is_not_taken() {
        let eol = Edge {
            time: Some(TimeStatus::Eol),
            ..hole(1, 4)
        };
        let healthy_only = AlertRoute {
            allow_time_status: TimeStatus::Stable,
            ..any()
        };
        assert_eq!(
            find(&line(), 1, 5, &[eol], &[], &any(), 4).unwrap().jumps,
            1
        );
        assert_eq!(
            find(&line(), 1, 5, &[eol], &[], &healthy_only, 4)
                .unwrap()
                .jumps,
            4
        );

        let crit = Edge {
            mass: Some(MassStatus::Critical),
            ..hole(1, 4)
        };
        let not_critical = AlertRoute {
            allow_mass_status: MassStatus::Reduced,
            ..any()
        };
        assert!(find(&line(), 1, 5, &[crit], &[], &not_critical, 3).is_none());
    }

    /// The size limit is the smallest hole still taken. A hole nobody sized passes.
    #[test]
    fn a_hole_too_small_for_the_ship_is_not_taken() {
        let battleships = AlertRoute {
            min_size: WormholeSize::Large,
            ..any()
        };
        let sized = |size| Edge {
            size: Some(size),
            ..hole(1, 4)
        };
        let jumps = |edge| find(&line(), 1, 5, &[edge], &[], &battleships, 4).map(|r| r.jumps);
        assert_eq!(jumps(sized(WormholeSize::Small)), Some(4));
        assert_eq!(jumps(sized(WormholeSize::Medium)), Some(4));
        assert_eq!(jumps(sized(WormholeSize::Large)), Some(1));
        assert_eq!(jumps(sized(WormholeSize::Xl)), Some(1));
        assert_eq!(jumps(hole(1, 4)), Some(1));
    }

    #[test]
    fn the_chain_can_be_switched_off_and_eve_scout_on() {
        let gates_only = AlertRoute {
            use_wormholes: false,
            ..any()
        };
        assert_eq!(
            find(&line(), 1, 5, &[hole(1, 4)], &[], &gates_only, 4)
                .unwrap()
                .jumps,
            4
        );
        let thera = Edge {
            via: Via::EveScout,
            ..hole(1, 4)
        };
        assert_eq!(
            find(&line(), 1, 5, &[thera], &[], &any(), 4).unwrap().jumps,
            4
        );
        let with_scout = AlertRoute {
            use_evescout: true,
            ..any()
        };
        assert_eq!(
            find(&line(), 1, 5, &[thera], &[], &with_scout, 4)
                .unwrap()
                .jumps,
            1
        );
        // A drawn gate is always there.
        let bridge = Edge {
            via: Via::Bridge,
            ..hole(1, 4)
        };
        assert_eq!(
            find(&line(), 1, 5, &[bridge], &[], &gates_only, 4)
                .unwrap()
                .jumps,
            1
        );
    }

    /// Two ways from 1 to 4: through 2 (null security) in two jumps, or round by 5 and 6
    /// (high security) in three.
    fn fork() -> Universe {
        Universe::of(
            &[(1, 2), (2, 4), (1, 5), (5, 6), (6, 4)],
            &[(1, 0.9), (2, -0.3), (4, 0.9), (5, 0.8), (6, 0.7)],
        )
    }

    #[test]
    fn a_safer_route_goes_round_and_is_measured_as_it_goes() {
        let safer = AlertRoute {
            preference: RoutePreference::Safer,
            ..any()
        };
        assert_eq!(
            find(&fork(), 1, 4, &[], &[], &any(), 5).unwrap().systems,
            vec![1, 2, 4]
        );
        let round = find(&fork(), 1, 4, &[], &[], &safer, 5).unwrap();
        assert_eq!(round.systems, vec![1, 5, 6, 4]);
        assert_eq!(round.jumps, 3);
        // The short way is in range, but it is not the way this alert would go.
        assert!(find(&fork(), 1, 4, &[], &[], &safer, 2).is_none());
    }

    #[test]
    fn a_less_secure_route_prefers_low_security() {
        // 1 to 4 through 2 (low) or through 3 (high), two jumps either way.
        let universe = Universe::of(
            &[(1, 3), (3, 4), (1, 2), (2, 4)],
            &[(1, 0.9), (2, 0.3), (3, 0.9), (4, 0.2)],
        );
        let less_secure = AlertRoute {
            preference: RoutePreference::LessSecure,
            ..any()
        };
        assert_eq!(
            find(&universe, 1, 4, &[], &[], &any(), 5).unwrap().systems,
            vec![1, 3, 4]
        );
        assert_eq!(
            find(&universe, 1, 4, &[], &[], &less_secure, 5)
                .unwrap()
                .systems,
            vec![1, 2, 4]
        );
    }

    #[test]
    fn hazards_name_what_is_wrong_with_a_hole() {
        assert_eq!(hole(1, 2).hazards(), Vec::<&str>::new());
        let bad = Edge {
            time: Some(TimeStatus::Eol),
            mass: Some(MassStatus::Reduced),
            size: Some(WormholeSize::Medium),
            ..hole(1, 2)
        };
        assert_eq!(
            bad.hazards(),
            vec!["end of life", "mass reduced", "medium hole"]
        );
        let fine = Edge {
            time: Some(TimeStatus::Stable),
            mass: Some(MassStatus::Stable),
            size: Some(WormholeSize::Large),
            ..hole(1, 2)
        };
        assert_eq!(fine.hazards(), Vec::<&str>::new());
    }

    /// What is stored for an alert made before it could choose reads as the defaults.
    #[test]
    fn an_empty_stored_route_is_the_default() {
        let stored: AlertRoute = serde_json::from_str("{}").unwrap();
        assert_eq!(stored, any());
    }
}
