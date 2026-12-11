//! "Tell me when the chain gets near somewhere."
//!
//! Fires when a system is placed on the map: the chain just changed shape, so anything it
//! was too far from a moment ago might not be now. An alert with a starting point also
//! fires when a wormhole is mapped, since that edge can complete the route from there to
//! the target without anything being placed.
//!
//! Without a starting point, the distance is measured from the system just placed, over
//! gates, as legacy did: once the chain is in range, placing something unrelated elsewhere
//! on it says nothing new. The claim is per placement and the system it holds, so a system
//! added, removed and added again, or a ghost named as something else, is a new occasion
//! worth a message. With a starting point the claim is per route instead: however many
//! placements and connections report the same way to the target, it is said once, and a
//! new way is a new occasion.
//!
//! With a starting point the alert also chooses its route as the planner would
//! ([`super::route`]): which holes it takes, and what kind of space it prefers. The
//! message names what is wrong with each hole on the way, whatever the alert takes.

use sqlx::PgPool;

use super::delivery::{Embed, Field, security_color};
use super::killmail::chain_of;
use super::proximity::Universe;
use super::route::{self, AlertRoute, Edge, Route};
use super::{Alert, Outgoing};
use crate::maps::RoutePreference;
use crate::util::security::ccp_round_security;

/// What just changed on the map, by `map_solar_systems` id.
#[derive(Debug, Clone, Copy)]
pub enum Occasion {
    Placed(i64),
    /// A wormhole now joins these two mapped systems.
    Connected(i64, i64),
}

impl Occasion {
    fn systems(self) -> Vec<i64> {
        match self {
            Occasion::Placed(id) => vec![id],
            Occasion::Connected(a, b) => vec![a, b],
        }
    }
}

