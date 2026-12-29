//! Looking things up on zKillboard from the destination search. A key of its own opens the
//! search on it, and so does `/zkill`. What is typed there is looked for among everything
//! that has a page: pilots, corporations, alliances, ships, systems and stations, and the
//! words that narrow a page down, like `losses`. What is picked becomes a pill, and all of
//! them together are the page that opens: Anna Bell, the Loki and losses are the Lokis
//! Anna Bell lost.
//!
//! A slash still says what kind of name comes next, for when two kinds are called alike:
//! `/ship` opens a pill to type a ship in.

use std::collections::HashMap;

use gpui_kit::ImageFormat;

use crate::api::{Client, ShipHit, StationHit, Subject, SubjectKind, SystemHit};

/// How many are listed.
const LISTED: usize = 12;
/// How many of each kind, when every kind is looked for at once.
const OF_A_KIND: usize = 3;
/// And of pilots, since it is mostly them who are looked up.
const PILOTS: usize = 4;

/// What has a page there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Kind {
    Pilot,
    Corporation,
    Alliance,
    Ship,
    System,
    Station,
}

impl Kind {
    const ALL: [Kind; 6] = [
        Kind::Ship,
        Kind::System,
        Kind::Station,
        Kind::Pilot,
        Kind::Corporation,
        Kind::Alliance,
    ];

    /// Whether these are somebody, whom EVE is asked about, and not something.
    pub(crate) fn is_somebody(self) -> bool {
        matches!(self, Kind::Pilot | Kind::Corporation | Kind::Alliance)
    }

    /// What it is called in a page's address.
    fn path(self) -> &'static str {
        match self {
            Kind::Pilot => "character",
            Kind::Corporation => "corporation",
            Kind::Alliance => "alliance",
            Kind::Ship => "ship",
            Kind::System => "system",
            Kind::Station => "location",
        }
    }

    /// What zKillboard's API calls it.
    fn asked_as(self) -> &'static str {
        match self {
            Kind::Pilot => "characterID",
            Kind::Corporation => "corporationID",
            Kind::Alliance => "allianceID",
            Kind::Ship => "shipTypeID",
            Kind::System => "solarSystemID",
            Kind::Station => "locationID",
        }
    }

    /// What a list of them is headed.
    pub(crate) fn plural(self) -> &'static str {
        match self {
            Kind::Pilot => "Pilots",
            Kind::Corporation => "Corporations",
            Kind::Alliance => "Alliances",
            Kind::Ship => "Ships",
            Kind::System => "Systems",
            Kind::Station => "Stations",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Kind::Pilot => "Pilot",
            Kind::Corporation => "Corporation",
            Kind::Alliance => "Alliance",
            Kind::Ship => "Ship",
            Kind::System => "System",
            Kind::Station => "Station",
        }
    }
}

/// Which kills its page shows, when not all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Only {
    Kills,
    Losses,
    Solo,
}

impl Only {
    const ALL: [Only; 3] = [Only::Losses, Only::Kills, Only::Solo];

    fn path(self) -> &'static str {
        match self {
            Only::Kills => "kills",
            Only::Losses => "losses",
            Only::Solo => "solo",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Only::Kills => "Kills",
            Only::Losses => "Losses",
            Only::Solo => "Solo",
        }
    }
}

/// What starts a command.
pub(crate) const PREFIX: char = '/';

/// What a slash starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Command {
    /// Look things up on zKillboard from here on.
    Zkill,
    /// A name of this kind comes next.
    Kind(Kind),
    Only(Only),
    /// Look through the fittings of what the page lists.
    Fits,
}

