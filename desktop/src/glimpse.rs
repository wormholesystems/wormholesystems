//! Who and what is in a piece of the screen: finds the pilot, and the ship they fly, in what
//! [`crate::ocr`] read there.
//!
//! What was read is never trusted to be right. EVE is asked which of the names it could be
//! exist, so a row's distance or a column's heading finds nobody, and a name read a little
//! wrong is found by the letters that look alike.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use anyhow::{Context as _, Result};
use serde::Deserialize;

use crate::api::{Client, ShipHit, Subject, SubjectKind};
use crate::killboard::Page;
use crate::ocr::Line;

/// A pilot's name has no more words than this.
const PILOT_WORDS: usize = 3;
/// And a ship's no more than this.
const SHIP_WORDS: usize = 5;
/// EVE has no names shorter than this.
const LETTERS: usize = 3;
/// And no pilot or ship with a longer one.
const LONGEST: usize = 50;
/// How many names EVE is asked about in one go. It takes its time over each it does not
/// know, so they are spread over a few questions at once.
const ASKED_AT_ONCE: usize = 10;
/// How many of those questions there are at most.
const QUESTIONS: usize = 6;
/// How many letters of a ship's name the server is asked for, when all of it finds none.
const FRAGMENT: usize = 4;
/// And how many such questions it gets at most.
const FRAGMENTS: usize = 12;
/// How many ways one name is spelled, with letters that look alike in each other's place.
const SPELLINGS: usize = 24;
/// The letters that look alike in the game's font.
const ALIKE: [&[char]; 4] = [&['l', 'I', '1', '|'], &['O', '0'], &['S', '5'], &['B', '8']];

/// What was found in a piece of the screen.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Seen {
    pub pilot: Option<Page>,
    pub ship: Option<Page>,
    /// What looked most like a name, to be put right by hand when nobody is called so.
    pub text: String,
    /// All that was read, for the log.
    pub read: String,
}

/// Names EVE knows, by how they are written in small letters.
#[derive(Debug, Default)]
struct Known {
    pilots: HashMap<String, (i64, String)>,
    ships: HashMap<String, ShipHit>,
}

/// Words that may be a name together, and what stands around them.
type Run = Vec<String>;

/// Some of the words of a run, by which line and which run of it they are in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Span {
    line: usize,
    run: usize,
    from: usize,
    to: usize,
}

impl Span {
    fn overlaps(self, other: Span) -> bool {
        (self.line, self.run) == (other.line, other.run)
            && self.from < other.to
            && other.from < self.to
    }
}

/// The lines as runs of words that may be names: without tickers and distances, which end
/// one, as brackets do.
fn runs(lines: &[Line]) -> Vec<Vec<Run>> {
    let line = |line: &Line| {
        let mut runs: Vec<Run> = Vec::new();
        for cell in line {
            let mut run = Run::new();
            // Inside a ticker, which may have a space in it.
            let mut ticker = false;
            for (at, word) in cell.iter().enumerate() {
                let opens = word.starts_with(['[', '<']);
                if opens || word.starts_with('(') {
                    runs.push(std::mem::take(&mut run));
                }
                ticker |= opens;
                let distance = is_distance(word, cell.get(at + 1).map(String::as_str))
                    || at > 0 && is_unit(word) && is_number(&cell[at - 1]);
                let name = word.trim_matches(|c: char| "[]()<>,;:*-\u{2013}\u{2014}".contains(c));
                if ticker || distance {
                    runs.push(std::mem::take(&mut run));
                } else if name.is_empty() {
                    // A dash by itself is between two names.
                    runs.push(std::mem::take(&mut run));
                } else {
                    run.push(name.into());
                }
                if word.ends_with([']', ')', '>']) {
                    ticker = false;
                    runs.push(std::mem::take(&mut run));
                }
            }
            runs.push(run);
        }
        runs.retain(|run| run.iter().any(|word| word.contains(char::is_alphabetic)));
        runs
    };
    lines.iter().map(line).collect()
}

