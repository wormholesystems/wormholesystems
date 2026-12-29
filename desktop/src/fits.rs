//! What was fitted to the ships on a zKillboard page, to look through before opening one.
//! Our own mirror lists the kills with everything that was on board, and zKillboard does when
//! the mirror cannot. EVE names the types.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;

use anyhow::{Context as _, Result};
use chrono::NaiveDate;
use serde::Deserialize;

/// The hold, which is no slot but goes into a fitting that is copied.
const CARGO: i64 = 5;
/// How many kills are looked through: the newest, which is what zKillboard lists first.
const KILLS: usize = 40;
/// EVE names no more ids than this in one go.
const NAMED_AT_ONCE: usize = 1000;

/// What answers as zKillboard's API does, only at once: the zkill-mirror project.
const MIRROR: &str = "https://api.killmail.space/api/";
const ZKILLBOARD: &str = "https://zkillboard.com/api/";
/// How long the mirror gets before zKillboard is asked.
const MIRROR_PATIENCE: Duration = Duration::from_secs(4);

/// How often zKillboard is asked. What it has no answer kept for waits in a queue there,
/// which can take half a minute. It goes on when nobody waits any more and keeps what it
/// found, so asking again gets it at once. Not sooner, which would queue it twice.
const TRIES: usize = 2;
/// How long each of them waits.
const PATIENCE: Duration = Duration::from_secs(40);

/// Where on a ship something sat, in the order a fitting is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Slot {
    High,
    Mid,
    Low,
    Rig,
    Subsystem,
    Drones,
    /// What the modules were loaded with.
    Charges,
}

impl Slot {
    /// The slot an item's flag puts it in. None for the hold and what else is not fitted.
    fn of(flag: i64) -> Option<Slot> {
        match flag {
            11..=18 => Some(Slot::Low),
            19..=26 => Some(Slot::Mid),
            27..=34 => Some(Slot::High),
            92..=99 => Some(Slot::Rig),
            125..=132 => Some(Slot::Subsystem),
            87 | 158 => Some(Slot::Drones),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Slot::High => "High",
            Slot::Mid => "Mid",
            Slot::Low => "Low",
            Slot::Rig => "Rigs",
            Slot::Subsystem => "Subsystems",
            Slot::Drones => "Drones",
            Slot::Charges => "Charges",
        }
    }
}

/// One kind of thing that was fitted, and how many of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Module {
    pub type_id: i64,
    pub name: String,
    pub count: i64,
}

impl Module {
    pub(crate) fn picture(&self) -> String {
        type_picture(self.type_id)
    }
}

/// A ship as it was lost.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Fit {
    pub kill_id: i64,
    pub ship_type_id: i64,
    pub ship: String,
    pub system: String,
    /// The day it was lost, as zKillboard writes it.
    pub day: String,
    /// What it was all worth, in ISK. The mirror does not know it for old kills.
    pub value: Option<f64>,
    pub racks: Vec<(Slot, Vec<Module>)>,
    /// The same as EFT writes a fitting, which the game and the fitting tools read.
    pub eft: String,
}

impl Fit {
    /// The kill's page.
    pub(crate) fn url(&self) -> String {
        format!("https://zkillboard.com/kill/{}/", self.kill_id)
    }

    pub(crate) fn picture(&self) -> String {
        type_picture(self.ship_type_id)
    }

    /// What it was worth, as short as it is said: 1.2b, 340m, 12k.
    pub(crate) fn worth(&self) -> Option<String> {
        let value = self.value?;
        Some(if value >= 1e9 {
            format!("{:.1}b", value / 1e9)
        } else if value >= 1e6 {
            format!("{:.0}m", value / 1e6)
        } else {
            format!("{:.0}k", value / 1e3)
        })
    }

    /// How long ago that day was on `today`, as it is said. None for a day that cannot be
    /// read, or one yet to come.
    pub(crate) fn ago(&self, today: NaiveDate) -> Option<String> {
        let day = NaiveDate::parse_from_str(&self.day, "%Y-%m-%d").ok()?;
        let days = (today - day).num_days();
        let many = |n: i64, one: &str| match n {
            1 => format!("1 {one} ago"),
            n => format!("{n} {one}s ago"),
        };
        Some(match days {
            ..0 => return None,
            0 => "today".into(),
            1 => "yesterday".into(),
            2..=30 => many(days, "day"),
            31..=364 => many(days / 30, "month"),
            _ => many(days / 365, "year"),
        })
    }