impl Command {
    /// What it can be typed as, the first being what it is listed as.
    fn words(self) -> &'static [&'static str] {
        match self {
            Command::Zkill => &["zkill", "zkillboard", "zkb"],
            Command::Kind(Kind::Pilot) => &["pilot", "character"],
            Command::Kind(Kind::Corporation) => &["corp", "corporation"],
            Command::Kind(Kind::Alliance) => &["alliance"],
            Command::Kind(Kind::Ship) => &["ship"],
            Command::Kind(Kind::System) => &["system"],
            Command::Kind(Kind::Station) => &["station"],
            Command::Only(Only::Kills) => &["kills"],
            Command::Only(Only::Losses) => &["losses"],
            Command::Only(Only::Solo) => &["solo"],
            Command::Fits => &["fittings", "fits", "fit"],
        }
    }

    pub(crate) fn word(self) -> &'static str {
        self.words()[0]
    }

    pub(crate) fn about(self) -> &'static str {
        match self {
            Command::Zkill => "Look something up on zKillboard",
            Command::Kind(Kind::Pilot) => "One pilot",
            Command::Kind(Kind::Corporation) => "One corporation",
            Command::Kind(Kind::Alliance) => "One alliance",
            Command::Kind(Kind::Ship) => "With this ship",
            Command::Kind(Kind::System) => "In this system, by name or alias",
            Command::Kind(Kind::Station) => "At this station",
            Command::Only(Only::Kills) => "Only what was killed",
            Command::Only(Only::Losses) => "Only what was lost",
            Command::Only(Only::Solo) => "Only solo kills",
            Command::Fits => "Look through the fittings",
        }
    }

    /// Whether it is a word by itself, which needs no slash on zKillboard: a name follows
    /// the others.
    fn alone(self) -> bool {
        matches!(self, Command::Only(_) | Command::Fits)
    }

    /// Those of `offered` that `word` is the start of.
    pub(crate) fn like(word: &str, offered: &[Command]) -> Vec<Command> {
        let word = word.to_lowercase();
        let starts = |command: &Command| command.words().iter().any(|one| one.starts_with(&word));
        offered.iter().copied().filter(starts).collect()
    }

    /// The one `word` can only mean: called so, or the only one that starts so.
    fn meant(word: &str, offered: &[Command]) -> Option<Command> {
        let like = Command::like(word, offered);
        let exact = like.iter().find(|one| {
            let mut words = one.words().iter();
            words.any(|called| called.eq_ignore_ascii_case(word))
        });
        match (exact, like.as_slice()) {
            (Some(exact), _) => Some(*exact),
            (None, [only]) if !word.is_empty() => Some(*only),
            _ => None,
        }
    }
}

/// How what is typed is to be taken.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Typed<'a> {
    /// A command with a space after it, and what follows.
    Taken(Command, &'a str),
    /// A command still being typed, without its slash.
    Word(&'a str),
    /// A name that is done with, since a command follows it.
    Then(&'a str, &'a str),
    Name(&'a str),
}

impl Typed<'_> {
    /// `board` is what has been picked on zKillboard, if it is that which is searched.
    pub(crate) fn read<'a>(text: &'a str, board: Option<&Board>) -> Typed<'a> {
        let text = text.trim_start();
        if let Some(command) = text.strip_prefix(PREFIX) {
            return match command.split_once(char::is_whitespace) {
                Some((word, rest)) => Command::meant(word, &Board::offered(board))
                    .map_or(Typed::Word(command), |found| {
                        Typed::Taken(found, rest.trim_start())
                    }),
                None => Typed::Word(command),
            };
        }
        if board.is_some()
            && let Some(at) = text.find(" /")
        {
            return Typed::Then(text[..at].trim_end(), &text[at + 1..]);
        }
        Typed::Name(text.trim_end())
    }
}

/// One thing the page is narrowed down to.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Pill {
    Page(Page),
    Only(Only),
}

/// What has been picked on zKillboard so far.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Board {
    pub pills: Vec<Pill>,
    /// What kind of name is being typed, `None` for anybody.
    pub open: Option<Kind>,
    /// It is the fittings that are wanted, and not the page.
    pub for_fits: bool,
}

impl Board {
    /// The commands there are, less those that would do nothing.
    pub(crate) fn offered(board: Option<&Board>) -> Vec<Command> {
        let Some(board) = board else {
            return vec![Command::Zkill];
        };
        let kinds = Kind::ALL.into_iter().map(Command::Kind);
        let only = Only::ALL.into_iter().map(Command::Only);
        kinds
            .chain(only)
            .chain([Command::Fits])
            .filter(|command| match command {
                Command::Kind(kind) => {
                    board.open != Some(*kind) && board.pages().all(|page| page.kind != *kind)
                }
                Command::Only(only) => !board.pills.contains(&Pill::Only(*only)),
                // Fittings are somebody's, or something's.
                Command::Fits => board.pages().next().is_some(),
                Command::Zkill => false,
            })
            .collect()
    }