fn is_unit(word: &str) -> bool {
    ["m", "km", "au"].contains(&word.to_lowercase().as_str())
}

fn is_number(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_digit())
        && word
            .chars()
            .all(|c| c.is_ascii_digit() || ".,'".contains(c))
}

/// Whether a word is a distance, or the number of one with its unit in the word after it.
fn is_distance(word: &str, next: Option<&str>) -> bool {
    let unit = word.find(char::is_alphabetic);
    let whole = unit.is_some_and(|at| is_number(&word[..at]) && is_unit(&word[at..]));
    whole || is_number(word) && next.is_some_and(is_unit)
}

/// Every stretch of up to `words` words, longer ones first.
fn spans(runs: &[Vec<Run>], words: usize) -> Vec<Span> {
    let mut spans = Vec::new();
    for (line, on_line) in runs.iter().enumerate() {
        for (run, all) in on_line.iter().enumerate() {
            for from in 0..all.len() {
                let ends = from + 1..=all.len().min(from + words);
                spans.extend(ends.map(|to| Span {
                    line,
                    run,
                    from,
                    to,
                }));
            }
        }
    }
    spans.sort_by_key(|span| std::cmp::Reverse(span.to - span.from));
    spans
}

fn text(runs: &[Vec<Run>], span: Span) -> String {
    runs[span.line][span.run][span.from..span.to].join(" ")
}

/// The ways a name that was read as `name` may really be spelled, as it was read first and
/// then with ever more letters changed. A ship nobody named is called "Anna Bell's Loki", so
/// the owner's name is one of them too.
fn spellings(name: &str) -> Vec<String> {
    let owner = ["'s", "\u{2019}s"]
        .iter()
        .find_map(|s| name.strip_suffix(s));
    let mut all = vec![name.to_string()];
    all.extend(owner.map(Into::into));
    // Small, these two are the same.
    all.extend(name.contains("rn").then(|| name.replace("rn", "m")));
    all.extend(name.match_indices('m').map(|(at, _)| {
        let (before, after) = (&name[..at], &name[at + 1..]);
        format!("{before}rn{after}")
    }));
    let mut at = 0;
    while at < all.len() && all.len() < SPELLINGS {
        let from: Vec<char> = all[at].chars().collect();
        for (place, letter) in from.iter().enumerate() {
            let alike = ALIKE.iter().find(|alike| alike.contains(letter));
            // Nothing in EVE is spelled with a bar: it is only ever read.
            let others = alike.into_iter().copied().flatten();
            for other in others.filter(|other| *other != letter && **other != '|') {
                let mut changed = from.clone();
                changed[place] = *other;
                let changed: String = changed.into_iter().collect();
                if all.len() < SPELLINGS && !all.contains(&changed) {
                    all.push(changed);
                }
            }
        }
        at += 1;
    }
    all.retain(|name| (LETTERS..=LONGEST).contains(&name.chars().count()));
    all
}

/// What EVE is asked about: the names as they were read, and the other spellings of them for
/// when that finds nobody. The likelier a spelling, the sooner it comes.
fn asked(readings: &[Vec<Vec<Run>>]) -> (Vec<String>, Vec<String>) {
    let mut by_change: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for runs in readings {
        for span in spans(runs, SHIP_WORDS) {
            let read = text(runs, span);
            for (changed, name) in spellings(&read).into_iter().enumerate() {
                // Whose ship it is was read as well.
                let changed = if read.starts_with(&name) { 0 } else { changed };
                by_change.entry(changed).or_default().push(name);
            }
        }
    }
    let mut had = HashSet::new();
    let mut only_new = |names: Vec<String>| -> Vec<String> {
        let names = names.into_iter();
        let names = names.filter(|name| had.insert(name.to_lowercase()));
        names.take(ASKED_AT_ONCE * QUESTIONS).collect()
    };
    let read = only_new(by_change.remove(&0).unwrap_or_default());
    let others = only_new(by_change.into_values().flatten().collect());
    (read, others)
}