/// Evaluate a map's proximity alerts after its shape changed, and claim the ones that fire.
/// `scout` is EVE Scout's public holes, for the alerts that route through them.
pub async fn evaluate(
    pool: &PgPool,
    universe: &Universe,
    alerts: &[Alert],
    map_id: i64,
    occasion: Occasion,
    scout: &[Edge],
    public_url: &str,
) -> Vec<Outgoing> {
    let Some(chain) = chain_of(pool, map_id).await else {
        return Vec::new();
    };
    let changed_ids = occasion.systems();
    // What just changed, so the message can say what happened rather than only what is
    // now reachable.
    let changed = sqlx::query!(
        "select mss.id, mss.solar_system_id, ss.name from map_solar_systems mss
         join solar_systems ss on ss.id = mss.solar_system_id
         where mss.id = any($1)",
        &changed_ids,
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    let changed_names: Vec<&str> = changed.iter().map(|row| row.name.as_str()).collect();
    let with_scout: Vec<Edge> = chain.holes.iter().chain(scout).copied().collect();

    let mut out = Vec::new();
    for alert in alerts {
        let Some(target_id) = alert.target_solar_system_id else {
            continue;
        };
        let (found, key) = match (alert.origin_solar_system_id, occasion) {
            (Some(origin), _) => {
                let edges = if alert.route.use_evescout {
                    &with_scout
                } else {
                    &chain.holes
                };
                let Some(found) = route::find(
                    universe,
                    origin,
                    target_id,
                    edges,
                    &chain.ignored,
                    &alert.route,
                    alert.max_jumps,
                ) else {
                    continue;
                };
                // A fixed starting point measures the same pair on every change; only a
                // change that is part of the route may fire, so an in-range pair does not
                // re-alert for every unrelated system added later.
                let Ok(mapped) = mapped_along(pool, map_id, &found.systems).await else {
                    continue;
                };
                if !mapped.iter().any(|id| changed_ids.contains(id)) {
                    continue;
                }
                (found, route_key(&mapped))
            }
            (None, Occasion::Placed(placed)) => {
                let Some(origin) = changed
                    .iter()
                    .find(|row| row.id == placed)
                    .and_then(|row| row.solar_system_id)
                else {
                    continue;
                };
                // From the placed system alone and over gates only: measured from the
                // whole chain, every later placement would find the same in-range system
                // and fire again under its own key.
                let Some(found) = route::find(
                    universe,
                    origin,
                    target_id,
                    &[],
                    &chain.ignored,
                    &AlertRoute::default(),
                    alert.max_jumps,
                ) else {
                    continue;
                };
                (found, placement_key(placed, origin))
            }
            // Every mapped system is already zero jumps from the chain, so a wormhole
            // between two of them cannot bring the target any closer.
            (None, Occasion::Connected(..)) => continue,
        };
        if !super::claim(pool, alert.id, &key).await {
            continue;
        }
        let Ok(names) = names(pool, &found.systems).await else {
            super::unclaim(pool, alert.id, &key).await;
            continue;
        };
        out.push(Outgoing {
            alert: alert.clone(),
            key,
            embed: build(
                &names,
                &found,
                alert.route.preference,
                &changed_names,
                public_url,
                map_id,
            ),
        });
    }
    out
}

/// The `map_solar_systems` ids of the route's systems that are on the map, in route order.
async fn mapped_along(pool: &PgPool, map_id: i64, route: &[i64]) -> sqlx::Result<Vec<i64>> {
    let rows = sqlx::query!(
        "select id, solar_system_id from map_solar_systems
         where map_id in (select id from maps where coalesce(parent_id, id) = map_root($1)) and solar_system_id = any($2)",
        map_id,
        route,
    )
    .fetch_all(pool)
    .await?;
    Ok(route
        .iter()
        .filter_map(|system| {
            rows.iter()
                .find(|row| row.solar_system_id == Some(*system))
                .map(|row| row.id)
        })
        .collect())
}

/// A route is the mapped systems it runs through: re-placing any of them, or finding a
/// different way, is a new occasion; a second event reporting the same way is not.
fn route_key(mapped: &[i64]) -> String {
    let ids: Vec<String> = mapped.iter().map(i64::to_string).collect();
    format!("route:{}", ids.join("-"))
}

/// A placement is news once per system it holds: a ghost named, cleared and named as
/// something else has landed twice.
pub(super) fn placement_key(map_solar_system_id: i64, solar_system_id: i64) -> String {
    format!("placement:{map_solar_system_id}:{solar_system_id}")
}

/// One system's display data, in route order.
#[derive(Debug)]
pub struct Named {
    pub id: i64,
    pub name: String,
    pub security: f64,
}

async fn names(pool: &PgPool, route: &[i64]) -> sqlx::Result<Vec<Named>> {
    let rows = sqlx::query!(
        "select id, name, security_status from solar_systems where id = any($1)",
        route,
    )
    .fetch_all(pool)
    .await?;
    // Back into route order: the query returns them however the index felt like.
    Ok(route
        .iter()
        .filter_map(|id| {
            rows.iter().find(|r| r.id == *id).map(|r| Named {
                id: r.id,
                name: r.name.clone(),
                security: r.security_status,
            })
        })
        .collect())
}

/// What is wrong with the holes on the way, one line per hole that has something wrong
/// with it. A pilot reads the route and wants to know which of its holes to think twice
/// about, whether or not the alert was told to avoid them.
fn hazards(route: &[Named], found: &Route) -> Vec<String> {
    let name = |id: i64| {
        route
            .iter()
            .find(|system| system.id == id)
            .map_or("?", |system| system.name.as_str())
    };
    found
        .crossings
        .iter()
        .filter_map(|edge| {
            let hazards = edge.hazards();
            (!hazards.is_empty()).then(|| {
                format!(
                    "{} → {}: {}",
                    name(edge.a),
                    name(edge.b),
                    hazards.join(", ")
                )
            })
        })
        .collect()
}

fn build(
    route: &[Named],
    found: &Route,
    preference: RoutePreference,
    changed: &[&str],
    public_url: &str,
    map_id: i64,
) -> Embed {
    let target = route.last();
    let target_name = target.map_or("Somewhere", |s| s.name.as_str());
    let from = route.first().map_or("the chain", |s| s.name.as_str());
    let jumps = found.jumps;
    let away = format!(
        "putting **{target_name}** {jumps} {} away",
        if jumps == 1 { "jump" } else { "jumps" }
    );

    let description = match changed {
        [added] if jumps == 0 => format!("**{added}** is **{target_name}**."),
        [added] => format!("**{added}** was just added, {away}."),
        [a, b] => format!("**{a}** and **{b}** were just connected, {away}."),
        _ => format!("The chain now reaches **{target_name}**."),
    };

    let mut fields = vec![
        Field::inline(
            "Target",
            target.map_or_else(
                || target_name.to_string(),
                |s| format!("{} ({:.1})", s.name, ccp_round_security(s.security)),
            ),
        ),
        Field::inline("Gate jumps", jumps.to_string()),
        Field::inline("From", from),
    ];
    match preference {
        RoutePreference::Shorter => {}
        RoutePreference::Safer => fields.push(Field::inline("Prefers", "Safer space")),
        RoutePreference::LessSecure => {
            fields.push(Field::inline("Prefers", "Less secure space"));
        }
    }
    if route.len() > 1 {
        let names: Vec<&str> = route.iter().map(|s| s.name.as_str()).collect();
        fields.push(Field::full_width("Route", names.join(" → ")));
    }
    let hazards = hazards(route, found);
    if !hazards.is_empty() {
        fields.push(Field::full_width("Hazards", hazards.join("\n")));
    }

    Embed {
        title: format!(
            "{target_name} is {jumps} {} out",
            if jumps == 1 { "jump" } else { "jumps" }
        ),
        url: Some(format!("{public_url}/maps/{map_id}")),
        description: Some(description),
        color: security_color(target.map_or(-1.0, |s| s.security)),
        fields,
        thumbnail: None,
        footer: None,
        timestamp: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alerts::delivery::assert_links_absolute;

    const PUBLIC_URL: &str = "https://map.example.com";

    const SHORTER: RoutePreference = RoutePreference::Shorter;

    fn found(jumps: i32, systems: &[i64]) -> Route {
        Route {
            jumps,
            systems: systems.to_vec(),
            crossings: Vec::new(),
        }
    }

    fn named(id: i64, name: &str, security: f64) -> Named {
        Named {
            id,
            name: name.into(),
            security,
        }
    }

    #[test]
    fn the_message_names_what_changed_and_the_way_there() {
        let route = vec![
            named(1, "J122515", -0.99),
            named(2, "Amarr", 1.0),
            named(3, "Ashab", 1.0),
        ];
        let found = found(2, &[1, 2, 3]);
        let embed = build(&route, &found, SHORTER, &["J122515"], PUBLIC_URL, 7);
        assert_eq!(embed.title, "Ashab is 2 jumps out");
        assert!(embed.description.as_deref().unwrap().contains("J122515"));
        assert!(
            embed
                .fields
                .iter()
                .any(|f| f.value == "J122515 → Amarr → Ashab")
        );
    }

    #[test]
    fn one_jump_reads_as_one_jump() {
        let route = vec![named(1, "Perimeter", 1.0), named(2, "Jita", 0.9)];
        let found = found(1, &[1, 2]);
        let embed = build(&route, &found, SHORTER, &["Perimeter"], PUBLIC_URL, 1);
        assert_eq!(embed.title, "Jita is 1 jump out");
        assert!(
            embed
                .description
                .as_deref()
                .unwrap()
                .contains("1 jump away")
        );
    }

    /// Placing the target itself is worth saying plainly rather than "0 jumps away".
    #[test]
    fn placing_the_target_says_so() {
        let route = vec![named(1, "Jita", 0.9)];
        let found = found(0, &[1]);
        let embed = build(&route, &found, SHORTER, &["Jita"], PUBLIC_URL, 1);
        assert_eq!(embed.description.as_deref(), Some("**Jita** is **Jita**."));
    }

    /// A connection names both ends, since neither of them is new on its own.
    #[test]
    fn a_connection_names_both_ends() {
        let route = vec![
            named(1, "J122515", -0.99),
            named(2, "J100001", -0.99),
            named(3, "Amarr", 1.0),
        ];
        let found = found(1, &[1, 2, 3]);
        let embed = build(
            &route,
            &found,
            SHORTER,
            &["J122515", "J100001"],
            PUBLIC_URL,
            7,
        );
        assert_eq!(
            embed.description.as_deref(),
            Some("**J122515** and **J100001** were just connected, putting **Amarr** 1 jump away.")
        );
    }

    /// Discord refuses the whole message over a relative link, so the way back to the map
    /// carries the address the app is served from.
    #[test]
    fn the_link_back_to_the_map_is_absolute() {
        let route = vec![named(1, "Jita", 0.9)];
        let found = found(0, &[1]);
        let embed = build(&route, &found, SHORTER, &["Jita"], PUBLIC_URL, 7);
        assert_eq!(embed.url.as_deref(), Some("https://map.example.com/maps/7"));
        assert_links_absolute(&embed);
    }

    /// Each hole on the way with something wrong with it gets a line; a healthy one and
    /// the gates say nothing.
    #[test]
    fn the_message_warns_about_the_holes_on_the_way() {
        use crate::maps::{MassStatus, TimeStatus, WormholeSize};
        let route = vec![
            named(1, "J122515", -0.99),
            named(2, "J100001", -0.99),
            named(3, "Amarr", 1.0),
            named(4, "Ashab", 1.0),
        ];
        let found = Route {
            jumps: 1,
            systems: vec![1, 2, 3, 4],
            crossings: vec![
                Edge::wormhole(1, 2),
                Edge {
                    time: Some(TimeStatus::Eol),
                    mass: Some(MassStatus::Critical),
                    size: Some(WormholeSize::Small),
                    ..Edge::wormhole(2, 3)
                },
            ],
        };
        let embed = build(
            &route,
            &found,
            RoutePreference::Safer,
            &["Amarr"],
            PUBLIC_URL,
            7,
        );
        let field = |name: &str| {
            embed
                .fields
                .iter()
                .find(|f| f.name == name)
                .map(|f| f.value.as_str())
        };
        assert_eq!(
            field("Hazards"),
            Some("J100001 → Amarr: end of life, mass critical, frigate hole")
        );
        assert_eq!(field("Prefers"), Some("Safer space"));

        let quiet = build(
            &route,
            &self::found(1, &[1, 2]),
            SHORTER,
            &[],
            PUBLIC_URL,
            7,
        );
        assert!(quiet.fields.iter().all(|f| f.name != "Hazards"));
        assert!(quiet.fields.iter().all(|f| f.name != "Prefers"));
    }

    #[test]
    fn a_route_is_named_by_the_mapped_systems_along_it() {
        assert_eq!(route_key(&[4, 9]), "route:4-9");
        assert_eq!(route_key(&[]), "route:");
    }
}
