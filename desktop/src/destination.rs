//! The little window a shortcut opens to fly somewhere: type a system, a station or a pilot
//! the map follows, pick with the arrow keys, and Enter makes it the destination in the game. Like the alias
//! dialog it takes the keyboard, since it is there to be typed into; on Wayland it is a
//! layer-shell surface with the keyboard to itself, elsewhere a focused pop-up window.

use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::input::{Input, InputEvent, InputState, MoveLeft, MoveRight};
use gpui_kit::prelude::FluentBuilder as _;
use std::sync::Arc;

use gpui_kit::component::Theme;
use gpui_kit::{
    AnyWindowHandle, App, AppContext, Bounds, Context, Div, Entity, FontWeight, Hsla, Image,
    ImageFormat, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, Render,
    ScrollHandle, StatefulInteractiveElement, Styled, Subscription, Svg, Window,
    WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div, img, point, px, size,
    svg,
};

use crate::api::Routing;
use crate::api::{Client, PilotHit, StationHit, SystemHit};
use crate::home::{Entrance, Leg, Mapped, Near, Shortcut, WayHome, Ways};
use crate::routing::Setting;
use crate::theme::HEADING;
use crate::ui::rpx;

const WIDTH: f32 = 620.0;
/// Room for the longest list: the window is see-through below a shorter one.
const HEIGHT: f32 = 920.0;
/// How much of that the longest list takes without a way spelled out under a row.
const LIST_HEIGHT: f32 = 720.0;
/// How many of each kind are listed: what fits without scrolling.
const SYSTEMS: usize = 4;
const MAPPED: usize = 3;
const PILOTS: usize = 3;
const NEAR: usize = 3;
const STATIONS: usize = 4;
/// How long typing has to rest before the server is asked.
const SETTLE: Duration = Duration::from_millis(120);

/// Somewhere the autopilot can be pointed at.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Target {
    System(SystemHit),
    Station(StationHit),
    /// A system the map draws, found by what the map calls it.
    Mapped(Mapped),
    /// One of the nearest places that have what was asked for.
    Near(Near),
    /// Wherever a pilot the map follows is right now.
    Pilot(PilotHit),
    /// The way home: where the gates end and the chain begins.
    Home(Entrance),
}

impl Target {
    /// What the game takes as a destination: the system's id, or the station's.
    pub(crate) fn id(&self) -> i64 {
        match self {
            Target::System(system) => system.id,
            Target::Station(station) => station.id,
            // Where the gates end on the way there; with no way known, the system itself.
            Target::Mapped(mapped) => mapped
                .way
                .as_ref()
                .map_or(mapped.system.id, |way| way.solar_system_id),
            // Where the gates end when holes follow; else the station that has it, or
            // the system.
            Target::Near(near) => match (&near.way, &near.station) {
                (Some(way), _) if way.holes > 0 => way.solar_system_id,
                (_, Some(station)) => station.id,
                (_, None) => near.system.id,
            },
            Target::Pilot(pilot) => pilot.system.id,
            Target::Home(entrance) => entrance.solar_system_id,
        }
    }

    /// What the autopilot ends up pointed at, by name: for a pilot, the system they are in.
    pub(crate) fn name(&self) -> &str {
        match self {
            Target::System(system) => &system.name,
            Target::Station(station) => &station.name,
            Target::Mapped(mapped) => mapped
                .way
                .as_ref()
                .map_or(&mapped.system.name, |way| &way.name),
            Target::Near(near) => match (&near.way, &near.station) {
                (Some(way), _) if way.holes > 0 => &way.name,
                (_, Some(station)) => &station.name,
                (_, None) => &near.system.name,
            },
            Target::Pilot(pilot) => &pilot.system.name,
            Target::Home(entrance) => &entrance.name,
        }
    }
}

/// What a destination does to the route that is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    /// It becomes the route.
    Replace,
    /// It goes on the end, as one more waypoint.
    Add,
}

/// What was picked, and what it does to the route.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Choice {
    pub target: Target,
    /// The systems to fly to first, in order, when the way goes through the map's holes.
    pub stops: Vec<(i64, String)>,
    pub route: Route,
    /// Whose autopilot: the character the dialog was on, `None` for everyone online.
    pub pilot: Option<String>,
}

/// How a hit was picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Picked {
    /// Enter, or a click: the destination of the character the dialog is on.
    One,
    /// Shift+Enter: the destination of everyone online.
    Everyone,
    /// Ctrl+Enter: one more stop on that character's route.
    Waypoint,
    /// Alt+Enter: straight there by gate, whatever shortcut the map has.
    Direct,
}

/// What the dialog was closed with: a choice, or `None` for Esc.
pub(crate) type Done = Box<dyn Fn(Option<Choice>, &mut App)>;

/// Works out the way home, off the main thread: it reads the map.
pub(crate) type FindHome = Arc<Ways>;

/// Whose autopilot is being set.
#[derive(Debug, Clone)]
pub(crate) struct Pilot {
    pub name: String,
    pub portrait: Option<Arc<Image>>,
}

/// Of the systems the map calls like `typed`, those whose alias starts with it, the one
/// called exactly that first. What a single letter finds: by name it would be half the map.
fn by_alias(mapped: Vec<Mapped>, typed: &str) -> Vec<Mapped> {
    let typed = typed.to_lowercase();
    let alias = |one: &Mapped| one.alias.as_deref().unwrap_or_default().to_lowercase();
    let mut found: Vec<Mapped> = mapped
        .into_iter()
        .filter(|one| alias(one).starts_with(&typed))
        .collect();
    found.sort_by_key(|one| alias(one) != typed);
    found
}

/// The whole way to a system, as far as it is known.
#[derive(Debug)]
enum Whole {
    Asked,
    None,
    Found(Vec<Leg>),
}

/// How the lines of a way are counted off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lines {
    /// A line for each stretch: so many jumps, or a hole.
    Stretches,
    /// A line for every jump, numbered.
    Jumps,
}

/// How much of the way to the selected row is spelled out under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spelled {
    No,
    /// Where the holes are taken, a line for each stretch.
    Stops,
    /// Every jump.
    Full,
}

/// How many jumps of a whole way show at once; the rest is scrolled to.
const ROUTE_LINES: f32 = 12.0;

/// The route settings listed to be changed.
#[derive(Debug, Default)]
struct Panel {
    /// `None` until they are read.
    routing: Option<Routing>,
    row: usize,
    /// Whether anything was changed, and the ways have to be worked out again.
    changed: bool,
}

/// Whether what is typed asks for the way home: `h`, `home`, or nothing yet, when home is
/// the one thing there is to offer.
fn asks_home(query: &str) -> bool {
    "home".starts_with(&query.trim().to_lowercase())
}

impl Target {
    /// The picture a row starts with, at CCP's image server: a station's type, a pilot's
    /// face. None for a system, which has its class instead.
    fn picture(&self) -> Option<(String, ImageFormat)> {
        match self {
            Target::Station(station) => station.type_id.map(|id| {
                (
                    format!("https://images.evetech.net/types/{id}/icon?size=64"),
                    ImageFormat::Png,
                )
            }),
            Target::Pilot(pilot) => Some((
                format!(
                    "https://images.evetech.net/characters/{}/portrait?size=64",
                    pilot.character_id
                ),
                ImageFormat::Jpeg,
            )),
            Target::System(_) | Target::Mapped(_) | Target::Near(_) | Target::Home(_) => None,
        }
    }

    /// The system a way through the map's holes may be shorter to. None for what already
    /// knows its way.
    fn system_id(&self) -> Option<i64> {
        match self {
            Target::System(system) => Some(system.id),
            Target::Station(station) => station.solar_system_id,
            Target::Pilot(pilot) => Some(pilot.system.id),
            Target::Mapped(_) | Target::Near(_) | Target::Home(_) => None,
        }
    }