/// A pilot, and where they were read.
#[derive(Debug, Clone)]
struct Pilot {
    at: Span,
    id: i64,
    name: String,
}

/// The pilot and the ship in one reading.
fn found(runs: &[Vec<Run>], known: &Known) -> (Option<Pilot>, Option<ShipHit>) {
    // The ship first, since there is a pilot called like nearly every one of them. The last
    // on a line, for a pilot called Loki in a Loki: the type is listed after the name.
    let ships = spans(runs, SHIP_WORDS).into_iter().filter_map(|span| {
        let names = spellings(&text(runs, span));
        let ship = names
            .iter()
            .find_map(|n| known.ships.get(&n.to_lowercase()));
        Some((span, ship?.clone()))
    });
    let ships: Vec<(Span, ShipHit)> = ships.collect();
    let is_ship = |span: Span| {
        let mut over = ships.iter().filter(|(ship, _)| ship.overlaps(span));
        over.any(|(ship, _)| ship.to - ship.from >= span.to - span.from)
    };
    let mut pilots: Vec<_> = spans(runs, PILOT_WORDS)
        .into_iter()
        .filter_map(|span| {
            let names = spellings(&text(runs, span));
            let mut names = names.iter().enumerate();
            let (changed, pilot) =
                names.find_map(|(at, n)| Some((at, known.pilots.get(&n.to_lowercase())?)))?;
            let all = &runs[span.line][span.run];
            // What is left of the run once its ship is taken out of it.
            let beside = (0..all.len()).filter(|at| {
                let word = Span {
                    from: *at,
                    to: at + 1,
                    ..span
                };
                let mut ships = ships.iter().filter(|(ship, _)| !ship.overlaps(span));
                !(span.from..span.to).contains(at) && !ships.any(|(ship, _)| ship.overlaps(word))
            });
            let whole = beside.count() == 0;
            // One word out of several is anybody: there is a pilot called nearly everything.
            let words = span.to - span.from;
            (whole || words > 1).then_some((span, whole, words, changed, pilot))
        })
        .collect();
    pilots.sort_by_key(|(span, whole, words, changed, _)| {
        let reads = std::cmp::Reverse((!is_ship(*span), *whole, *words));
        (reads, *changed, span.line, span.run, span.from)
    });
    // Called like a ship, it is only a pilot next to another ship.
    let pilot = pilots
        .into_iter()
        .find(|(span, ..)| !is_ship(*span) || ships.iter().any(|(ship, _)| beside(*ship, *span)));
    let mine = pilot.as_ref().map(|(span, ..)| *span);
    let free = ships
        .into_iter()
        .filter(|(ship, _)| mine.is_none_or(|mine| !ship.overlaps(mine)));
    // The one nearest to the pilot, then the longest, then the last.
    let ship = free.min_by_key(|(ship, _)| {
        let away = mine.map_or(0, |mine| mine.line.abs_diff(ship.line));
        let last = std::cmp::Reverse((ship.to - ship.from, ship.run, ship.from));
        (away, last)
    });
    let pilot = pilot.map(|(at, .., (id, name))| Pilot {
        at,
        id: *id,
        name: name.clone(),
    });
    (pilot, ship.map(|(_, name)| name))
}

/// Whether a ship comes after a name: further along the line, or below it.
fn beside(ship: Span, name: Span) -> bool {
    !ship.overlaps(name) && (ship.line, ship.run, ship.from) > (name.line, name.run, name.from)
}

#[derive(Debug, Deserialize)]
struct Named {
    id: i64,
    name: String,
}

#[derive(Debug, Default, Deserialize)]
struct Ids {
    #[serde(default)]
    characters: Vec<Named>,
    #[serde(default)]
    inventory_types: Vec<Named>,
}