    /// The pictures of the ship and all that was on it.
    pub(crate) fn pictures(&self) -> impl Iterator<Item = String> + '_ {
        let modules = self.racks.iter().flat_map(|(_, modules)| modules);
        std::iter::once(self.picture()).chain(modules.map(Module::picture))
    }
}

fn type_picture(type_id: i64) -> String {
    format!("https://images.evetech.net/types/{type_id}/icon?size=64")
}

#[derive(Debug, Deserialize)]
struct Kill {
    killmail_id: i64,
    #[serde(default)]
    killmail_time: String,
    #[serde(default)]
    solar_system_id: i64,
    victim: Victim,
    #[serde(default)]
    zkb: Zkb,
}

#[derive(Debug, Deserialize)]
struct Victim {
    #[serde(default)]
    ship_type_id: i64,
    #[serde(default)]
    items: Vec<Item>,
}

#[derive(Debug, Deserialize)]
struct Item {
    flag: i64,
    #[serde(rename = "item_type_id")]
    type_id: i64,
    #[serde(default)]
    quantity_destroyed: i64,
    #[serde(default)]
    quantity_dropped: i64,
}

#[derive(Debug, Default, Deserialize)]
struct Zkb {
    #[serde(rename = "totalValue")]
    total_value: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct Named {
    id: i64,
    name: String,
}

impl Kill {
    /// What was where, by the flag that says so, as type and how many.
    fn by_flag(&self) -> BTreeMap<i64, Vec<(i64, i64)>> {
        let mut by_flag: BTreeMap<i64, Vec<(i64, i64)>> = BTreeMap::new();
        for item in &self.victim.items {
            let count = item.quantity_destroyed + item.quantity_dropped;
            by_flag
                .entry(item.flag)
                .or_default()
                .push((item.type_id, count));
        }
        by_flag
    }

    /// The fitting as EFT writes it: a line for every module with what it is loaded with,
    /// the racks from low to subsystems, then the drones and the hold with how many.
    fn eft(&self, name: &dyn Fn(i64) -> String) -> String {
        let by_flag = self.by_flag();
        let rack = |flags: std::ops::RangeInclusive<i64>| -> String {
            let mut lines = Vec::new();
            for (_, items) in by_flag.range(flags) {
                let loaded = items.iter().find(|one| is_load(items, **one));
                for module in items.iter().filter(|one| !is_load(items, **one)) {
                    lines.push(match loaded {
                        Some((load, _)) => format!("{}, {}", name(module.0), name(*load)),
                        None => name(module.0),
                    });
                }
            }
            lines.join("\n")
        };
        let counted = |flags: &[i64]| -> String {
            let mut counts: Vec<(i64, i64)> = Vec::new();
            let items = flags.iter().filter_map(|flag| by_flag.get(flag)).flatten();
            for (type_id, count) in items {
                match counts.iter_mut().find(|(had, _)| had == type_id) {
                    Some((_, had)) => *had += count,
                    None => counts.push((*type_id, *count)),
                }
            }
            let lines = counts
                .iter()
                .map(|(id, count)| format!("{} x{count}", name(*id)));
            lines.collect::<Vec<_>>().join("\n")
        };
        let ship = name(self.victim.ship_type_id);
        let blocks = [
            format!("[{ship}, {ship} (zKillboard {})]", self.killmail_id),
            rack(11..=18),
            rack(19..=26),
            rack(27..=34),
            rack(92..=99),
            rack(125..=132),
            counted(&[87, 158]),
            counted(&[CARGO]),
        ];
        let blocks: Vec<_> = blocks
            .into_iter()
            .filter(|block| !block.is_empty())
            .collect();
        let mut text = blocks.join("\n\n");
        text.push('\n');
        text
    }