    /// The logo of who holds the system a row is, where anyone does.
    fn logo(&self) -> Option<(String, ImageFormat)> {
        let (Target::System(system)
        | Target::Near(Near {
            system,
            station: None,
            ..
        })) = self
        else {
            return None;
        };
        let holder = system.sovereignty.as_ref()?;
        Some((holder.logo(), ImageFormat::Png))
    }

    /// The heading a row is listed under. Home needs none: it is the one row of its kind.
    fn section(&self) -> Option<String> {
        match self {
            Target::System(_) => Some("Systems".into()),
            Target::Mapped(_) => Some("On the map".into()),
            Target::Near(near) => Some(format!("Nearest  ·  {}", near.label)),
            Target::Pilot(_) => Some("Pilots".into()),
            Target::Station(_) => Some("Stations".into()),
            Target::Home(_) => None,
        }
    }
}

/// What a search found, before it is cut to what the list has room for.
#[derive(Debug, Default)]
struct Found {
    systems: Vec<SystemHit>,
    mapped: Vec<Mapped>,
    near: Vec<Near>,
    pilots: Vec<PilotHit>,
    stations: Vec<StationHit>,
}

/// Systems first, then the map's own, then the nearest of what was asked for, then pilots,
/// then stations; the nearest before them all when it was asked for by what it is. Each cut to what the
/// list has room for.
fn listed(found: Found) -> Vec<Target> {
    let systems = found.systems.into_iter().take(SYSTEMS).map(Target::System);
    let mapped = found.mapped.into_iter().take(MAPPED).map(Target::Mapped);
    let leads = found.near.first().is_some_and(|near| near.leads);
    let near = found.near.into_iter().take(NEAR).map(Target::Near);
    let pilots = found.pilots.into_iter().take(PILOTS).map(Target::Pilot);
    let stations = found
        .stations
        .into_iter()
        .take(STATIONS)
        .map(Target::Station);
    let (first, later) = if leads {
        (Some(near), None)
    } else {
        (None, Some(near))
    };
    first
        .into_iter()
        .flatten()
        .chain(systems)
        .chain(mapped)
        .chain(later.into_iter().flatten())
        .chain(pilots)
        .chain(stations)
        .collect()
}

/// The pilots named like `query`, those whose name starts with it first. Never `flying`:
/// nobody flies to where they are.
fn pilots_named(pilots: &[PilotHit], query: &str, flying: Option<&str>) -> Vec<PilotHit> {
    let query = query.trim().to_lowercase();
    let mut found: Vec<(bool, &PilotHit)> = pilots
        .iter()
        .filter(|pilot| flying.is_none_or(|name| !pilot.name.eq_ignore_ascii_case(name)))
        .filter_map(|pilot| {
            let name = pilot.name.to_lowercase();
            name.contains(&query)
                .then(|| (!name.starts_with(&query), pilot))
        })
        .collect();
    found.sort_by_key(|(inside, _)| *inside);
    found.into_iter().map(|(_, pilot)| pilot.clone()).collect()
}

/// The row `step` away from `selected` in a list of `len`, going round at either end.
fn stepped(selected: usize, step: isize, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let len = isize::try_from(len).unwrap_or(isize::MAX);
    let at = isize::try_from(selected).unwrap_or(0);
    usize::try_from((at + step).rem_euclid(len)).unwrap_or(0)
}

pub(crate) struct DestinationDialog {
    client: Client,
    /// The map whose pilots can be flown to, and whose route settings are gone by.
    map_id: Option<i64>,
    /// The characters the destination can go to, Tab going from one to the next; none
    /// known means everyone online.
    pilots: Vec<Pilot>,
    /// Which of them it is for.
    current: usize,
    /// The pilots the map follows who are online, read once when the dialog opens.
    on_map: Vec<PilotHit>,
    /// The pictures rows start with, by address: `None` while one is on its way, or was
    /// not to be had.
    pictures: HashMap<String, Option<Arc<Image>>>,
    find_home: FindHome,
    /// Counts the ways home asked for, as `asked` counts searches.
    home_asked: u64,
    input: Entity<InputState>,
    hits: Vec<Target>,
    /// The ways through the map's holes to what is listed, by system.
    shortcuts: HashMap<i64, Shortcut>,
    /// The way home, once it is worked out.
    home: Option<WayHome>,
    selected: usize,
    /// Whether the way to the selected row is spelled out under it.
    expanded: Spelled,
    /// The whole way to a system, once it is asked for: which system, and the way when it
    /// is worked out, `None` inside when there is none.
    route: Option<(i64, Whole)>,
    route_scroll: ScrollHandle,
    /// The route settings, while they are listed in place of what was found.
    settings: Option<Panel>,
    /// Counts the searches asked for, so an answer that comes back late is dropped.
    asked: u64,
    searching: bool,
    /// Enter pressed while a search was out: what to do with its first hit.
    waiting: Option<Picked>,
    /// The choice is made and the window is to go at the next frame.
    dismiss: bool,
    done: Option<Done>,
    _subscription: Subscription,
}

