//! The little window a shortcut opens to fly somewhere: type a system or a station, pick it
//! with the arrow keys, and Enter makes it the destination in the game. Like the alias
//! dialog it takes the keyboard, since it is there to be typed into; on Wayland it is a
//! layer-shell surface with the keyboard to itself, elsewhere a focused pop-up window.

use std::time::Duration;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use std::sync::Arc;

use gpui_kit::component::Theme;
use gpui_kit::{
    AnyWindowHandle, App, AppContext, Bounds, Context, Div, Entity, FontWeight, Hsla, Image,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, Render, Styled,
    Subscription, Svg, Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions,
    div, img, point, px, size, svg,
};

use crate::api::{Client, StationHit, SystemHit};
use crate::home::{Entrance, WayHome};
use crate::theme::HEADING;
use crate::ui::rpx;

const WIDTH: f32 = 620.0;
/// Room for the longest list: the window is see-through below a shorter one.
const HEIGHT: f32 = 500.0;
/// How many of each kind are listed: what fits without scrolling.
const SYSTEMS: usize = 5;
const STATIONS: usize = 6;
/// How long typing has to rest before the server is asked.
const SETTLE: Duration = Duration::from_millis(120);

/// Somewhere the autopilot can be pointed at.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Target {
    System(SystemHit),
    Station(StationHit),
    /// The way home: where the gates end and the chain begins.
    Home(Entrance),
}

impl Target {
    /// What the game takes as a destination: the system's id, or the station's.
    pub(crate) fn id(&self) -> i64 {
        match self {
            Target::System(system) => system.id,
            Target::Station(station) => station.id,
            Target::Home(entrance) => entrance.solar_system_id,
        }
    }