    /// The words that `typed` may be the start of, which are listed above the names it may
    /// be part of. None while a name of one kind is asked for, or more than a word is typed.
    pub(crate) fn words(&self, typed: &str) -> Vec<Command> {
        if self.open.is_some() || typed.is_empty() || typed.contains(char::is_whitespace) {
            return Vec::new();
        }
        let mut like = Command::like(typed, &Board::offered(Some(self)));
        like.retain(|command| command.alone());
        like
    }

    /// Whether it is said whose fittings are wanted, and of which ship.
    pub(crate) fn is_a_fitting(&self) -> bool {
        let of = |asked: fn(Kind) -> bool| self.pages().any(|page| asked(page.kind));
        self.for_fits && of(Kind::is_somebody) && of(|kind| kind == Kind::Ship)
    }

    /// Whether there is a page of somebody or something yet, which the rest narrows down.
    pub(crate) fn narrows(&self) -> bool {
        self.pages().next().is_some()
    }

    /// Add what is not there, and take away what is.
    pub(crate) fn toggle(&mut self, only: Only) {
        let pill = Pill::Only(only);
        if self.pills.contains(&pill) {
            self.pills.retain(|had| *had != pill);
        } else {
            self.add(pill);
        }
    }

    /// Where zKillboard lists the kills of all of it, with what was fitted: the losses,
    /// since it is the fitting of what was lost that a kill shows, unless it says otherwise.
    pub(crate) fn kills_url(&self) -> Option<String> {
        let only = self.pills.iter().find_map(|pill| match pill {
            Pill::Only(only) => Some(*only),
            Pill::Page(_) => None,
        });
        let mut pages: Vec<&Page> = self.pages().collect();
        // In one order, whichever was picked first: zKillboard does not mind, but the cache
        // in front of it keeps an answer by its address.
        pages.sort_by_key(|page| page.kind);
        let parts = pages
            .iter()
            .map(|page| format!("{}/{}/", page.kind.asked_as(), page.id));
        let pages: String = parts.collect();
        if pages.is_empty() {
            return None;
        }
        let only = only.unwrap_or(Only::Losses).path();
        Some(format!("https://zkillboard.com/api/{only}/{pages}"))
    }

    pub(crate) fn pages(&self) -> impl Iterator<Item = &Page> {
        self.pills.iter().filter_map(|pill| match pill {
            Pill::Page(page) => Some(page),
            Pill::Only(_) => None,
        })
    }

    /// Add one, in place of another of its kind: a page takes one of each.
    pub(crate) fn add(&mut self, pill: Pill) {
        self.pills.retain(|had| match (had, &pill) {
            (Pill::Page(had), Pill::Page(new)) => had.kind != new.kind,
            (Pill::Only(_), Pill::Only(_)) => false,
            _ => true,
        });
        if matches!(pill, Pill::Page(_)) {
            self.open = None;
        }
        self.pills.push(pill);
    }

    /// Take the last one back; `false` when there was none.
    pub(crate) fn take_back(&mut self) -> bool {
        self.open.take().is_some() || self.pills.pop().is_some()
    }

    /// The page all of it comes to, once there is something to have one.
    pub(crate) fn url(&self) -> Option<String> {
        let mut pages: Vec<&Page> = self.pages().collect();
        // Whoever it is about leads, whichever was picked first: the page is headed by it.
        pages.sort_by_key(|page| page.kind);
        let mut parts = pages
            .iter()
            .map(|page| format!("{}/{}/", page.kind.path(), page.id));
        let first = parts.next()?;
        let only = self.pills.iter().find_map(|pill| match pill {
            Pill::Only(only) => Some(format!("{}/", only.path())),
            Pill::Page(_) => None,
        });
        let rest: String = parts.collect();
        let only = only.unwrap_or_default();
        Some(format!("https://zkillboard.com/{first}{only}{rest}"))
    }