    /// What sat where, by type. A slot holds its module and what that is loaded with; the
    /// load is told apart by there being more of it than fits in a slot.
    fn fitted(&self) -> Vec<(Slot, Vec<(i64, i64)>)> {
        let by_flag = self.by_flag();
        let mut racks: Vec<(Slot, Vec<(i64, i64)>)> = Vec::new();
        let mut add = |slot: Slot, type_id: i64, count: i64| {
            let at = racks.iter().position(|(had, _)| *had == slot);
            let at = at.unwrap_or_else(|| {
                racks.push((slot, Vec::new()));
                racks.len() - 1
            });
            let rack = &mut racks[at].1;
            match rack.iter_mut().find(|(had, _)| *had == type_id) {
                Some((_, had)) => *had += count,
                None => rack.push((type_id, count)),
            }
        };
        for (flag, items) in &by_flag {
            let Some(slot) = Slot::of(*flag) else {
                continue;
            };
            for one in items {
                let load = slot != Slot::Drones && is_load(items, *one);
                add(if load { Slot::Charges } else { slot }, one.0, one.1);
            }
        }
        racks.sort_by_key(|(slot, _)| *slot);
        racks
    }

    fn ids(&self) -> impl Iterator<Item = i64> + '_ {
        let items = self.victim.items.iter().map(|item| item.type_id);
        [self.victim.ship_type_id, self.solar_system_id]
            .into_iter()
            .chain(items)
    }
}

/// Whether `one` of the `items` in a slot is what the module there is loaded with: there is
/// more of it than fits in a slot, and nothing there is more.
fn is_load(items: &[(i64, i64)], one: (i64, i64)) -> bool {
    let most = items.iter().map(|(_, count)| *count).max().unwrap_or(0);
    items.len() > 1 && one.1 > 1 && one.1 == most
}

/// The kills in what zKillboard answered, newest first, less those with nothing fitted:
/// capsules, mostly.
fn read(body: &str) -> Result<Vec<Kill>> {
    let mut kills: Vec<Kill> = serde_json::from_str(body).context("zKillboard's answer")?;
    kills.retain(|kill| !kill.fitted().is_empty());
    kills.truncate(KILLS);
    Ok(kills)
}

fn fits(kills: &[Kill], names: &HashMap<i64, String>) -> Vec<Fit> {
    let name = |id: i64| names.get(&id).cloned().unwrap_or_else(|| format!("#{id}"));
    kills
        .iter()
        .map(|kill| Fit {
            kill_id: kill.killmail_id,
            ship_type_id: kill.victim.ship_type_id,
            ship: name(kill.victim.ship_type_id),
            system: name(kill.solar_system_id),
            day: kill.killmail_time.chars().take(10).collect(),
            value: kill.zkb.total_value,
            eft: kill.eft(&name),
            racks: kill
                .fitted()
                .into_iter()
                .map(|(slot, modules)| {
                    let fitted = modules.into_iter().map(|(type_id, count)| Module {
                        type_id,
                        name: name(type_id),
                        count,
                    });
                    (slot, fitted.collect())
                })
                .collect(),
        })
        .collect()
}

/// What `ask` comes to, asked again while zKillboard is only slow or has a hiccup.
fn patiently<T>(mut ask: impl FnMut() -> Result<T, ureq::Error>) -> Result<T> {
    let mut left = TRIES;
    loop {
        left -= 1;
        match ask() {
            Ok(answer) => return Ok(answer),
            Err(ureq::Error::Timeout(_) | ureq::Error::StatusCode(500..=599)) if left > 0 => {}
            Err(ureq::Error::Timeout(_)) => {
                anyhow::bail!("it is taking too long. Try again in a minute")
            }
            Err(ureq::Error::StatusCode(429)) => {
                anyhow::bail!("it was asked too often. Try again in a minute")
            }
            Err(err) => return Err(err.into()),
        }
    }
}

/// The kills the mirror has for a list of zKillboard's. `None` when it cannot say: it is not
/// there, still filling up, or not asked for that (stations), and zKillboard has to.
fn mirrored(agent: &ureq::Agent, mirror: &str, url: &str) -> Option<Vec<Kill>> {
    let url = format!("{mirror}{}", url.strip_prefix(ZKILLBOARD)?);
    let request = agent.get(&url).config();
    let request = request.timeout_global(Some(MIRROR_PATIENCE)).build();
    let body = request.call().ok()?.body_mut().read_to_string().ok()?;
    read(&body).ok()
}

