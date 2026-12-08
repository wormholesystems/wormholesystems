//! What the destination search can find the nearest of: Jove observatories, a band of
//! security, a station service, or the stations of a corporation or a faction. The tables
//! come with the stargates, once; which of them a few typed letters mean is worked out
//! here, and how far each match is in `home`.

use std::collections::{HashMap, HashSet};

use serde::Deserialize;

/// A station as the routing tables list it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct StationRef {
    pub id: i64,
    pub name: String,
    pub solar_system_id: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct FactionRef {
    pub name: String,
}

/// A named set of stations: a service, or the corporation that owns them.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Group {
    pub name: String,
    #[serde(default)]
    pub faction: Option<FactionRef>,
    #[serde(default)]
    pub stations: Vec<StationRef>,
}

/// The tables a nearest search reads.
#[derive(Debug, Default)]
pub(crate) struct Atlas {
    pub jove: HashSet<i64>,
    pub security: HashMap<i64, f64>,
    pub services: Vec<Group>,
    pub owners: Vec<Group>,
}

/// What was asked for the nearest of.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Wanted {
    /// What the list calls it: "Jove Observatory", "Repair Facilities", "Sisters of EVE".
    pub label: String,
    /// Asked for by what it is, not by whose it is: a word like "repair" or "hs" means
    /// this and little else, where a faction's name is also the start of many systems'.
    pub leads: bool,
    /// The systems that have it, and for stations which ones in each.
    pub systems: HashMap<i64, Vec<StationRef>>,
}

/// Whether `query` is one of `words`, or the start of one once it is three letters long.
fn means(query: &str, words: &[&str]) -> bool {
    words
        .iter()
        .any(|word| *word == query || (query.len() >= 3 && word.starts_with(query)))
}

/// Whether `query` starts `name` or any word of it.
fn starts_a_word(name: &str, query: &str) -> bool {
    let name = name.to_lowercase();
    name.starts_with(query) || name.split_whitespace().any(|word| word.starts_with(query))
}

fn by_system<'a>(stations: impl Iterator<Item = &'a StationRef>) -> HashMap<i64, Vec<StationRef>> {
    let mut systems: HashMap<i64, Vec<StationRef>> = HashMap::new();
    for station in stations {
        systems
            .entry(station.solar_system_id)
            .or_default()
            .push(station.clone());
    }
    systems
}

impl Atlas {
    fn band(
        &self,
        label: &str,
        has: impl Fn(f64) -> bool,
        gates: &HashMap<i64, Vec<i64>>,
    ) -> Wanted {
        // Only systems with a gate: wormhole space has a security too, and is none of these.
        let systems = self
            .security
            .iter()
            .filter(|(id, security)| gates.contains_key(id) && has(**security))
            .map(|(id, _)| (*id, Vec::new()))
            .collect();
        Wanted {
            label: label.to_string(),
            leads: true,
            systems,
        }
    }