    /// What to type next, while there is no name to look for.
    pub(crate) fn prompt(&self) -> &'static str {
        match self.open {
            None if self.for_fits && self.narrows() => {
                "Type a ship, or press Enter for the fittings of all of them."
            }
            None if self.for_fits => "Type a pilot and then a ship.",
            None if self.pages().next().is_some() => {
                "Enter opens it. Type on to narrow it down: a ship, a system, losses, fits."
            }
            None => "Type a pilot, a corporation, an alliance, a ship, a system or a station.",
            Some(Kind::Pilot) => "Type the name of a pilot.",
            Some(Kind::Corporation) => "Type the name of a corporation.",
            Some(Kind::Alliance) => "Type the name of an alliance.",
            Some(Kind::Ship) => "Type the name of a ship.",
            Some(Kind::System) => "Type the name of a system, or what the map calls it.",
            Some(Kind::Station) => "Type the name of a station.",
        }
    }

    /// The same, in the empty field itself.
    pub(crate) fn placeholder(&self) -> &'static str {
        match self.open {
            None if self.for_fits && self.narrows() => "Ship",
            None if self.for_fits => "Pilot",
            None if self.pages().next().is_some() => "",
            None => "Pilot, corporation, alliance, ship or system",
            Some(_) => "Name",
        }
    }
}

/// One thing that is asked for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Part {
    /// `None` for anything that has a page.
    pub kind: Option<Kind>,
    /// Empty while there is none yet.
    pub name: String,
    /// There is a page already, which this narrows down: mostly by a ship or a place, so
    /// those are listed before the people.
    pub narrows: bool,
}

/// Finds the systems the map calls like something, with what it calls them.
pub(crate) type Mapped<'a> = dyn Fn(&str) -> Vec<(String, SystemHit)> + 'a;

impl Part {
    /// Whether EVE can know of more than the server does.
    pub(crate) fn asks_eve(&self) -> bool {
        self.kind.is_none_or(Kind::is_somebody)
    }

    /// Whether a page is of the kind asked for.
    fn fits(&self, page: &Page) -> bool {
        self.kind.is_none_or(|kind| page.kind == kind)
    }

    /// Whether a page is the very one that was typed.
    pub(crate) fn names(&self, page: &Page) -> bool {
        self.fits(page) && page.name.eq_ignore_ascii_case(&self.name)
    }

    /// The pages of who EVE found, next to the ships and places among what was `known`
    /// before, since EVE is only asked about people. Whoever is called exactly what was
    /// typed comes first, then pilots, since it is mostly them who are looked up; otherwise
    /// as the server has them.
    pub(crate) fn with_people(&self, known: &[Page], found: Vec<Subject>) -> Vec<Page> {
        let things = known.iter().filter(|page| !page.kind.is_somebody());
        let people = found.into_iter().map(Page::from);
        self.listed(people.chain(things.cloned()).collect())
    }

    /// What the server knows by that name, without asking EVE.
    pub(crate) fn known(&self, client: &Client, mapped: &Mapped<'_>) -> Vec<Page> {
        let people = || {
            let found = client.search_subjects(&self.name).unwrap_or_default();
            found.into_iter().map(Page::from).collect::<Vec<_>>()
        };
        let found = match self.kind {
            Some(kind) if kind.is_somebody() => people(),
            Some(kind) => self.things(kind, client, mapped),
            // All of them at once, so that the list is no later than its slowest answer.
            None => std::thread::scope(|scope| {
                let things = [Kind::Ship, Kind::Station]
                    .map(|kind| scope.spawn(move || self.things(kind, client, &|_| Vec::new())));
                let mut found = people();
                found.extend(self.things(Kind::System, client, mapped));
                for more in things {
                    found.extend(more.join().unwrap_or_default());
                }
                found
            }),
        };
        self.listed(found)
    }