/// Find the kills zKillboard lists at `url`, and ask EVE what everything on them is called.
pub(crate) fn fetch(url: &str) -> Result<Vec<Fit>> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        // Both ask to be told who is calling.
        .user_agent(crate::USER_AGENT)
        .build()
        .new_agent();
    let mirror = std::env::var("KILLMAILS_URL");
    let mirror = mirror.as_deref().unwrap_or(MIRROR);
    let kills = match mirrored(&agent, mirror, url) {
        Some(kills) => kills,
        None => read(&patiently(|| {
            let request = agent.get(url).config().timeout_global(Some(PATIENCE));
            request.build().call()?.body_mut().read_to_string()
        })?)?,
    };
    let ids: BTreeSet<i64> = kills.iter().flat_map(Kill::ids).collect();
    let ids: Vec<i64> = ids.into_iter().filter(|id| *id > 0).collect();
    let mut names = HashMap::new();
    for some in ids.chunks(NAMED_AT_ONCE) {
        // Without names the fittings are still worth a look, by their pictures.
        let answer = agent
            .post("https://esi.evetech.net/latest/universe/names/")
            .send_json(some)
            .ok()
            .and_then(|mut response| response.body_mut().read_json::<Vec<Named>>().ok());
        names.extend(
            answer
                .unwrap_or_default()
                .into_iter()
                .map(|one| (one.id, one.name)),
        );
    }
    Ok(fits(&kills, &names))
}

#[cfg(test)]
mod tests {
    use super::*;