/// Ask EVE which of `names` there are.
fn look_up(names: &[String]) -> Result<Ids> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .user_agent(crate::USER_AGENT)
        .build()
        .new_agent();
    let ask = |names: &[String]| -> Result<Ids> {
        let mut answer = agent
            .post("https://esi.evetech.net/latest/universe/ids/")
            .send_json(names)
            .context("could not ask EVE for the names")?;
        Ok(answer.body_mut().read_json()?)
    };
    let ask = &ask;
    std::thread::scope(|scope| {
        let questions = names.chunks(ASKED_AT_ONCE);
        let questions: Vec<_> = questions
            .map(|some| scope.spawn(move || ask(some)))
            .collect();
        let mut all = Ids::default();
        for question in questions {
            let ids = question.join().expect("asking does not panic")?;
            all.characters.extend(ids.characters);
            all.inventory_types.extend(ids.inventory_types);
        }
        Ok(all)
    })
}

/// The ship called `name`, unless it is one that has no fitting.
fn ship(client: &Client, name: &str) -> Option<ShipHit> {
    let mut ships = client.search_ships(name).ok()?.into_iter();
    ships.find(|ship| ship.name == name && ship.group_name != "Capsule")
}

impl Known {
    /// Add what EVE knows of `names`. Modules and all else have types too, and only the
    /// server says which are ships.
    fn learn(&mut self, client: &Client, names: &[String]) -> Result<()> {
        let ids = look_up(names)?;
        for one in ids.characters {
            self.pilots
                .insert(one.name.to_lowercase(), (one.id, one.name));
        }
        for one in ids.inventory_types {
            if let Some(ship) = ship(client, &one.name) {
                self.ships.insert(one.name.to_lowercase(), ship);
            }
        }
        Ok(())
    }

    /// The pilot and the ship in the readings: each from the first that has one.
    fn in_any(&self, readings: &[Vec<Vec<Run>>]) -> (Option<Pilot>, Option<ShipHit>) {
        let (mut pilot, mut ship) = (None, None);
        for runs in readings {
            let (one, other) = found(runs, self);
            pilot = pilot.or(one);
            ship = ship.or(other);
        }
        (pilot, ship)
    }
}

/// What a ship's name may be in: what else is on the pilot's line, or on the lines next to
/// it when they are alone on theirs.
fn pieces(readings: &[Vec<Vec<Run>>], known: &Known) -> Vec<String> {
    let mut pieces = Vec::new();
    for runs in readings {
        let Some(Pilot { at, .. }) = found(runs, known).0 else {
            pieces.extend(runs.iter().flatten().map(|run| run.join(" ")));
            continue;
        };
        let mut on_line = Vec::new();
        for (nth, run) in runs[at.line].iter().enumerate() {
            if nth == at.run {
                on_line.extend([run[..at.from].join(" "), run[at.to..].join(" ")]);
            } else {
                on_line.push(run.join(" "));
            }
        }
        on_line.retain(|piece| piece.chars().count() >= FRAGMENT);
        if on_line.is_empty() {
            let next = [at.line.checked_sub(1), Some(at.line + 1)];
            let next = next.into_iter().flatten().filter_map(|at| runs.get(at));
            on_line.extend(next.flatten().map(|run| run.join(" ")));
        }
        pieces.extend(on_line);
    }
    let mut had = HashSet::new();
    pieces.retain(|piece| had.insert(piece.clone()));
    pieces
}