    /// The ships, systems or stations the server has by that name.
    fn things(&self, kind: Kind, client: &Client, mapped: &Mapped<'_>) -> Vec<Page> {
        let name = &self.name;
        match kind {
            Kind::Ship => client
                .search_ships(name)
                .unwrap_or_default()
                .into_iter()
                .map(Page::from)
                .collect(),
            Kind::System => {
                let called = mapped(name).into_iter().map(|(alias, system)| Page {
                    beside: Some(alias),
                    ..Page::from(system)
                });
                let mut pages: Vec<Page> = called.collect();
                for system in client.search_systems(name).unwrap_or_default() {
                    if pages.iter().all(|page| page.id != system.id) {
                        pages.push(Page::from(system));
                    }
                }
                pages
            }
            Kind::Station => client
                .search_stations(name)
                .unwrap_or_default()
                .into_iter()
                .map(Page::from)
                .collect(),
            Kind::Pilot | Kind::Corporation | Kind::Alliance => Vec::new(),
        }
    }

    fn listed(&self, mut pages: Vec<Page>) -> Vec<Page> {
        let typed = self.name.to_lowercase();
        pages.retain(|page| self.fits(page));
        pages.sort_by_cached_key(|page| {
            let name = page.name.to_lowercase();
            let alias = page.beside.as_ref().map(|beside| beside.to_lowercase());
            let exact = name == typed || alias.as_ref() == Some(&typed);
            // The server ranks people itself; ships come by the alphabet alone.
            let starts = page.kind.is_somebody() || name.starts_with(&typed) || alias.is_some();
            // Called exactly what was typed, a ship or a place is meant sooner than the
            // pilot who took its name.
            let later = (exact || self.narrows) && page.kind.is_somebody();
            (!exact, later, page.kind, !starts)
        });
        if self.kind.is_none() {
            // Room for every kind: a dozen pilots would leave none for the ship that is meant.
            let mut had: HashMap<Kind, usize> = HashMap::new();
            pages.retain(|page| {
                let had = had.entry(page.kind).or_default();
                *had += 1;
                *had <= if page.kind == Kind::Pilot {
                    PILOTS
                } else {
                    OF_A_KIND
                }
            });
        }
        pages.truncate(LISTED);
        pages
    }
}

/// A page on zKillboard, as a row that opens it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Page {
    pub kind: Kind,
    pub id: i64,
    pub name: String,
    /// Said next to the name: a ticker, or what the map calls a system.
    pub beside: Option<String>,
    /// Said on the right, to tell two alike apart.
    pub detail: Option<String>,
    /// A station's type, for its picture.
    type_id: Option<i64>,
    /// A system's class and security, which it has in place of a picture.
    pub class: Option<(Option<i64>, f64)>,
}

impl Page {
    /// Its picture at CCP's image server.
    pub(crate) fn picture(&self) -> Option<(String, ImageFormat)> {
        let id = self.id;
        let (path, format) = match self.kind {
            Kind::Pilot => (format!("characters/{id}/portrait"), ImageFormat::Jpeg),
            Kind::Corporation => (format!("corporations/{id}/logo"), ImageFormat::Png),
            Kind::Alliance => (format!("alliances/{id}/logo"), ImageFormat::Png),
            Kind::Ship => (format!("types/{id}/icon"), ImageFormat::Png),
            Kind::Station => (format!("types/{}/icon", self.type_id?), ImageFormat::Png),
            Kind::System => return None,
        };
        Some((format!("https://images.evetech.net/{path}?size=64"), format))
    }

    fn new(kind: Kind, id: i64, name: String) -> Page {
        Page {
            kind,
            id,
            name,
            beside: None,
            detail: None,
            type_id: None,
            class: None,
        }
    }
}

impl From<Subject> for Page {
    fn from(subject: Subject) -> Page {
        let kind = match subject.kind {
            SubjectKind::Character => Kind::Pilot,
            SubjectKind::Corporation => Kind::Corporation,
            SubjectKind::Alliance => Kind::Alliance,
        };
        Page {
            beside: subject.ticker.map(|ticker| format!("[{ticker}]")),
            detail: subject.member_of,
            ..Page::new(kind, subject.id, subject.name)
        }
    }
}

