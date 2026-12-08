//! The route settings as the destination search lists them to be changed: which there are,
//! what each is set to in words, and what one step left or right makes of it. They are the
//! website's own, kept per user per map, so a change here is a change there.

use crate::api::{MassStatus, RoutePreference, Routing, TimeStatus, WormholeSize};

/// One line of the settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Setting {
    Preference,
    Penalty,
    Lifetime,
    Mass,
    Size,
    Chain,
    Scout,
}

const PREFERENCES: [RoutePreference; 3] = [
    RoutePreference::Shorter,
    RoutePreference::Safer,
    RoutePreference::LessSecure,
];
/// From the strictest to anything, as the other two are.
const LIFETIMES: [TimeStatus; 4] = [
    TimeStatus::Stable,
    TimeStatus::Eol,
    TimeStatus::Critical,
    TimeStatus::Expired,
];
const MASSES: [MassStatus; 3] = [
    MassStatus::Stable,
    MassStatus::Reduced,
    MassStatus::Critical,
];
const SIZES: [WormholeSize; 4] = [
    WormholeSize::Small,
    WormholeSize::Medium,
    WormholeSize::Large,
    WormholeSize::Xl,
];

/// The one `step` along from `now` in `all`, stopping at either end.
fn along<T: Copy + PartialEq>(all: &[T], now: T, step: isize) -> T {
    let at = all.iter().position(|one| *one == now).unwrap_or(0);
    let to = at.saturating_add_signed(step).min(all.len() - 1);
    all[to]
}

impl Setting {
    /// The lines there are for `routing`: how hard to lean only where there is a leaning.
    pub(crate) fn listed(routing: &Routing) -> Vec<Setting> {
        let mut all = vec![Setting::Preference];
        if routing.preference != RoutePreference::Shorter {
            all.push(Setting::Penalty);
        }
        all.extend([
            Setting::Lifetime,
            Setting::Mass,
            Setting::Size,
            Setting::Chain,
            Setting::Scout,
        ]);
        all
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Setting::Preference => "Route preference",
            Setting::Penalty => "Security penalty",
            Setting::Lifetime => "Wormhole lifetime",
            Setting::Mass => "Wormhole mass",
            Setting::Size => "Wormhole size",
            Setting::Chain => "Use chain connections",
            Setting::Scout => "Use EVE Scout",
        }
    }

    /// What it is set to, and in a quieter voice what that means.
    pub(crate) fn value(self, routing: &Routing) -> (String, &'static str) {
        let on = |on: bool| if on { "On" } else { "Off" }.to_string();
        match self {
            Setting::Preference => match routing.preference {
                RoutePreference::Shorter => ("Shortest".into(), "fewest jumps"),
                RoutePreference::Safer => ("Safer".into(), "prefers high security"),
                RoutePreference::LessSecure => ("Less secure".into(), "prefers low and null"),
            },
            Setting::Penalty => (format!("{}%", routing.penalty), ""),
            Setting::Lifetime => match routing.worst_time {
                TimeStatus::Stable => ("Healthy only".into(), "no end of life"),
                TimeStatus::Eol => ("Not critical".into(), "avoids the last hour"),
                TimeStatus::Critical => ("Not expired".into(), "also about to collapse"),
                TimeStatus::Expired => ("Anything".into(), "also closing any moment"),
            },
            Setting::Mass => match routing.worst_mass {
                MassStatus::Stable => ("Fresh only".into(), "no reduced holes"),
                MassStatus::Reduced => ("Not critical".into(), "avoids the last 10%"),
                MassStatus::Critical => ("Anything".into(), "also nearly collapsed"),
            },
            Setting::Size => match routing.min_size {
                WormholeSize::Small => ("Any size".into(), "frigate"),
                WormholeSize::Medium => ("Medium and up".into(), "cruiser"),
                WormholeSize::Large => ("Large and up".into(), "battleship"),
                WormholeSize::Xl => ("Very large only".into(), "capital"),
            },
            Setting::Chain => (on(routing.holes), "this map's own holes"),
            Setting::Scout => (on(routing.eve_scout), "Thera and Turnur"),
        }
    }

    /// Move it one `step` left or right. What to tell the server, or `None` when it is at
    /// its end already.
    pub(crate) fn nudge(self, routing: &mut Routing, step: isize) -> Option<serde_json::Value> {
        let before = routing.clone();
        match self {
            Setting::Preference => {
                routing.preference = along(&PREFERENCES, routing.preference, step);
            }
            Setting::Penalty => {
                let moved = routing.penalty + if step < 0 { -5 } else { 5 };
                routing.penalty = moved.clamp(0, 100);
            }
            Setting::Lifetime => routing.worst_time = along(&LIFETIMES, routing.worst_time, step),
            Setting::Mass => routing.worst_mass = along(&MASSES, routing.worst_mass, step),
            Setting::Size => routing.min_size = along(&SIZES, routing.min_size, step),
            // A switch has no ends: either arrow turns it over.
            Setting::Chain => routing.holes = !routing.holes,
            Setting::Scout => routing.eve_scout = !routing.eve_scout,
        }
        if *routing == before {
            return None;
        }
        Some(match self {
            Setting::Preference => serde_json::json!({ "route_preference": routing.preference }),
            Setting::Penalty => serde_json::json!({ "security_penalty": routing.penalty }),
            Setting::Lifetime => {
                serde_json::json!({ "route_allow_time_status": routing.worst_time })
            }
            Setting::Mass => serde_json::json!({ "route_allow_mass_status": routing.worst_mass }),
            Setting::Size => serde_json::json!({ "route_min_size": routing.min_size }),
            Setting::Chain => serde_json::json!({ "route_use_wormholes": routing.holes }),
            Setting::Scout => serde_json::json!({ "route_use_evescout": routing.eve_scout }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_penalty_is_listed_only_with_a_leaning() {
        let mut routing = Routing::default();
        assert!(!Setting::listed(&routing).contains(&Setting::Penalty));
        routing.preference = RoutePreference::Safer;
        assert!(Setting::listed(&routing).contains(&Setting::Penalty));
    }

    #[test]
    fn a_step_changes_one_setting_and_says_so_until_it_is_at_its_end() {
        let mut routing = Routing::default();
        let told = Setting::Size.nudge(&mut routing, 1);
        assert_eq!(routing.min_size, WormholeSize::Medium);
        assert_eq!(
            told,
            Some(serde_json::json!({ "route_min_size": "medium" }))
        );
        assert!(Setting::Size.nudge(&mut routing, -1).is_some());
        assert_eq!(Setting::Size.nudge(&mut routing, -1), None);
        let told = Setting::Preference.nudge(&mut routing, 2);
        assert_eq!(
            told,
            Some(serde_json::json!({ "route_preference": "less_secure" }))
        );
        assert!(Setting::Scout.nudge(&mut routing, -1).is_some());
        assert!(routing.eve_scout);
    }
}