/// The ship that was meant, when its name was read wrong or the column cut it off: the
/// server is asked for those with a few of its letters. `exact` is the one that is called
/// like something that was read, which may only be how a longer name starts.
fn closest(client: &Client, pieces: &[String], exact: Option<ShipHit>) -> Option<ShipHit> {
    let as_read = |ship: &ShipHit| pieces.iter().any(|p| p.eq_ignore_ascii_case(&ship.name));
    if exact.as_ref().is_some_and(as_read) {
        return exact;
    }
    let mut fragments = Vec::new();
    for word in pieces.iter().flat_map(|piece| piece.split(' ')) {
        let letters: Vec<char> = word.chars().collect();
        if letters.len() < FRAGMENT {
            continue;
        }
        for part in [&letters[..FRAGMENT], &letters[letters.len() - FRAGMENT..]] {
            let part: String = part.iter().collect();
            if !fragments.contains(&part) {
                fragments.push(part);
            }
        }
    }
    fragments.truncate(FRAGMENTS);
    let ships: Vec<ShipHit> = std::thread::scope(|scope| {
        let asked: Vec<_> = fragments
            .iter()
            .map(|part| scope.spawn(move || client.search_ships(part).unwrap_or_default()))
            .collect();
        let answers = asked
            .into_iter()
            .flat_map(|one| one.join().unwrap_or_default());
        answers
            .filter(|ship| ship.group_name != "Capsule")
            .collect()
    });
    let guess = nearest(pieces, &ships).cloned();
    match (exact, guess) {
        (Some(exact), Some(guess)) if guess.name.starts_with(&exact.name) => Some(guess),
        (Some(exact), _) => Some(exact),
        (None, guess) => guess,
    }
}

/// The one of `ships` that a piece is most like. None when two are as likely.
fn nearest<'a>(pieces: &[String], ships: &'a [ShipHit]) -> Option<&'a ShipHit> {
    let mut best: Option<(usize, &ShipHit)> = None;
    let mut tied = false;
    for ship in ships {
        let name = folded(&ship.name);
        let off = pieces.iter().filter_map(|piece| {
            let piece = folded(piece);
            if piece == name {
                return Some(0);
            }
            if piece.len() > FRAGMENT && name.starts_with(&piece) {
                return Some(1);
            }
            let off = distance(&piece, &name);
            (off <= name.len() / 4).then_some(off + 1)
        });
        let Some(off) = off.min() else { continue };
        match best {
            Some((least, had)) if off == least => tied |= had.name != ship.name,
            Some((least, _)) if off > least => {}
            _ => (best, tied) = (Some((off, ship)), false),
        }
    }
    best.filter(|_| !tied).map(|(_, ship)| ship)
}

/// A name with one letter for all that look like it.
fn folded(name: &str) -> Vec<char> {
    let name = name.to_lowercase().replace("rn", "m").replace("vv", "w");
    let letters = name.chars().map(|letter| match letter {
        'i' | '1' | '|' => 'l',
        '0' => 'o',
        '5' => 's',
        '8' => 'b',
        other => other,
    });
    letters.collect()
}

/// How many letters have to be changed, added or left out to make one of the other.
fn distance(one: &[char], other: &[char]) -> usize {
    let mut row: Vec<usize> = (0..=other.len()).collect();
    for (i, a) in one.iter().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, b) in other.iter().enumerate() {
            let changed = corner + usize::from(a != b);
            corner = row[j + 1];
            row[j + 1] = changed.min(corner + 1).min(row[j] + 1);
        }
    }
    row[other.len()]
}