impl From<ShipHit> for Page {
    fn from(ship: ShipHit) -> Page {
        Page {
            detail: Some(ship.group_name),
            ..Page::new(Kind::Ship, ship.id, ship.name)
        }
    }
}

impl From<SystemHit> for Page {
    fn from(system: SystemHit) -> Page {
        Page {
            detail: Some(system.region),
            class: Some((system.wormhole_class_id, system.security)),
            ..Page::new(Kind::System, system.id, system.name)
        }
    }
}

impl From<StationHit> for Page {
    fn from(station: StationHit) -> Page {
        Page {
            detail: Some(station.system_name),
            type_id: station.type_id,
            ..Page::new(Kind::Station, station.id, station.name)
        }
    }
}

/// What a system is part of, which zKillboard has a page for as well.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Around {
    Constellation,
    Region,
}

#[derive(serde::Deserialize)]
struct InConstellation {
    constellation_id: i64,
}

#[derive(serde::Deserialize)]
struct InRegion {
    region_id: i64,
}

/// zKillboard's page for the constellation or the region a system is in. EVE is asked
/// which that is: a system that was found does not say. `None` when it does not answer.
pub(crate) fn around(system_id: i64, around: Around) -> Option<String> {
    const ESI: &str = "https://esi.evetech.net/latest/universe";
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(10)))
        .user_agent(crate::USER_AGENT)
        .build()
        .new_agent();
    let mut system = agent
        .get(format!("{ESI}/systems/{system_id}/"))
        .call()
        .ok()?;
    let constellation = system.body_mut().read_json::<InConstellation>().ok()?;
    let constellation = constellation.constellation_id;
    if around == Around::Constellation {
        return Some(format!(
            "https://zkillboard.com/constellation/{constellation}/"
        ));
    }
    let mut part = agent
        .get(format!("{ESI}/constellations/{constellation}/"))
        .call()
        .ok()?;
    let region = part.body_mut().read_json::<InRegion>().ok()?.region_id;
    Some(format!("https://zkillboard.com/region/{region}/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(kind: Option<Kind>, name: &str) -> Part {
        Part {
            kind,
            name: name.into(),
            narrows: false,
        }
    }

    fn board(pills: Vec<Pill>) -> Board {
        Board {
            pills,
            ..Board::default()
        }
    }

    #[test]
    fn a_slash_starts_a_command_and_a_space_takes_it() {
        let read = |text| Typed::read(text, None);
        assert_eq!(read("/"), Typed::Word(""));
        assert_eq!(read("/zk"), Typed::Word("zk"));
        assert_eq!(read("/zkill"), Typed::Word("zkill"));
        assert_eq!(read("/zkill "), Typed::Taken(Command::Zkill, ""));
        assert_eq!(read("/ZKB anna b"), Typed::Taken(Command::Zkill, "anna b"));
        // Enough of it to mean nothing else will do.
        assert_eq!(read("/z anna"), Typed::Taken(Command::Zkill, "anna"));
        // The filters are for zKillboard only, and there a slash ends the name before it.
        assert_eq!(read("/ship loki"), Typed::Word("ship loki"));
        assert_eq!(read("anna /ship"), Typed::Name("anna /ship"));
        let empty = Board::default();
        let read = |text| Typed::read(text, Some(&empty));
        let ship = Command::Kind(Kind::Ship);
        assert_eq!(read("/ship loki"), Typed::Taken(ship, "loki"));
        assert_eq!(
            read("anna bell /ship lo"),
            Typed::Then("anna bell", "/ship lo")
        );
        assert_eq!(read("anna ship "), Typed::Name("anna ship"));
        // This may be a ship, a system, a station or solo.
        assert_eq!(read("/s loki"), Typed::Word("s loki"));
        assert_eq!(read("/ loki"), Typed::Word(" loki"));
    }

    #[test]
    fn what_is_typed_after_a_slash_is_completed() {
        let words = |word, board: &Board| -> Vec<_> {
            let like = Command::like(word, &Board::offered(Some(board)));
            like.into_iter().map(Command::word).collect()
        };
        let mut board = Board::default();
        assert_eq!(words("", &board).len(), 9);
        assert_eq!(words("s", &board), ["ship", "system", "station", "solo"]);
        assert_eq!(words("char", &board), ["pilot"]);
        // What is there already is not offered again.
        board.add(Pill::Page(ship(29990, "Loki")));
        board.add(Pill::Only(Only::Solo));
        assert_eq!(words("s", &board), ["system", "station"]);
        board.open = Some(Kind::System);
        assert_eq!(words("s", &board), ["station"]);
    }

    #[test]
    fn pills_are_taken_back_one_by_one() {
        let mut board = board(vec![Pill::Page(ship(1, "Loki"))]);
        board.add(Pill::Only(Only::Losses));
        board.add(Pill::Only(Only::Kills));
        assert_eq!(board.pills.len(), 2);
        board.open = Some(Kind::System);
        assert!(board.take_back());
        assert_eq!((board.open, board.pills.len()), (None, 2));
        assert!(board.take_back() && board.take_back());
        assert!(!board.take_back());
    }

    fn people() -> Vec<Subject> {
        serde_json::from_str(
            r#"[{"subject_type":"alliance","subject_id":3,"name":"Bells","ticker":"BELL","member_of":null},
                {"subject_type":"character","subject_id":1,"name":"Anna Bell","ticker":null,"member_of":"Bell Co"},
                {"subject_type":"corporation","subject_id":2,"name":"Bell Co","ticker":"BC","member_of":null}]"#,
        )
        .expect("reads")
    }

    #[test]
    fn pilots_are_listed_first_unless_another_is_the_very_one_typed() {
        let found = |kind, name| -> Vec<_> {
            let pages = part(kind, name).with_people(&[], people());
            pages.into_iter().map(|page| page.name).collect()
        };
        assert_eq!(found(None, "bell"), ["Anna Bell", "Bell Co", "Bells"]);
        assert_eq!(found(None, "bell co")[0], "Bell Co");
        assert_eq!(found(Some(Kind::Corporation), "bell"), ["Bell Co"]);
    }

    fn ship(id: i64, name: &str) -> Page {
        Page::from(ShipHit {
            id,
            name: name.into(),
            group_name: "Strategic Cruiser".into(),
        })
    }

    #[test]
    fn the_page_of_somebody_is_narrowed_down_by_the_rest() {
        let anna = || Pill::Page(part(None, "anna bell").with_people(&[], people()).remove(0));
        let loki = || Pill::Page(ship(29990, "Loki"));
        let losses = || Pill::Only(Only::Losses);
        let url = |pills| board(pills).url();
        let of = |path: &str| Some(format!("https://zkillboard.com/{path}"));
        assert_eq!(url(vec![anna()]), of("character/1/"));
        assert_eq!(url(vec![loki(), losses()]), of("ship/29990/losses/"));
        // Whichever was picked first.
        let all = of("character/1/losses/ship/29990/");
        assert_eq!(url(vec![anna(), loki(), losses()]), all);
        assert_eq!(url(vec![losses(), loki(), anna()]), all);
        // Losses are somebody's, or something's.
        assert_eq!(url(vec![losses()]), None);
    }

    #[test]
    fn a_ship_called_like_what_is_typed_comes_before_one_that_only_has_it_in_its_name() {
        let ask = part(Some(Kind::Ship), "rifter");
        let listed = ask.listed(vec![
            ship(1, "Alt Rifter"),
            ship(2, "Rifter X"),
            ship(3, "Rifter"),
        ]);
        let ids: Vec<_> = listed.iter().map(|page| page.id).collect();
        assert_eq!(ids, [3, 2, 1]);
        assert!(ask.names(&listed[0]));
        assert!(!ask.names(&listed[1]));
        // Asked for as anything it is the very one as well, as somebody it is not.
        assert!(part(None, "rifter").names(&listed[0]));
        assert!(!part(Some(Kind::Pilot), "rifter").names(&listed[0]));
    }

    #[test]
    fn every_kind_is_looked_for_at_once_and_has_its_room() {
        let mut found: Vec<Page> = (0..8)
            .map(|n| Page::new(Kind::Pilot, n, format!("Loki Fan {n}")))
            .collect();
        found.push(ship(29990, "Loki"));
        found.push(Page::new(Kind::Pilot, 99, "Loki".into()));
        let kinds = |ask: Part| -> Vec<_> {
            let listed = ask.listed(found.clone());
            listed.into_iter().map(|page| page.kind).collect()
        };
        // The very one typed leads, and the pilots leave room for the rest.
        // Before the pilot who took its name, too.
        assert_eq!(kinds(part(None, "loki"))[..2], [Kind::Ship, Kind::Pilot]);
        let some = kinds(part(None, "lok"));
        assert_eq!(some.len(), PILOTS + 1);
        assert_eq!(some.last(), Some(&Kind::Ship));
        // With somebody picked already, it is a ship or a place that is most likely meant.
        let narrowing = Part {
            narrows: true,
            ..part(None, "lok")
        };
        assert_eq!(kinds(narrowing)[0], Kind::Ship);
    }

    #[test]
    fn eve_adds_people_to_the_ships_and_places_already_known() {
        let ask = part(None, "bell");
        let known = vec![ship(1, "Bellicose")];
        let all = ask.with_people(&known, people());
        let names: Vec<_> = all.iter().map(|page| page.name.as_str()).collect();
        assert_eq!(names, ["Anna Bell", "Bell Co", "Bells", "Bellicose"]);
    }

    #[test]
    fn a_word_needs_no_slash_once_zkillboard_is_searched() {
        let words = |board: &Board, typed| -> Vec<_> {
            board.words(typed).into_iter().map(Command::word).collect()
        };
        let none: [&str; 0] = [];
        let mut board = Board::default();
        assert_eq!(words(&board, "lo"), ["losses"]);
        // Only those that are one by themselves, and only as the one word typed.
        assert_eq!(words(&board, "s"), ["solo"]);
        assert_eq!(words(&board, ""), none);
        assert_eq!(words(&board, "lo ki"), none);
        // Fittings are those of somebody or something.
        assert_eq!(words(&board, "fi"), none);
        board.add(Pill::Page(ship(29990, "Loki")));
        assert_eq!(words(&board, "f"), ["fittings"]);
        assert_eq!(words(&board, "fits"), ["fittings"]);
        board.open = Some(Kind::System);
        assert_eq!(words(&board, "lo"), none);
    }

    #[test]
    fn a_filter_is_switched_on_and_off() {
        let mut board = Board::default();
        board.toggle(Only::Losses);
        board.toggle(Only::Kills);
        assert_eq!(board.pills, [Pill::Only(Only::Kills)]);
        board.toggle(Only::Kills);
        assert_eq!(board.pills, []);
    }

    #[test]
    fn the_kills_have_one_address_whichever_was_picked_first() {
        let pilot = || Pill::Page(Page::new(Kind::Pilot, 1, "Anna Bell".into()));
        let loki = || Pill::Page(ship(29990, "Loki"));
        let first = board(vec![pilot(), loki()]).kills_url();
        assert_eq!(first, board(vec![loki(), pilot()]).kills_url());
        let address = "https://zkillboard.com/api/losses/characterID/1/shipTypeID/29990/";
        assert_eq!(first.as_deref(), Some(address));
    }

    #[test]
    fn the_kills_are_asked_for_with_what_was_fitted() {
        let anna = || Pill::Page(part(None, "anna bell").with_people(&[], people()).remove(0));
        let loki = || Pill::Page(ship(29990, "Loki"));
        let of = |path: &str| Some(format!("https://zkillboard.com/api/{path}"));
        let url = |pills| board(pills).kills_url();
        // What was lost shows how it was fitted, so that unless something else is asked.
        assert_eq!(
            url(vec![anna(), loki()]),
            of("losses/characterID/1/shipTypeID/29990/")
        );
        assert_eq!(
            url(vec![Pill::Only(Only::Solo), loki()]),
            of("solo/shipTypeID/29990/")
        );
        assert_eq!(url(vec![Pill::Only(Only::Losses)]), None);
    }
}