    /// What `query` asks for the nearest of, if anything: a feature by its name or its
    /// short form, else a service, else a faction, else a corporation.
    pub(crate) fn wanted(&self, query: &str, gates: &HashMap<i64, Vec<i64>>) -> Option<Wanted> {
        let query = query.trim().to_lowercase();
        let query = query.as_str();
        if query.len() < 2 {
            return None;
        }
        if means(query, &["observatory", "observatories", "jove"]) {
            return Some(Wanted {
                label: "Jove Observatory".to_string(),
                leads: true,
                systems: self.jove.iter().map(|id| (*id, Vec::new())).collect(),
            });
        }
        // As the game rounds it: 0.45 shows as 0.5 and is high, anything above zero is low.
        if means(query, &["hs", "highsec", "high sec", "hisec"]) {
            return Some(self.band("High security", |s| s >= 0.45, gates));
        }
        if means(query, &["ls", "lowsec", "low sec"]) {
            return Some(self.band("Low security", |s| s > 0.0 && s < 0.45, gates));
        }
        if means(query, &["ns", "nullsec", "null sec"]) {
            return Some(self.band("Null security", |s| s <= 0.0, gates));
        }
        if query.len() < 3 {
            return None;
        }
        if let Some(service) = self
            .services
            .iter()
            .find(|service| starts_a_word(&service.name, query))
        {
            return Some(Wanted {
                label: service.name.clone(),
                leads: true,
                systems: by_system(service.stations.iter()),
            });
        }
        let faction = self
            .owners
            .iter()
            .filter_map(|owner| owner.faction.as_ref())
            .find(|faction| faction.name.to_lowercase().starts_with(query));
        if let Some(faction) = faction {
            let theirs = self.owners.iter().filter(|owner| {
                owner
                    .faction
                    .as_ref()
                    .is_some_and(|f| f.name == faction.name)
            });
            return Some(Wanted {
                label: faction.name.clone(),
                leads: false,
                systems: by_system(theirs.flat_map(|owner| owner.stations.iter())),
            });
        }
        // A corporation needs more of its name typed: there are many, and most words in
        // their names are also the start of a system's.
        let owner = self
            .owners
            .iter()
            .filter(|owner| query.len() >= 4 && starts_a_word(&owner.name, query))
            .min_by_key(|owner| {
                (
                    !owner.name.to_lowercase().starts_with(query),
                    owner.name.len(),
                )
            })?;
        Some(Wanted {
            label: owner.name.clone(),
            leads: false,
            systems: by_system(owner.stations.iter()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn station(id: i64, system: i64) -> StationRef {
        StationRef {
            id,
            name: format!("Station {id}"),
            solar_system_id: system,
        }
    }

    fn atlas() -> Atlas {
        Atlas {
            jove: HashSet::from([7]),
            security: HashMap::from([(1, 0.9), (2, 0.46), (3, 0.3), (4, -0.2), (31, -1.0)]),
            services: vec![Group {
                name: "Repair Facilities".into(),
                faction: None,
                stations: vec![station(100, 1), station(101, 1), station(102, 3)],
            }],
            owners: vec![
                Group {
                    name: "Sisters of EVE".into(),
                    faction: Some(FactionRef {
                        name: "Servant Sisters of EVE".into(),
                    }),
                    stations: vec![station(200, 2)],
                },
                Group {
                    name: "Caldari Navy".into(),
                    faction: Some(FactionRef {
                        name: "Caldari State".into(),
                    }),
                    stations: vec![station(300, 1)],
                },
                Group {
                    name: "Caldari Steel".into(),
                    faction: Some(FactionRef {
                        name: "Caldari State".into(),
                    }),
                    stations: vec![station(301, 3)],
                },
            ],
        }
    }

    fn gates() -> HashMap<i64, Vec<i64>> {
        (1..=4).map(|id| (id, Vec::new())).collect()
    }

    #[test]
    fn a_feature_is_asked_for_by_name_or_short_form() {
        let atlas = atlas();
        let wanted = |q| atlas.wanted(q, &gates()).map(|w| w.label);
        assert_eq!(wanted("obs").as_deref(), Some("Jove Observatory"));
        assert_eq!(wanted("hs").as_deref(), Some("High security"));
        assert_eq!(wanted("lowsec").as_deref(), Some("Low security"));
        assert_eq!(wanted("jita"), None);
    }

    #[test]
    fn a_band_of_security_is_rounded_as_the_game_does_and_leaves_wormholes_out() {
        let atlas = atlas();
        let systems = |q| {
            let mut ids: Vec<i64> = atlas
                .wanted(q, &gates())
                .unwrap()
                .systems
                .into_keys()
                .collect();
            ids.sort_unstable();
            ids
        };
        assert_eq!(systems("hs"), [1, 2]);
        assert_eq!(systems("ls"), [3]);
        assert_eq!(systems("ns"), [4]);
    }

    #[test]
    fn a_service_lists_its_stations_by_system() {
        let wanted = atlas().wanted("repair", &gates()).unwrap();
        assert_eq!(wanted.label, "Repair Facilities");
        assert_eq!(wanted.systems[&1].len(), 2);
        assert_eq!(wanted.systems[&3].len(), 1);
    }

    #[test]
    fn a_faction_takes_every_corporation_of_it_and_a_corporation_only_its_own() {
        let atlas = atlas();
        let faction = atlas.wanted("caldari", &gates()).unwrap();
        assert_eq!(faction.label, "Caldari State");
        assert_eq!(faction.systems.len(), 2);
        let corporation = atlas.wanted("caldari navy", &gates()).unwrap();
        assert_eq!(corporation.label, "Caldari Navy");
        assert_eq!(corporation.systems.len(), 1);
        assert_eq!(
            atlas.wanted("sisters", &gates()).unwrap().label,
            "Sisters of EVE"
        );
    }
}