/// Find the pilot and the ship in what was read.
pub(crate) fn identify(client: &Client, readings: &[Vec<Line>]) -> Result<Seen> {
    let all = readings.iter().map(|lines| {
        let lines = lines.iter().map(|line| {
            let cells = line.iter().map(|cell| cell.join(" "));
            cells.collect::<Vec<_>>().join(" | ")
        });
        lines.collect::<Vec<_>>().join(" / ")
    });
    let mut all: Vec<_> = all.collect();
    all.dedup();
    let all = all.join(", or ");
    let readings: Vec<_> = readings.iter().map(|lines| runs(lines)).collect();
    let (read, others) = asked(&readings);
    if read.is_empty() {
        return Ok(Seen {
            read: all,
            ..Seen::default()
        });
    }
    let mut known = Known::default();
    known.learn(client, &read)?;
    let mut found = known.in_any(&readings);
    // Without a ship there may be one that was read wrong, if more was read than the pilot.
    let more = |pilot: &str| {
        let mut all = readings.iter().flatten().flatten();
        all.any(|run| !run.join(" ").eq_ignore_ascii_case(pilot))
    };
    let missing = match &found {
        (None, _) => true,
        (Some(pilot), None) => more(&pilot.name),
        _ => false,
    };
    if missing && !others.is_empty() {
        known.learn(client, &others)?;
        found = known.in_any(&readings);
    }
    let (pilot, ship) = found;
    let ship = closest(client, &pieces(&readings, &known), ship);
    let pilot = pilot.map(|Pilot { id, name, .. }| {
        Page::from(Subject {
            kind: SubjectKind::Character,
            id,
            name,
            ticker: None,
            member_of: None,
        })
    });
    let first = readings.first();
    Ok(Seen {
        pilot,
        ship: ship.map(Page::from),
        text: first.map_or_else(String::new, |runs| likely(runs, &known)),
        read: all,
    })
}