impl DestinationDialog {
    fn new(
        client: Client,
        map_id: Option<i64>,
        pilots: Vec<Pilot>,
        find_home: FindHome,
        done: Done,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("System, alias, station, pilot, or what you need nearby")
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        let subscription = cx.subscribe_in(&input, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.search(cx);
            }
        });
        let mut dialog = DestinationDialog {
            client,
            map_id,
            pilots,
            current: 0,
            on_map: Vec::new(),
            pictures: HashMap::new(),
            find_home,
            home_asked: 0,
            input,
            hits: Vec::new(),
            shortcuts: HashMap::new(),
            home: None,
            selected: 0,
            expanded: Spelled::No,
            route: None,
            route_scroll: ScrollHandle::new(),
            settings: None,
            asked: 0,
            searching: false,
            waiting: None,
            dismiss: false,
            done: Some(done),
            _subscription: subscription,
        };
        dialog.find_way_home(cx);
        if let Some(map_id) = map_id {
            dialog.read_pilots(map_id, cx);
        }
        dialog
    }

    /// Ask the map who is online and where. Someone who may not see that has no pilots to
    /// pick, and the rest of the search is as it was.
    fn read_pilots(&mut self, map_id: i64, cx: &mut Context<'_, Self>) {
        let client = self.client.clone();
        cx.spawn(async move |this, cx| {
            let pilots = cx
                .background_spawn(async move { client.pilots(map_id) })
                .await
                .unwrap_or_default();
            this.update(cx, |this, cx| {
                this.on_map = pilots;
                // A name may be typed already.
                this.search(cx);
            })
            .ok();
        })
        .detach();
    }

    fn pilot(&self) -> Option<&Pilot> {
        self.pilots.get(self.current)
    }

    /// Work out the way home for the character the dialog is on, which reads the map.
    fn find_way_home(&mut self, cx: &mut Context<'_, Self>) {
        self.home_asked += 1;
        let asked = self.home_asked;
        self.home = None;
        let find = Arc::clone(&self.find_home);
        let pilot = self.pilot().map(|pilot| pilot.name.clone());
        cx.spawn(async move |this, cx| {
            let home = cx
                .background_spawn(async move { find.home(pilot.as_deref()) })
                .await;
            this.update(cx, |this, cx| {
                if this.home_asked != asked {
                    return;
                }
                this.home = Some(home);
                // "home" may be typed already, and waiting on this.
                this.search(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Tab: the next character, or the one before. Home is somewhere else for each.
    fn cycle(&mut self, step: isize, cx: &mut Context<'_, Self>) {
        if self.pilots.len() < 2 {
            return;
        }
        self.current = stepped(self.current, step, self.pilots.len());
        self.find_way_home(cx);
        self.search(cx);
    }

    /// Ask the server for what is typed, once the typing rests.
    fn search(&mut self, cx: &mut Context<'_, Self>) {
        self.asked += 1;
        self.waiting = None;
        let asked = self.asked;
        let query = self.input.read(cx).value().trim().to_string();
        // The way home needs no answer from the server, so it is there at once.
        let home = match &self.home {
            Some(WayHome::Fly(entrance)) if asks_home(&query) => {
                Some(Target::Home(entrance.clone()))
            }
            _ => None,
        };
        // One letter is enough for an alias, which is often one digit, and for nothing else.
        let short = query.chars().count() < 2;
        if query.is_empty() {
            self.hits = home.into_iter().collect();
            self.selected = 0;
            self.searching = false;
            cx.notify();
            return;
        }
        // What is listed stays until the answer is in, so the list does not blink with every
        // letter. Only the way home comes and goes at once: it needs no answer.
        let had_home = matches!(self.hits.first(), Some(Target::Home(_)));
        if home.is_some() != had_home {
            let rest = self
                .hits
                .drain(..)
                .filter(|hit| !matches!(hit, Target::Home(_)));
            self.hits = home.iter().cloned().chain(rest).collect();
            self.selected = 0;
        }
        self.searching = true;
        cx.notify();
        let client = self.client.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            if this
                .read_with(cx, |this, _| this.asked != asked)
                .unwrap_or(true)
            {
                return;
            }
            let Ok((ways, flying, pilots)) = this.read_with(cx, |this, _| {
                let flying = this.pilot().map(|pilot| pilot.name.clone());
                let pilots = if short {
                    Vec::new()
                } else {
                    pilots_named(&this.on_map, &query, flying.as_deref())
                };
                (Arc::clone(&this.find_home), flying, pilots)
            }) else {
                return;
            };
            let (hits, shortcuts) = cx
                .background_spawn({
                    let query = query.clone();
                    async move {
                        let hits = if short {
                            listed(Found {
                                mapped: by_alias(ways.called(&query, flying.as_deref()), &query),
                                ..Found::default()
                            })
                        } else {
                            listed(Found {
                                systems: client.search_systems(&query).unwrap_or_default(),
                                mapped: ways.called(&query, flying.as_deref()),
                                near: ways.nearest(&query, flying.as_deref(), NEAR),
                                pilots,
                                // A server from before stations could be searched finds
                                // systems only.
                                stations: client.search_stations(&query).unwrap_or_default(),
                            })
                        };
                        let systems: Vec<i64> = hits.iter().filter_map(Target::system_id).collect();
                        let shortcuts = ways.shortcuts(&systems, flying.as_deref());
                        (hits, shortcuts)
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                if this.asked != asked {
                    return;
                }
                this.searching = false;
                this.hits = home.into_iter().chain(hits).collect();
                this.shortcuts = shortcuts;
                this.forget_route();
                this.fetch_pictures(cx);
                this.selected = 0;
                cx.notify();
                // Enter was pressed before the answer was in: it meant this list.
                if let Some(picked) = this.waiting.take()
                    && let Some(target) = this.hits.first().cloned()
                {
                    let choice = this.choice(target, picked);
                    this.finish(Some(choice), cx);
                    this.dismiss = true;
                }
            })
            .ok();
        })
        .detach();
    }

    /// Fetch the pictures of what is listed, once each. A row shows its icon until then.
    fn fetch_pictures(&mut self, cx: &mut Context<'_, Self>) {
        let pictures = self.hits.iter().filter_map(Target::picture);
        let logos = self.hits.iter().filter_map(Target::logo);
        // And of who holds each stop on a way through the map.
        let stops = self.shortcuts.values().flat_map(|shortcut| &shortcut.legs);
        let held = stops.filter_map(|leg| leg.system.as_ref()?.sovereignty.as_ref());
        let logos = logos.chain(held.map(|holder| (holder.logo(), ImageFormat::Png)));
        let wanted: Vec<_> = pictures.chain(logos).collect();
        for (url, format) in wanted {
            if self.pictures.contains_key(&url) {
                continue;
            }
            self.pictures.insert(url.clone(), None);
            let fetch = cx.background_spawn({
                let url = url.clone();
                async move {
                    // With a timeout, so a stalled download never holds a thread for good.
                    let agent = ureq::Agent::config_builder()
                        .timeout_global(Some(Duration::from_secs(10)))
                        .build()
                        .new_agent();
                    let mut response = agent.get(&url).call().ok()?;
                    let bytes = response.body_mut().read_to_vec().ok()?;
                    Some(Arc::new(Image::from_bytes(format, bytes)))
                }
            });
            cx.spawn(async move |this, cx| {
                if let Some(picture) = fetch.await {
                    this.update(cx, |this, cx| {
                        this.pictures.insert(url, Some(picture));
                        cx.notify();
                    })
                    .ok();
                }
            })
            .detach();
        }
    }

    /// The way through the map's holes to the row at `index`, where there is one.
    fn shortcut(&self, index: usize) -> Option<&Shortcut> {
        let id = self.hits.get(index)?.system_id()?;
        self.shortcuts.get(&id)
    }

    fn choice(&self, target: Target, picked: Picked) -> Choice {
        // A shortcut is this pilot's: everyone online is not where they are.
        let stops = match picked {
            Picked::Everyone | Picked::Direct => None,
            Picked::One | Picked::Waypoint => target
                .system_id()
                .and_then(|id| self.shortcuts.get(&id))
                .map(|shortcut| shortcut.stops.clone()),
        };
        Choice {
            target,
            stops: stops.unwrap_or_default(),
            route: match picked {
                Picked::Waypoint => Route::Add,
                Picked::One | Picked::Everyone | Picked::Direct => Route::Replace,
            },
            pilot: match picked {
                Picked::Everyone => None,
                Picked::One | Picked::Waypoint | Picked::Direct => {
                    self.pilot().map(|pilot| pilot.name.clone())
                }
            },
        }
    }

    fn choose(
        &mut self,
        index: usize,
        picked: Picked,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(target) = self.hits.get(index).cloned() else {
            return;
        };
        let choice = self.choice(target, picked);
        self.close(Some(choice), window, cx);
    }

    fn close(&mut self, choice: Option<Choice>, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.finish(choice, cx);
        window.remove_window();
    }

    fn finish(&mut self, choice: Option<Choice>, cx: &mut Context<'_, Self>) {
        if let Some(done) = self.done.take() {
            done(choice, cx);
        }
    }

    /// Right spells out the way to the selected row, left puts it away. They are caught
    /// as the input's own actions, before it moves in what is typed; where there is no way
    /// to show or to put away, they are left to it.
    fn spell_out(&mut self, cx: &mut Context<'_, Self>) {
        if self.settings.is_some() {
            cx.stop_propagation();
            return self.nudge(1, cx);
        }
        let stops = self.shortcut(self.selected).is_some();
        let to = self.hits.get(self.selected).and_then(Target::system_id);
        let next = match (self.expanded, to) {
            (Spelled::No, _) if stops => Spelled::Stops,
            (Spelled::No | Spelled::Stops, Some(_)) => Spelled::Full,
            _ => return,
        };
        cx.stop_propagation();
        self.expanded = next;
        if let (Spelled::Full, Some(to)) = (next, to) {
            self.find_route(to, cx);
        }
        cx.notify();
    }

    fn put_away(&mut self, cx: &mut Context<'_, Self>) {
        if self.settings.is_some() {
            cx.stop_propagation();
            return self.nudge(-1, cx);
        }
        let stops = self.shortcut(self.selected).is_some();
        let back = match self.expanded {
            Spelled::No => return,
            Spelled::Full if stops => Spelled::Stops,
            Spelled::Full | Spelled::Stops => Spelled::No,
        };
        cx.stop_propagation();
        self.expanded = back;
        cx.notify();
    }

    /// What is listed changed, or how routes are worked out: the whole way shown was for
    /// what was there before.
    fn forget_route(&mut self) {
        self.route = None;
        if self.expanded == Spelled::Full {
            self.expanded = Spelled::Stops;
        }
    }

    /// Work out the whole way to the system `to`, unless it is the one already asked for.
    fn find_route(&mut self, to: i64, cx: &mut Context<'_, Self>) {
        if self.route.as_ref().is_some_and(|(known, _)| *known == to) {
            return;
        }
        self.route = Some((to, Whole::Asked));
        self.route_scroll.set_offset(point(px(0.0), px(0.0)));
        let ways = Arc::clone(&self.find_home);
        let pilot = self.pilot().map(|pilot| pilot.name.clone());
        cx.spawn(async move |this, cx| {
            let legs = cx
                .background_spawn(async move { ways.route(to, pilot.as_deref()) })
                .await;
            this.update(cx, |this, cx| {
                if let Some((asked, found)) = &mut this.route
                    && *asked == to
                {
                    *found = legs.map_or(Whole::None, Whole::Found);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Scroll the whole way by one line, when it is spelled out and has more that way.
    fn scroll_route(&self, step: isize) -> bool {
        if self.expanded != Spelled::Full {
            return false;
        }
        let (at, most) = (self.route_scroll.offset(), self.route_scroll.max_offset());
        let top = self.route_scroll.top_item();
        let to = if step > 0 && at.y > -most.y {
            top + 1
        } else if step < 0 && at.y < px(0.0) {
            top.saturating_sub(1)
        } else {
            return false;
        };
        self.route_scroll.scroll_to_top_of_item(to);
        true
    }

    /// List the route settings in place of what was found, or put them away again.
    fn toggle_settings(&mut self, cx: &mut Context<'_, Self>) {
        if let Some(panel) = self.settings.take() {
            // What was found was found under the old settings.
            if let (true, Some(routing)) = (panel.changed, panel.routing) {
                self.find_home = Arc::new(self.find_home.under(routing));
                self.shortcuts.clear();
                self.forget_route();
                self.find_way_home(cx);
            }
            return cx.notify();
        }
        self.settings = Some(Panel::default());
        cx.notify();
        let ways = Arc::clone(&self.find_home);
        cx.spawn(async move |this, cx| {
            let routing = cx.background_spawn(async move { ways.routing() }).await;
            this.update(cx, |this, cx| {
                if let Some(panel) = &mut this.settings {
                    panel.routing = Some(routing);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Move the selected setting one step, and tell the server.
    fn nudge(&mut self, step: isize, cx: &mut Context<'_, Self>) {
        let Some(panel) = &mut self.settings else {
            return;
        };
        let Some(routing) = &mut panel.routing else {
            return;
        };
        let Some(setting) = Setting::listed(routing).get(panel.row).copied() else {
            return;
        };
        let Some(change) = setting.nudge(routing, step) else {
            return;
        };
        panel.changed = true;
        cx.notify();
        let (client, Some(map_id)) = (self.client.clone(), self.map_id) else {
            return;
        };
        // Kept here whatever comes of it: the ways go by what is set in front of the user.
        cx.background_spawn(async move { client.save_user_settings(map_id, &change) })
            .detach();
    }

    /// The keys while the settings are listed: they take them all.
    fn settings_key(&mut self, event: &KeyDownEvent, cx: &mut Context<'_, Self>) {
        cx.stop_propagation();
        let Some(panel) = &mut self.settings else {
            return;
        };
        let rows = panel
            .routing
            .as_ref()
            .map_or(0, |routing| Setting::listed(routing).len());
        match event.keystroke.key.as_str() {
            "escape" | "enter" => self.toggle_settings(cx),
            "," if event.keystroke.modifiers.control => self.toggle_settings(cx),
            "down" => panel.row = stepped(panel.row, 1, rows),
            "up" => panel.row = stepped(panel.row, -1, rows),
            _ => return,
        }
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.settings.is_some() {
            return self.settings_key(event, cx);
        }
        if event.keystroke.key == "," && event.keystroke.modifiers.control {
            cx.stop_propagation();
            return self.toggle_settings(cx);
        }
        let step = match event.keystroke.key.as_str() {
            "escape" => {
                cx.stop_propagation();
                return self.close(None, window, cx);
            }
            "enter" => {
                cx.stop_propagation();
                let keys = event.keystroke.modifiers;
                let picked = if keys.shift {
                    Picked::Everyone
                } else if keys.control {
                    Picked::Waypoint
                } else if keys.alt {
                    Picked::Direct
                } else {
                    Picked::One
                };
                // What is listed is still for what was typed before: wait for the answer.
                if self.searching {
                    self.waiting = Some(picked);
                    return;
                }
                return self.choose(self.selected, picked, window, cx);
            }
            "tab" => {
                cx.stop_propagation();
                let step = if event.keystroke.modifiers.shift {
                    -1
                } else {
                    1
                };
                return self.cycle(step, cx);
            }
            "down" => 1,
            "up" => -1,
            _ => return,
        };
        cx.stop_propagation();
        // A whole way that runs on is read to its end before the next row is turned to.
        if self.scroll_route(step) {
            return cx.notify();
        }
        self.selected = stepped(self.selected, step, self.hits.len());
        // The whole way was this row's: the next one starts with its stops.
        if self.expanded == Spelled::Full {
            self.expanded = Spelled::Stops;
        }
        cx.notify();
    }
}

const ROW: f32 = 34.0;
const HEADING_ROW: f32 = 24.0;

/// The line that names the kind of rows under it.
fn heading(label: &str, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_none()
        .items_end()
        .h(rpx(HEADING_ROW))
        .px(rpx(14.0))
        .pb(rpx(4.0))
        .font_family(HEADING)
        .text_size(rpx(10.5))
        .text_color(theme.muted_foreground.opacity(0.8))
        .child(label.to_uppercase())
}

fn icon(path: &'static str, size: f32, color: Hsla) -> Svg {
    svg()
        .path(path)
        .size(rpx(size))
        .flex_none()
        .text_color(color)
}

/// A key as the footer shows it.
fn keycap(theme: &Theme) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .h(rpx(18.0))
        .min_w(rpx(18.0))
        .px(rpx(4.0))
        .rounded(px(2.0))
        .border_1()
        .border_color(theme.foreground.opacity(0.16))
        .bg(theme.foreground.opacity(0.05))
        .font_family(HEADING)
        .text_size(rpx(11.0))
        .text_color(theme.foreground.opacity(0.8))
}

/// Keys and what they do, for the footer.
fn hint(keys: Vec<Div>, what: &'static str, theme: &Theme) -> Div {
    div()
        .flex()
        .items_center()
        .gap(rpx(4.0))
        .children(keys)
        .child(
            div()
                .ml(rpx(2.0))
                .text_size(rpx(11.5))
                .text_color(theme.muted_foreground)
                .child(what),
        )
}

fn jumps(n: usize, one: &str, many: &str) -> String {
    match n {
        1 => format!("1 {one}"),
        n => format!("{n} {many}"),
    }
}

/// The square a row starts with: a system's class, the picture of a station or a pilot
/// once it is in, or an icon for what else it is.
fn lead(target: &Target, picture: Option<Arc<Image>>, theme: &Theme) -> Div {
    if let Some(picture) = picture {
        return div()
            .flex_none()
            .flex()
            .justify_center()
            .w(rpx(30.0))
            .child(img(picture).size(rpx(24.0)).rounded(px(2.0)));
    }
    let (color, inside) = match target {
        Target::System(system)
        | Target::Mapped(Mapped { system, .. })
        | Target::Near(Near {
            system,
            station: None,
            ..
        }) => {
            let (label, color) =
                crate::theme::class_meta(system.wormhole_class_id, Some(system.security));
            (color, div().child(label).into_any_element())
        }
        Target::Near(near) => {
            let (_, color) = crate::theme::class_meta(None, Some(near.system.security));
            (
                color,
                icon("icons/building-2.svg", 13.0, color).into_any_element(),
            )
        }
        Target::Station(station) => {
            let (_, color) = crate::theme::class_meta(None, Some(station.security));
            (
                color,
                icon("icons/building-2.svg", 13.0, color).into_any_element(),
            )
        }
        Target::Pilot(pilot) => {
            let (_, color) = crate::theme::class_meta(
                pilot.system.wormhole_class_id,
                Some(pilot.system.security),
            );
            (
                color,
                icon("icons/user.svg", 13.0, color).into_any_element(),
            )
        }
        Target::Home(_) => (
            theme.primary,
            icon("icons/house.svg", 13.0, theme.primary).into_any_element(),
        ),
    };
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(rpx(30.0))
        .h(rpx(20.0))
        .rounded(px(2.0))
        .border_1()
        .border_color(color.opacity(0.35))
        .bg(color.opacity(0.12))
        .font_family(HEADING)
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(rpx(11.0))
        .text_color(color)
        .child(inside)
}

/// What a row says on the right: where it is, or how far.
fn detail(target: &Target, shortcut: Option<&Shortcut>) -> String {
    if let Some(shortcut) = shortcut {
        let far = match shortcut.by_gate {
            Some(by_gate) => format!(
                "{} instead of {by_gate}",
                jumps(shortcut.jumps, "jump", "jumps")
            ),
            None => jumps(shortcut.jumps, "jump", "jumps"),
        };
        return match shortcut.stops.first() {
            Some((_, entrance)) => format!("via {entrance}  ·  {far}"),
            None => format!("{far} through the hole here"),
        };
    }
    match target {
        // The region, and who holds the system where anyone does.
        Target::System(system) => match &system.sovereignty {
            Some(holder) => format!("{}  ·  {}", holder.name(), system.region),
            None => system.region.clone(),
        },
        Target::Mapped(mapped) => distance(
            mapped.way.as_ref(),
            mapped.from_here,
            "No way there on the map",
        ),
        Target::Near(near) => distance(near.way.as_ref(), near.from_here, "Here"),
        Target::Station(station) if station.is_trade_hub => {
            format!("Trade hub  ·  {}", station.system_name)
        }
        Target::Station(station) => station.system_name.clone(),
        Target::Pilot(pilot) => match &pilot.docked_at {
            Some(docked) => format!("{}  ·  {docked}", pilot.system.name),
            None => pilot.system.name.clone(),
        },
        Target::Home(entrance) => match entrance.holes {
            0 => jumps(entrance.gates, "jump", "jumps"),
            holes => format!(
                "{}  ·  {}",
                jumps(entrance.gates, "jump", "jumps"),
                jumps(holes, "hole", "holes")
            ),
        },
    }
}

/// How far a way is, as a row says it; `none` when there is no way to tell of.
fn distance(way: Option<&Entrance>, from_here: Option<usize>, none: &str) -> String {
    match (way, from_here) {
        (Some(way), _) if way.holes > 0 => format!(
            "via {}  ·  {}  ·  {}",
            way.name,
            jumps(way.gates, "jump", "jumps"),
            jumps(way.holes, "hole", "holes")
        ),
        (Some(way), _) => jumps(way.gates, "jump", "jumps"),
        (None, Some(n)) => format!("{} through the hole here", jumps(n, "jump", "jumps")),
        (None, None) => none.to_string(),
    }
}

/// What a row is called, with a quieter word beside it where one helps.
fn name(target: &Target, muted: Hsla) -> Div {
    match target {
        // Home, and in a quieter voice where the gates leave off for it.
        Target::Home(entrance) => div()
            .flex()
            .items_baseline()
            .gap(rpx(6.0))
            .child("Home")
            .when(entrance.holes > 0, |d| {
                d.child(div().text_color(muted.opacity(0.7)).child("via"))
            })
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(muted)
                    .child(entrance.name.clone()),
            ),
        // What the map calls it, and in a quieter voice what it is.
        Target::Mapped(mapped) => {
            let alias = mapped.alias.clone();
            div()
                .flex()
                .items_baseline()
                .gap(rpx(6.0))
                .children(alias.map(|alias| div().flex_none().child(alias)))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .when(mapped.alias.is_some(), |d| d.text_color(muted))
                        .child(mapped.system.name.clone()),
                )
        }
        // The pilot, and in a quieter voice whose they are.
        Target::Pilot(pilot) => div()
            .flex()
            .items_baseline()
            .gap(rpx(6.0))
            .child(div().min_w_0().truncate().child(pilot.name.clone()))
            .child(
                div()
                    .flex_none()
                    .text_size(rpx(11.5))
                    .text_color(muted)
                    .child(format!("[{}]", pilot.ticker)),
            ),
        // The station that has it and where it is; or the system and who holds it.
        Target::Near(near) => {
            let (called, beside) = match &near.station {
                Some(station) => {
                    let more = match near.more {
                        0 => String::new(),
                        n => format!("  +{n}"),
                    };
                    (station.name.clone(), format!("{}{more}", near.system.name))
                }
                None => (
                    near.system.name.clone(),
                    near.system
                        .sovereignty
                        .as_ref()
                        .map_or_else(|| near.system.region.clone(), |s| s.name().to_string()),
                ),
            };
            div()
                .flex()
                .items_baseline()
                .gap(rpx(6.0))
                .child(div().min_w_0().truncate().child(called))
                .child(
                    div()
                        .flex_none()
                        .text_size(rpx(11.5))
                        .text_color(muted)
                        .child(beside),
                )
        }
        other => div().truncate().child(other.name().to_string()),
    }
}

fn row(
    index: usize,
    target: &Target,
    (picture, logo): (Option<Arc<Image>>, Option<Arc<Image>>),
    shortcut: Option<&Shortcut>,
    selected: usize,
    theme: &Theme,
    cx: &mut Context<'_, DestinationDialog>,
) -> impl IntoElement + use<> {
    let muted = theme.muted_foreground;
    let detail = detail(target, shortcut);
    let name = name(target, muted);
    let chosen = index == selected;
    div()
        .id(("destination-hit", index))
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(rpx(10.0))
        .h(rpx(ROW))
        .px(rpx(12.0))
        .text_size(rpx(13.5))
        .text_color(theme.foreground.opacity(if chosen { 1.0 } else { 0.85 }))
        .when(chosen, |d| {
            d.bg(theme.primary.opacity(0.12)).child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(2.0))
                    .bg(theme.primary),
            )
        })
        .hover(|d| d.bg(theme.foreground.opacity(0.06)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.choose(index, Picked::One, window, cx);
            }),
        )
        .child(lead(target, picture, theme))
        .child(name.min_w_0().flex_1())
        .children(logo.map(|logo| img(logo).flex_none().size(rpx(16.0)).rounded(px(2.0))))
        .child(
            div()
                .flex_none()
                .max_w(rpx(280.0))
                .truncate()
                .text_size(rpx(11.5))
                .text_color(muted)
                .child(detail),
        )
        .when(chosen, |d| {
            d.child(icon("icons/corner-down-left.svg", 12.0, theme.primary))
        })
}

const STEP: f32 = 28.0;

/// The way to a row, under it: one line for each run of gates and each hole, top down,
/// each with how it is flown and what the system it ends in is.
fn steps(
    legs: &[Leg],
    lines: Lines,
    pictures: &HashMap<String, Option<Arc<Image>>>,
    theme: &Theme,
) -> Vec<Div> {
    let muted = theme.muted_foreground;
    let last = legs.len().saturating_sub(1);
    legs.iter()
        .enumerate()
        .map(|(index, leg)| {
            let color = if leg.hole { theme.primary } else { muted };
            let how = match (lines == Lines::Jumps, leg.hole) {
                // Every jump on its own line: which one it is, and how it is made.
                (true, true) => format!("{}  hole", index + 1),
                (true, false) => format!("{}  gate", index + 1),
                (false, true) => "hole".to_string(),
                (false, false) => jumps(leg.jumps, "jump", "jumps"),
            };
            let system = leg.system.as_ref();
            let (class, class_color) = system.map_or(("?", muted), |system| {
                crate::theme::class_meta(system.wormhole_class_id, Some(system.security))
            });
            let name = system.map_or_else(|| format!("system {}", leg.to), |s| s.name.clone());
            let holder = system.and_then(|system| system.sovereignty.as_ref());
            let logo = holder.and_then(|holder| pictures.get(&holder.logo()).cloned().flatten());
            let place = match (holder, system) {
                (Some(holder), Some(system)) => format!("{}  ·  {}", holder.name(), system.region),
                (None, Some(system)) => system.region.clone(),
                (_, None) => String::new(),
            };
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(rpx(8.0))
                .h(rpx(STEP))
                .pl(rpx(24.0))
                .pr(rpx(12.0))
                .bg(theme.primary.opacity(0.06))
                .when(index == last, |d| d.pb(rpx(4.0)))
                .text_size(rpx(12.5))
                // How it is flown, set against the line the steps hang on.
                .child(
                    div()
                        .flex_none()
                        .w(rpx(62.0))
                        .pl(rpx(10.0))
                        .h_full()
                        .flex()
                        .items_center()
                        .border_l_1()
                        .border_color(color.opacity(0.5))
                        .text_size(rpx(11.5))
                        .text_color(color)
                        .child(how),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(rpx(26.0))
                        .h(rpx(17.0))
                        .rounded(px(2.0))
                        .border_1()
                        .border_color(class_color.opacity(0.35))
                        .bg(class_color.opacity(0.12))
                        .font_family(HEADING)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(rpx(10.0))
                        .text_color(class_color)
                        .child(class),
                )
                .children(
                    leg.alias
                        .clone()
                        .map(|alias| div().flex_none().text_color(theme.foreground).child(alias)),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_color(if leg.alias.is_some() {
                            muted
                        } else {
                            theme.foreground.opacity(0.9)
                        })
                        .child(name),
                )
                .children(logo.map(|logo| img(logo).flex_none().size(rpx(14.0)).rounded(px(2.0))))
                .child(
                    div()
                        .flex_none()
                        .max_w(rpx(260.0))
                        .truncate()
                        .text_size(rpx(11.5))
                        .text_color(muted)
                        .child(place),
                )
        })
        .collect()
}

impl DestinationDialog {
    /// Every jump of the way to the selected row, in a list that scrolls when it is long.
    fn whole_way(&self, theme: &Theme) -> gpui_kit::AnyElement {
        let note = |text: &'static str| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(rpx(STEP))
                .pl(rpx(34.0))
                .bg(theme.primary.opacity(0.06))
                .text_size(rpx(12.0))
                .text_color(theme.muted_foreground)
                .child(text)
                .into_any_element()
        };
        match self.route.as_ref().map(|(_, found)| found) {
            None | Some(Whole::Asked) => note("Working out the route…"),
            Some(Whole::None) => note("No route from where this pilot is."),
            Some(Whole::Found(legs)) if legs.is_empty() => note("Already there."),
            Some(Whole::Found(legs)) => div()
                .id("destination-route")
                .flex()
                .flex_col()
                .flex_none()
                .max_h(rpx(STEP * ROUTE_LINES))
                .overflow_y_scroll()
                .track_scroll(&self.route_scroll)
                .children(steps(legs, Lines::Jumps, &self.pictures, theme))
                .into_any_element(),
        }
    }
}

const PROMPT: &str = "Type a system, an alias, a station or a pilot, or h for home.";

impl DestinationDialog {
    /// The line under the search when there is nothing to list, or something to add.
    fn status(&self, query: &str) -> Option<String> {
        let typed = query.trim().chars().count();
        // Why "home" has nothing to offer, when it was asked for and has not.
        let no_home = match &self.home {
            _ if typed == 0 || !asks_home(query) => None,
            None => Some("Working out the way home…".to_string()),
            Some(WayHome::Stay(why)) => Some(why.clone()),
            Some(WayHome::Fly(_)) => None,
        };
        if no_home.is_some() {
            no_home
        } else if typed < 2 && self.hits.is_empty() {
            Some(PROMPT.to_string())
        } else if typed < 2 {
            None
        } else if self.hits.is_empty() && self.searching {
            // The same line as before the second letter, so nothing blinks while it looks.
            Some(PROMPT.to_string())
        } else if self.hits.is_empty() {
            Some("Nothing by that name.".to_string())
        } else {
            None
        }
    }

    fn header(&self, theme: &Theme) -> Div {
        let more = self.pilots.len() > 1;
        let pilot = self.pilot().map_or_else(
            || div().child("Everyone online"),
            |pilot| {
                div()
                    .flex()
                    .items_center()
                    .gap(rpx(6.0))
                    .children(
                        pilot
                            .portrait
                            .clone()
                            .map(|portrait| img(portrait).size(rpx(20.0)).rounded(px(1.0))),
                    )
                    .child(pilot.name.clone())
                    .when(more, |d| d.child(keycap(theme).ml(rpx(2.0)).child("Tab")))
            },
        );
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(rpx(8.0))
            .h(rpx(46.0))
            .pl(rpx(14.0))
            .pr(rpx(12.0))
            .border_b_1()
            .border_color(theme.foreground.opacity(0.1))
            .child(icon("icons/search.svg", 16.0, theme.primary))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.input).appearance(false)),
            )
            .child(
                pilot
                    .flex_none()
                    .font_family(HEADING)
                    .text_size(rpx(12.0))
                    .text_color(theme.muted_foreground),
            )
    }

    fn footer(theme: &Theme) -> Div {
        let fg = theme.foreground.opacity(0.8);
        let enter = || keycap(theme).child(icon("icons/corner-down-left.svg", 11.0, fg));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(rpx(14.0))
            .h(rpx(32.0))
            .px(rpx(12.0))
            .border_t_1()
            .border_color(theme.foreground.opacity(0.1))
            .bg(theme.foreground.opacity(0.03))
            .child(hint(
                vec![
                    keycap(theme).child(icon("icons/arrow-up.svg", 11.0, fg)),
                    keycap(theme).child(icon("icons/arrow-down.svg", 11.0, fg)),
                ],
                "Pick",
                theme,
            ))
            .child(hint(vec![enter()], "Set", theme))
            .child(hint(
                vec![keycap(theme).child("Shift"), enter()],
                "Everyone",
                theme,
            ))
            .child(hint(
                vec![keycap(theme).child("Ctrl"), enter()],
                "Waypoint",
                theme,
            ))
            .child(hint(
                vec![keycap(theme).child("Alt"), enter()],
                "By gate",
                theme,
            ))
            .child(hint(
                vec![keycap(theme).child(icon("icons/arrow-right.svg", 11.0, fg))],
                "Route",
                theme,
            ))
            .child(hint(
                vec![keycap(theme).child("Ctrl"), keycap(theme).child(",")],
                "Settings",
                theme,
            ))
            .child(
                hint(vec![keycap(theme).child("Esc")], "Close", theme)
                    .ml_auto()
                    .flex_none(),
            )
    }
}

/// One route setting: what it is, and what it is set to between the arrows that change it.
fn setting_row(
    setting: Setting,
    routing: &Routing,
    (index, selected): (usize, usize),
    theme: &Theme,
) -> Div {
    let chosen = index == selected;
    let muted = theme.muted_foreground;
    let (value, meaning) = setting.value(routing);
    let arrow = |path| {
        icon(
            path,
            11.0,
            if chosen {
                theme.primary
            } else {
                muted.opacity(0.4)
            },
        )
    };
    div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(rpx(10.0))
        .h(rpx(ROW))
        .px(rpx(14.0))
        .text_size(rpx(13.5))
        .text_color(theme.foreground.opacity(if chosen { 1.0 } else { 0.85 }))
        .when(chosen, |d| {
            d.bg(theme.primary.opacity(0.12)).child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(2.0))
                    .bg(theme.primary),
            )
        })
        .child(div().flex_1().min_w_0().truncate().child(setting.label()))
        .child(
            div()
                .flex_none()
                .text_size(rpx(11.5))
                .text_color(muted)
                .child(meaning),
        )
        .child(arrow("icons/arrow-left.svg"))
        .child(
            div()
                .flex_none()
                .w(rpx(120.0))
                .flex()
                .justify_center()
                .font_family(HEADING)
                .font_weight(FontWeight::MEDIUM)
                .child(value),
        )
        .child(arrow("icons/arrow-right.svg"))
}

impl DestinationDialog {
    /// The route settings, listed in place of what was found.
    fn settings_rows(panel: &Panel, theme: &Theme) -> Vec<gpui_kit::AnyElement> {
        let mut rows = vec![heading("Route settings", theme).into_any_element()];
        match &panel.routing {
            Some(routing) => {
                let listed = Setting::listed(routing);
                let lines = listed.into_iter().enumerate().map(|(index, setting)| {
                    setting_row(setting, routing, (index, panel.row), theme).into_any_element()
                });
                rows.extend(lines);
            }
            None => rows.push(
                div()
                    .flex()
                    .items_center()
                    .h(rpx(ROW))
                    .px(rpx(14.0))
                    .text_size(rpx(12.5))
                    .text_color(theme.muted_foreground)
                    .child("Reading them…")
                    .into_any_element(),
            ),
        }
        rows
    }

    fn settings_footer(theme: &Theme) -> Div {
        let fg = theme.foreground.opacity(0.8);
        let key = |path| keycap(theme).child(icon(path, 11.0, fg));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(rpx(14.0))
            .h(rpx(32.0))
            .px(rpx(12.0))
            .border_t_1()
            .border_color(theme.foreground.opacity(0.1))
            .bg(theme.foreground.opacity(0.03))
            .child(hint(
                vec![key("icons/arrow-up.svg"), key("icons/arrow-down.svg")],
                "Pick",
                theme,
            ))
            .child(hint(
                vec![key("icons/arrow-left.svg"), key("icons/arrow-right.svg")],
                "Change",
                theme,
            ))
            .child(
                hint(vec![keycap(theme).child("Esc")], "Back", theme)
                    .ml_auto()
                    .flex_none(),
            )
    }
}

impl Render for DestinationDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        if self.dismiss {
            window.remove_window();
        }
        let theme = cx.theme().clone();
        let query = self.input.read(cx).value().to_string();
        let status = self.status(&query);
        let selected = self.selected;
        let hits = self.hits.clone();
        // A heading wherever the kind of row changes, so stations do not run on from systems.
        let mut rows = Vec::with_capacity(hits.len() + 4);
        let mut section = None;
        for (index, target) in hits.iter().enumerate() {
            if target.section() != section {
                section = target.section();
                if let Some(label) = &section {
                    // A line over every heading but the one the list starts with.
                    let heading = heading(label, &theme).when(index > 0, |d| {
                        d.mt(rpx(4.0))
                            .border_t_1()
                            .border_color(theme.foreground.opacity(0.08))
                    });
                    rows.push(heading.into_any_element());
                }
            }
            let fetched = |picture: Option<(String, ImageFormat)>| {
                picture.and_then(|(url, _)| self.pictures.get(&url).cloned().flatten())
            };
            let pictures = (fetched(target.picture()), fetched(target.logo()));
            let shortcut = self.shortcut(index);
            rows.push(
                row(index, target, pictures, shortcut, selected, &theme, cx).into_any_element(),
            );
            if index != selected {
                continue;
            }
            match (self.expanded, shortcut) {
                (Spelled::Stops, Some(shortcut)) => {
                    let steps = steps(&shortcut.legs, Lines::Stretches, &self.pictures, &theme);
                    rows.extend(steps.into_iter().map(IntoElement::into_any_element));
                }
                (Spelled::Full, _) => rows.push(self.whole_way(&theme).into_any_element()),
                _ => {}
            }
        }
        // As the window was sized when it was opened.
        let scale = f32::from(cx.theme().font_size) / crate::ui::BASE_FONT;
        // The settings take the place of what was found while they are listed.
        let listing = self.settings.as_ref();
        let (rows, status, footer) = match listing {
            Some(panel) => (
                Self::settings_rows(panel, &theme),
                None,
                Self::settings_footer(&theme),
            ),
            None => (rows, status, Self::footer(&theme)),
        };
        let panel = div()
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .border_1()
            .border_color(theme.primary.opacity(0.45))
            .shadow_lg()
            .text_color(theme.foreground)
            .font_family(crate::theme::UI)
            // A click on the panel is not one beside it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(crate::ui::top_line(&theme))
            .child(self.header(&theme))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .py(rpx(4.0))
                    .children(rows)
                    .children(status.map(|status| {
                        div()
                            .flex()
                            .items_center()
                            .h(rpx(ROW))
                            .px(rpx(14.0))
                            .text_size(rpx(12.5))
                            .text_color(theme.muted_foreground)
                            .child(status)
                    })),
            )
            .child(footer);
        // The window is as tall as the longest list and see-through; the panel is as tall
        // as what it lists. A click beside it closes, as Esc does.
        div()
            .size_full()
            // The window is centred, and taller than a plain list by the room for a way
            // spelled out: half of that above keeps the search where it would sit without.
            .pt(px((HEIGHT - LIST_HEIGHT) / 2.0 * scale))
            .capture_key_down(cx.listener(Self::key))
            .capture_action(cx.listener(|this, _: &MoveRight, _, cx| this.spell_out(cx)))
            .capture_action(cx.listener(|this, _: &MoveLeft, _, cx| this.put_away(cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close(None, window, cx)),
            )
            .child(panel)
    }
}

/// What the dialog is built from, held so that whichever window opens can take it.
type Parts =
    std::rc::Rc<std::cell::RefCell<Option<(Client, Option<i64>, Vec<Pilot>, FindHome, Done)>>>;

/// Open the dialog for the autopilot of the first of `pilots`; Tab goes on to the others.
/// `map_id` is the map whose pilots can be flown to. `done` hears how it was closed.
pub(crate) fn open(
    client: Client,
    map_id: Option<i64>,
    pilots: Vec<Pilot>,
    find_home: FindHome,
    done: Done,
    cx: &mut App,
) -> anyhow::Result<AnyWindowHandle> {
    // Grown with the text size set for the main window.
    let scale = f32::from(cx.theme().font_size) / crate::ui::BASE_FONT;
    let size = size(px(WIDTH * scale), px(HEIGHT * scale));
    let display = cx.primary_display().map_or_else(
        || {
            Bounds::new(
                point(px(0.0), px(0.0)),
                gpui_kit::size(px(1920.0), px(1080.0)),
            )
        },
        |d| d.bounds(),
    );
    let options = |kind| WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered_at(
            display.center(),
            size,
        ))),
        titlebar: None,
        window_background: WindowBackgroundAppearance::Transparent,
        focus: true,
        kind,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        app_id: Some("wormholesystems-destination".into()),
        ..Default::default()
    };
    // Opened with GPUI's own `open_window`, as the overlay's popups are: the kit's root
    // paints the whole window, and this one is see-through around its panel.
    // Only one of the two windows below is ever built, but each wants the parts for itself.
    let parts = std::rc::Rc::new(std::cell::RefCell::new(Some((
        client, map_id, pilots, find_home, done,
    ))));
    let build = |parts: Parts| {
        move |window: &mut Window, cx: &mut App| {
            let (client, map_id, pilots, find_home, done) =
                parts.borrow_mut().take().expect("built once");
            cx.new(|cx| DestinationDialog::new(client, map_id, pilots, find_home, done, window, cx))
        }
    };

    #[cfg(target_os = "linux")]
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        use gpui_kit::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
        let layer = WindowKind::LayerShell(LayerShellOptions {
            namespace: "wormholesystems-destination".into(),
            layer: Layer::Overlay,
            // No edge: the compositor centres it.
            anchor: Anchor::empty(),
            exclusive_zone: None,
            exclusive_edge: None,
            margin: None,
            keyboard_interactivity: KeyboardInteractivity::Exclusive,
        });
        if let Ok(handle) = cx.open_window(options(layer), build(std::rc::Rc::clone(&parts))) {
            return Ok(handle.into());
        }
    }

    let handle = cx.open_window(options(WindowKind::PopUp), build(parts))?;
    Ok(handle.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn system(id: i64, name: &str) -> SystemHit {
        SystemHit {
            id,
            name: name.into(),
            security: 0.9,
            wormhole_class_id: None,
            region: "The Forge".into(),
            sovereignty: None,
        }
    }

    fn station(id: i64, name: &str) -> StationHit {
        StationHit {
            id,
            name: name.into(),
            type_id: Some(1529),
            solar_system_id: Some(1),
            is_trade_hub: false,
            system_name: "Jita".into(),
            security: 0.9,
        }
    }

    fn pilot(name: &str, system_id: i64) -> PilotHit {
        PilotHit {
            character_id: 1,
            name: name.into(),
            ticker: "TEST".into(),
            system: system(system_id, "Amarr"),
            docked_at: None,
        }
    }

    fn mapped(id: i64, alias: &str) -> Mapped {
        Mapped {
            alias: Some(alias.into()),
            system: system(id, "J100001"),
            way: Some(Entrance {
                solar_system_id: 7,
                name: "Urlen".into(),
                home: "J100001".into(),
                gates: 2,
                holes: 1,
            }),
            from_here: None,
        }
    }

    #[test]
    fn lists_each_kind_in_its_place_and_cuts_each() {
        let hits = listed(Found {
            systems: (0..20).map(|i| system(i, "Sys")).collect(),
            mapped: (30..40).map(|i| mapped(i, "C3a")).collect(),
            near: (40..50).map(|i| near(i, None)).collect(),
            pilots: (50..60).map(|i| pilot("Pilot", i)).collect(),
            stations: (100..120).map(|i| station(i, "Station")).collect(),
        });
        assert_eq!(hits.len(), SYSTEMS + MAPPED + NEAR + PILOTS + STATIONS);
        assert!(matches!(hits[SYSTEMS - 1], Target::System(_)));
        assert!(matches!(hits[SYSTEMS], Target::Mapped(_)));
        assert!(matches!(hits[SYSTEMS + MAPPED], Target::Near(_)));
        assert_eq!(hits[SYSTEMS + MAPPED + NEAR].id(), 50);
        assert_eq!(hits[SYSTEMS + MAPPED + NEAR + PILOTS].id(), 100);
    }

    #[test]
    fn what_was_asked_for_by_what_it_is_comes_first() {
        let mut asked = near(40, None);
        asked.leads = true;
        let hits = listed(Found {
            systems: vec![system(1, "Sys")],
            near: vec![asked],
            ..Found::default()
        });
        assert!(matches!(hits[0], Target::Near(_)));
    }

    fn near(id: i64, station: Option<i64>) -> Near {
        Near {
            label: "Repair Facilities".into(),
            leads: false,
            system: system(id, "Urlen"),
            station: station.map(|id| crate::near::StationRef {
                id,
                name: "Urlen II - Repair".into(),
                solar_system_id: 7,
            }),
            more: 0,
            way: Some(Entrance {
                solar_system_id: id,
                name: "Urlen".into(),
                home: "Urlen".into(),
                gates: 2,
                holes: 0,
            }),
            from_here: None,
        }
    }

    #[test]
    fn the_nearest_is_flown_to_by_station_unless_holes_lie_between() {
        let by_gate = Target::Near(near(7, Some(60)));
        assert_eq!((by_gate.id(), by_gate.name()), (60, "Urlen II - Repair"));
        assert_eq!(detail(&by_gate, None), "2 jumps");
        let mut down_a_hole = near(7, Some(60));
        down_a_hole.way = Some(Entrance {
            solar_system_id: 3,
            name: "Perimeter".into(),
            home: "Urlen".into(),
            gates: 1,
            holes: 2,
        });
        let down_a_hole = Target::Near(down_a_hole);
        assert_eq!((down_a_hole.id(), down_a_hole.name()), (3, "Perimeter"));
        let mut here = near(7, None);
        here.way = None;
        assert_eq!(detail(&Target::Near(here), None), "Here");
    }

    #[test]
    fn a_mapped_system_is_flown_to_where_the_gates_end() {
        let target = Target::Mapped(mapped(31, "C3a"));
        assert_eq!(target.id(), 7);
        assert_eq!(target.name(), "Urlen");
        let no_way = Target::Mapped(Mapped {
            way: None,
            ..mapped(31, "C3a")
        });
        assert_eq!(no_way.id(), 31);
    }

    #[test]
    fn a_pilot_is_found_by_any_part_of_the_name_and_leads_to_their_system() {
        let on_map = [
            pilot("Anna Bell", 1),
            pilot("Bella Donna", 2),
            pilot("Carl", 3),
        ];
        let found = pilots_named(&on_map, "bel", None);
        let names: Vec<_> = found.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Bella Donna", "Anna Bell"]);
        assert_eq!(Target::Pilot(found[0].clone()).id(), 2);
        assert_eq!(Target::Pilot(found[0].clone()).name(), "Amarr");
    }

    #[test]
    fn nobody_is_offered_the_way_to_themselves() {
        let on_map = [pilot("Anna Bell", 1), pilot("Bella Donna", 2)];
        let found = pilots_named(&on_map, "bel", Some("bella donna"));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "Anna Bell");
    }

    #[test]
    fn the_selection_goes_round_at_either_end() {
        assert_eq!(stepped(0, 1, 3), 1);
        assert_eq!(stepped(2, 1, 3), 0);
        assert_eq!(stepped(0, -1, 3), 2);
        assert_eq!(stepped(0, 1, 0), 0);
        assert_eq!(stepped(5, -1, 0), 0);
    }
}