    pub(crate) fn name(&self) -> &str {
        match self {
            Target::System(system) => &system.name,
            Target::Station(station) => &station.name,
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
}

/// What the dialog was closed with: a choice, or `None` for Esc.
pub(crate) type Done = Box<dyn Fn(Option<Choice>, &mut App)>;

/// Works out the way home, off the main thread: it reads the map.
pub(crate) type FindHome = Arc<dyn Fn(Option<&str>) -> WayHome + Send + Sync>;

/// Whose autopilot is being set.
#[derive(Debug, Clone)]
pub(crate) struct Pilot {
    pub name: String,
    pub portrait: Option<Arc<Image>>,
}

/// Whether what is typed asks for the way home: `h`, `home`, or nothing yet, when home is
/// the one thing there is to offer.
fn asks_home(query: &str) -> bool {
    "home".starts_with(&query.trim().to_lowercase())
}

/// Systems first, then stations, each cut to what the list has room for.
fn listed(systems: Vec<SystemHit>, stations: Vec<StationHit>) -> Vec<Target> {
    systems
        .into_iter()
        .take(SYSTEMS)
        .map(Target::System)
        .chain(stations.into_iter().take(STATIONS).map(Target::Station))
        .collect()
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
    /// The characters the destination can go to, Tab going from one to the next; none
    /// known means everyone online.
    pilots: Vec<Pilot>,
    /// Which of them it is for.
    current: usize,
    find_home: FindHome,
    /// Counts the ways home asked for, as `asked` counts searches.
    home_asked: u64,
    input: Entity<InputState>,
    hits: Vec<Target>,
    /// The way home, once it is worked out.
    home: Option<WayHome>,
    selected: usize,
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
        pilots: Vec<Pilot>,
        find_home: FindHome,
        done: Done,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("System or station"));
        input.update(cx, |input, cx| input.focus(window, cx));
        let subscription = cx.subscribe_in(&input, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.search(cx);
            }
        });
        let mut dialog = DestinationDialog {
            client,
            pilots,
            current: 0,
            find_home,
            home_asked: 0,
            input,
            hits: Vec::new(),
            home: None,
            selected: 0,
            asked: 0,
            searching: false,
            waiting: None,
            dismiss: false,
            done: Some(done),
            _subscription: subscription,
        };
        dialog.find_way_home(cx);
        dialog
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
                .background_spawn(async move { find(pilot.as_deref()) })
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
        if query.chars().count() < 2 {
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
            let found = cx
                .background_spawn(async move {
                    let systems = client.search_systems(&query);
                    // A server from before stations could be searched finds systems only.
                    let stations = client.search_stations(&query).unwrap_or_default();
                    systems.map(|systems| listed(systems, stations))
                })
                .await;
            this.update(cx, |this, cx| {
                if this.asked != asked {
                    return;
                }
                this.searching = false;
                this.hits = home.into_iter().chain(found.unwrap_or_default()).collect();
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

    fn choice(&self, target: Target, picked: Picked) -> Choice {
        Choice {
            target,
            route: match picked {
                Picked::Waypoint => Route::Add,
                Picked::One | Picked::Everyone => Route::Replace,
            },
            pilot: match picked {
                Picked::Everyone => None,
                Picked::One | Picked::Waypoint => self.pilot().map(|pilot| pilot.name.clone()),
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

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<'_, Self>) {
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
        self.selected = stepped(self.selected, step, self.hits.len());
        cx.notify();
    }
}

const ROW: f32 = 34.0;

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

/// The square a row starts with: a system's class, or an icon for what else it is.
fn lead(target: &Target, theme: &Theme) -> Div {
    let (color, inside) = match target {
        Target::System(system) => {
            let (label, color) =
                crate::theme::class_meta(system.wormhole_class_id, Some(system.security));
            (color, div().child(label).into_any_element())
        }
        Target::Station(station) => {
            let (_, color) = crate::theme::class_meta(None, Some(station.security));
            (
                color,
                icon("icons/building-2.svg", 13.0, color).into_any_element(),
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

fn row(
    index: usize,
    target: &Target,
    selected: usize,
    theme: &Theme,
    cx: &mut Context<'_, DestinationDialog>,
) -> impl IntoElement + use<> {
    let muted = theme.muted_foreground;
    let detail = match target {
        Target::System(system) => system.region.clone(),
        Target::Station(station) => station.system_name.clone(),
        Target::Home(entrance) => match entrance.holes {
            0 => jumps(entrance.gates, "jump", "jumps"),
            holes => format!(
                "{}  ·  {}",
                jumps(entrance.gates, "jump", "jumps"),
                jumps(holes, "hole", "holes")
            ),
        },
    };
    let name = match target {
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
        other => div().truncate().child(other.name().to_string()),
    };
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
        .child(lead(target, theme))
        .child(name.min_w_0().flex_1())
        .child(
            div()
                .flex_none()
                .max_w(rpx(220.0))
                .truncate()
                .text_size(rpx(11.5))
                .text_color(muted)
                .child(detail),
        )
        .when(chosen, |d| {
            d.child(icon("icons/corner-down-left.svg", 12.0, theme.primary))
        })
}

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
            Some("Type a system or a station, or h for home.".to_string())
        } else if typed < 2 {
            None
        } else if self.hits.is_empty() && self.searching {
            // The same line as before the second letter, so nothing blinks while it looks.
            Some("Type a system or a station, or h for home.".to_string())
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
            .child(
                hint(vec![keycap(theme).child("Esc")], "Close", theme)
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
        let rows: Vec<_> = hits
            .iter()
            .enumerate()
            .map(|(index, target)| row(index, target, selected, &theme, cx))
            .collect();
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
            .child(Self::footer(&theme));
        // The window is as tall as the longest list and see-through; the panel is as tall
        // as what it lists. A click beside it closes, as Esc does.
        div()
            .size_full()
            .capture_key_down(cx.listener(Self::key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close(None, window, cx)),
            )
            .child(panel)
    }
}

/// What the dialog is built from, held so that whichever window opens can take it.
type Parts = std::rc::Rc<std::cell::RefCell<Option<(Client, Vec<Pilot>, FindHome, Done)>>>;

/// Open the dialog for the autopilot of the first of `pilots`; Tab goes on to the others. `done` hears how it was closed.
pub(crate) fn open(
    client: Client,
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
        client, pilots, find_home, done,
    ))));
    let build = |parts: Parts| {
        move |window: &mut Window, cx: &mut App| {
            let (client, pilots, find_home, done) = parts.borrow_mut().take().expect("built once");
            cx.new(|cx| DestinationDialog::new(client, pilots, find_home, done, window, cx))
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
        }
    }

    fn station(id: i64, name: &str) -> StationHit {
        StationHit {
            id,
            name: name.into(),
            system_name: "Jita".into(),
            security: 0.9,
        }
    }

    #[test]
    fn lists_systems_before_stations_and_cuts_both() {
        let systems = (0..20).map(|i| system(i, "Sys")).collect();
        let stations = (100..120).map(|i| station(i, "Station")).collect();
        let hits = listed(systems, stations);
        assert_eq!(hits.len(), SYSTEMS + STATIONS);
        assert!(matches!(hits[SYSTEMS - 1], Target::System(_)));
        assert_eq!(hits[SYSTEMS].id(), 100);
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