/// What looks most like a pilot's name: the longest of the first line that is no ship.
fn likely(runs: &[Vec<Run>], known: &Known) -> String {
    let lines = runs.iter().map(|line| {
        let names = line.iter().map(|run| run.join(" "));
        names
            .filter(|name| !known.ships.contains_key(&name.to_lowercase()))
            .max_by_key(|name| name.chars().count())
    });
    lines.flatten().next().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines with a `|` between the cells.
    fn read(lines: &[&str]) -> Vec<Vec<Run>> {
        let line = |line: &&str| -> Line {
            let cells = line.split('|');
            cells
                .map(|cell| cell.split_whitespace().map(Into::into).collect())
                .collect()
        };
        runs(&lines.iter().map(line).collect::<Vec<_>>())
    }

    fn in_it(lines: &[&str]) -> (Option<String>, Option<String>) {
        let pilots = [
            "Anna Bell",
            "Anna",
            "Bell",
            "Loki",
            "Fleet",
            "Sabre",
            "Ill Iliad",
            "Stabber Fleet Issue",
        ];
        let known = Known {
            pilots: pilots
                .iter()
                .map(|name| (name.to_lowercase(), (1, (*name).to_string())))
                .collect(),
            ships: ["Loki", "Sabre", "Stabber", "Stabber Fleet Issue"]
                .iter()
                .map(|name| {
                    let ship = ShipHit {
                        id: 1,
                        name: (*name).to_string(),
                        group_name: String::new(),
                    };
                    (name.to_lowercase(), ship)
                })
                .collect(),
        };
        let (pilot, ship) = found(&read(lines), &known);
        (pilot.map(|pilot| pilot.name), ship.map(|ship| ship.name))
    }

    fn both(pilot: &str, ship: &str) -> (Option<String>, Option<String>) {
        (Some(pilot.into()), Some(ship.into()))
    }

    #[test]
    fn a_pilot_and_a_ship_are_found_however_the_game_lists_them() {
        let anna = both("Anna Bell", "Loki");
        // The overview, with the columns told apart and without.
        assert_eq!(in_it(&["12 km | Anna Bell | Loki"]), anna);
        assert_eq!(in_it(&["12 km Anna Bell Loki"]), anna);
        // The selected item, and a target.
        assert_eq!(in_it(&["Anna Bell [WH SYS]", "Loki", "23 km"]), anna);
        assert_eq!(in_it(&["Anna Bell (Loki)", "1,204 m"]), anna);
        // The ship first, however it is set apart.
        assert_eq!(in_it(&["Loki | Anna Bell"]), anna);
        assert_eq!(in_it(&["Loki Anna Bell"]), anna);
        assert_eq!(in_it(&["Loki- Anna Bell"]), anna);
        assert_eq!(in_it(&["Loki - Anna Bell"]), anna);
        // The directional scan, where a ship nobody named has its owner's name.
        assert_eq!(in_it(&["Anna Bell's Loki | Loki | 2.1 AU"]), anna);
        assert_eq!(
            in_it(&["Anna Bell | Stabber Fleet Issue"]),
            both("Anna Bell", "Stabber Fleet Issue")
        );
    }

    #[test]
    fn a_pilot_called_like_a_ship_is_one_next_to_a_ship() {
        assert_eq!(in_it(&["Loki | Loki"]), both("Loki", "Loki"));
        assert_eq!(in_it(&["Loki | Sabre"]), both("Loki", "Sabre"));
        assert_eq!(in_it(&["Loki"]), (None, Some("Loki".into())));
    }

    #[test]
    fn without_a_ship_it_is_the_pilot_alone() {
        assert_eq!(in_it(&["Anna Bell"]), (Some("Anna Bell".into()), None));
        // One word of a name that was not found is somebody else.
        assert_eq!(in_it(&["Anna Belll Smith"]), (None, None));
        assert_eq!(in_it(&["12 km"]), (None, None));
    }

    #[test]
    fn letters_that_look_alike_are_tried_for_each_other() {
        assert_eq!(in_it(&["Il1 Iliad | 5abre"]), both("Ill Iliad", "Sabre"));
        assert_eq!(spellings("Anna")[0], "Anna");
        assert!(spellings("0rt").contains(&"Ort".to_string()));
        assert!(spellings("lIlIlIlIlIlI").len() <= SPELLINGS);
    }

    #[test]
    fn a_ship_read_wrong_or_cut_off_is_the_one_most_like_it() {
        let ship = |name: &str| ShipHit {
            id: 1,
            name: name.into(),
            group_name: String::new(),
        };
        let ships = [
            "Bhaalgorn",
            "Stabber",
            "Stabber Fleet Issue",
            "Caldari Navy Hookbill",
            "Caldari Shuttle",
            "Hawk",
            "Harpy",
        ]
        .map(ship);
        let like = |read: &str| nearest(&[read.into()], &ships).map(|ship| ship.name.as_str());
        for read in ["Bhaalgom", "Bhaalaom", "Bhaaloom", "Bhaalgorn"] {
            assert_eq!(like(read), Some("Bhaalgorn"), "{read}");
        }
        assert_eq!(like("Stabber"), Some("Stabber"));
        assert_eq!(like("Stabber Fleet Is"), Some("Stabber Fleet Issue"));
        assert_eq!(like("Caldari Navy H"), Some("Caldari Navy Hookbill"));
        // It could be either, or is none.
        assert_eq!(like("Caldari"), None);
        assert_eq!(like("Stargate (Amar"), None);
    }

    #[test]
    fn two_letters_that_look_like_one_are_tried_for_it() {
        assert!(spellings("Bhaalgom").contains(&"Bhaalgorn".to_string()));
        assert!(spellings("Bom").contains(&"Born".to_string()));
        assert!(spellings("Morna").contains(&"Moma".to_string()));
    }

    #[test]
    fn the_names_as_read_are_asked_first_and_never_too_many() {
        let (names, others) = asked(&[read(&["Anna Bell's Loki | Loki", "12 km"])]);
        assert!(names.contains(&"Anna Bell".to_string()), "{names:?}");
        assert!(names.contains(&"Loki".to_string()), "{names:?}");
        assert!(others.contains(&"Anna BeIl".to_string()), "{others:?}");
        let long = "lIl IlI lIl IlI lIl IlI lIl IlI";
        let (names, others) = asked(&[read(&[long; 20])]);
        assert!(names.len().max(others.len()) <= ASKED_AT_ONCE * QUESTIONS);
    }
}