    const KILLS: &str = r#"[
      {"killmail_id": 7, "killmail_time": "2025-02-04T04:40:38Z", "solar_system_id": 31000247,
       "victim": {"ship_type_id": 591, "items": [
          {"flag": 27, "item_type_id": 451, "quantity_dropped": 1, "singleton": 0},
          {"flag": 27, "item_type_id": 246, "quantity_destroyed": 1, "singleton": 0},
          {"flag": 28, "item_type_id": 451, "quantity_destroyed": 1, "singleton": 0},
          {"flag": 29, "item_type_id": 2410, "quantity_destroyed": 1, "singleton": 0},
          {"flag": 29, "item_type_id": 209, "quantity_dropped": 30, "singleton": 0},
          {"flag": 19, "item_type_id": 6441, "quantity_destroyed": 1, "singleton": 0},
          {"flag": 11, "item_type_id": 4529, "quantity_dropped": 1, "singleton": 0},
          {"flag": 92, "item_type_id": 31716, "quantity_destroyed": 1, "singleton": 0},
          {"flag": 87, "item_type_id": 2454, "quantity_dropped": 2, "singleton": 0},
          {"flag": 87, "item_type_id": 2454, "quantity_destroyed": 3, "singleton": 0},
          {"flag": 5, "item_type_id": 241, "quantity_dropped": 3, "singleton": 0}]},
       "zkb": {"hash": "x", "totalValue": 1234567890.0}},
      {"killmail_id": 8, "killmail_time": "2025-02-03T00:00:00Z", "solar_system_id": 30000142,
       "victim": {"ship_type_id": 670, "items": [
          {"flag": 5, "item_type_id": 241, "quantity_dropped": 3, "singleton": 0}]},
       "zkb": {"totalValue": 10000.0}}
    ]"#;

    #[test]
    fn zkillboard_is_asked_again_only_when_that_may_help() {
        let asked = |answers: Vec<Result<(), ureq::Error>>| {
            let (mut answers, mut times) = (answers.into_iter(), 0);
            let got = patiently(|| {
                times += 1;
                answers.next().expect("not asked more often than that")
            });
            (got.is_ok(), times)
        };
        let slow = || Err(ureq::Error::Timeout(ureq::Timeout::Global));
        let status = |code| Err(ureq::Error::StatusCode(code));
        assert_eq!(asked(vec![slow(), Ok(())]), (true, 2));
        assert_eq!(asked(vec![status(504), Ok(())]), (true, 2));
        assert_eq!(asked(vec![slow(), slow()]), (false, TRIES));
        assert_eq!(asked(vec![status(429)]), (false, 1));
        assert_eq!(asked(vec![status(404)]), (false, 1));
    }

    #[test]
    fn the_mirror_is_only_believed_when_it_answers() {
        use std::io::{Read as _, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let mirror = format!("http://{}/api/", listener.local_addr().expect("bound"));
        let server = std::thread::spawn(move || {
            let mut asked = Vec::new();
            for (status, body) in [("200 OK", KILLS), ("200 OK", "[]"), ("400 No", "{}")] {
                let (mut stream, _) = listener.accept().expect("a caller");
                let mut request = [0; 2048];
                let read = stream.read(&mut request).expect("a request");
                let request = String::from_utf8_lossy(&request[..read]);
                asked.extend(request.lines().next().map(str::to_string));
                let length = body.len();
                let head = format!("HTTP/1.1 {status}\r\nContent-Length: {length}");
                write!(stream, "{head}\r\nConnection: close\r\n\r\n{body}").expect("answers");
            }
            asked
        });
        let agent = ureq::Agent::new_with_defaults();
        let ask = |url| mirrored(&agent, &mirror, url).map(|kills| kills.len());
        let url = "https://zkillboard.com/api/losses/characterID/1/";
        assert_eq!(ask(url), Some(1));
        // There being none is an answer too.
        assert_eq!(ask(url), Some(0));
        assert_eq!(ask(url), None);
        let asked = server.join().expect("served");
        assert_eq!(asked[0], "GET /api/losses/characterID/1/ HTTP/1.1");
        // Nobody there any more.
        assert_eq!(ask(url), None);
    }

    #[test]
    fn a_kill_is_read_as_what_sat_where() {
        let kills = read(KILLS).expect("reads");
        // The capsule had nothing fitted.
        assert_eq!(kills.len(), 1);
        let names = HashMap::from([(591, "Tormentor".to_string()), (451, "Laser".to_string())]);
        let fit = fits(&kills, &names).remove(0);
        assert_eq!(
            (fit.ship.as_str(), fit.day.as_str()),
            ("Tormentor", "2025-02-04")
        );
        assert_eq!(fit.system, "#31000247");
        assert_eq!(fit.worth().as_deref(), Some("1.2b"));
        let ago = |y, m, d| fit.ago(NaiveDate::from_ymd_opt(y, m, d).expect("a day"));
        assert_eq!(ago(2025, 2, 4).as_deref(), Some("today"));
        assert_eq!(ago(2025, 2, 5).as_deref(), Some("yesterday"));
        assert_eq!(ago(2025, 2, 16).as_deref(), Some("12 days ago"));
        assert_eq!(ago(2025, 3, 10).as_deref(), Some("1 month ago"));
        assert_eq!(ago(2025, 12, 1).as_deref(), Some("10 months ago"));
        assert_eq!(ago(2026, 2, 4).as_deref(), Some("1 year ago"));
        assert_eq!(ago(2028, 6, 1).as_deref(), Some("3 years ago"));
        assert_eq!(ago(2025, 2, 3), None);
        assert_eq!(fit.url(), "https://zkillboard.com/kill/7/");
        let racks: Vec<_> = fit
            .racks
            .iter()
            .map(|(slot, modules)| {
                let modules: Vec<_> = modules.iter().map(|m| (m.type_id, m.count)).collect();
                (*slot, modules)
            })
            .collect();
        assert_eq!(
            racks,
            [
                // Two lasers, one of them with a crystal that cannot be told from a module,
                // and a launcher whose thirty missiles can.
                (Slot::High, vec![(451, 2), (246, 1), (2410, 1)]),
                (Slot::Mid, vec![(6441, 1)]),
                (Slot::Low, vec![(4529, 1)]),
                (Slot::Rig, vec![(31716, 1)]),
                (Slot::Drones, vec![(2454, 5)]),
                (Slot::Charges, vec![(209, 30)]),
            ]
        );
        assert_eq!(fit.racks[0].1[0].name, "Laser");
        // Low, mid, high, rigs, then the drones and the hold, each module on a line.
        assert_eq!(
            fit.eft,
            "[Tormentor, Tormentor (zKillboard 7)]\n\n#4529\n\n#6441\n\n\
             Laser\n#246\nLaser\n#2410, #209\n\n#31716\n\n#2454 x5\n\n#241 x3\n"
        );
    }
}
