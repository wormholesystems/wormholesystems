//! The little window a shortcut opens to fly somewhere: type a system, a station or a pilot
//! the map follows, pick with the arrow keys, and Enter makes it the destination in the game. Like the alias
//! dialog it takes the keyboard, since it is there to be typed into; on Wayland it is a
//! layer-shell surface with the keyboard to itself, elsewhere a focused pop-up window.
//!
//! A key of its own, or `/zkill`, looks things up on zKillboard instead, see
//! [`crate::killboard`]: Tab keeps what is typed and goes on, Enter opens the page. From
//! there the fittings of what was lost can be looked through, see [`crate::fits`].

mod board;
mod menu;
mod places;
mod settings;
mod target;
mod view;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::input::{InputEvent, InputState, MoveLeft, MoveRight};
use gpui_kit::{
    App, AppContext, Bounds, Context, Entity, Image, ImageFormat, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, Render, ScrollHandle, Styled, Subscription, Window,
    WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div, point, px, size,
};

use crate::api::{Client, PilotHit};
use crate::glimpse::Seen;
use crate::home::{Leg, Shortcut, WayHome, Ways};
use crate::killboard::{Board, Command, Only, PREFIX, Page, Part, Typed};
use crate::opening::{Opens, bare};
use crate::ui::rpx;

use board::{Preview, Then};
use menu::Menu;
use settings::Panel;
use target::Picked;
use view::{PLACEHOLDER, ROW};

pub(crate) use target::{Choice, Route, Target};

const WIDTH: f32 = 620.0;

/// Room for the longest list: the window is see-through below a shorter one.
const HEIGHT: f32 = 920.0;

/// How much of that the longest list takes without a way spelled out under a row.
const LIST_HEIGHT: f32 = 720.0;

/// How long typing has to rest before the server is asked.
const SETTLE: Duration = Duration::from_millis(120);

/// The same on zKillboard, where a lookup is one small question.
const SETTLE_BOARD: Duration = Duration::from_millis(50);

/// How much longer before EVE is, which is slower and not ours to hurry.
const SETTLE_EVE: Duration = Duration::from_millis(400);

/// The game's own art, from where its client downloads it: a file there is named by what
/// is in it, so an address stays good. The wreck is what zKillboard's icon is drawn from
/// (`res:/ui/texture/icons/38_16_28.png`), the other is the fitting window's
/// (`res:/ui/texture/windowicons/fitting.png`).
const WRECK_ICON: &str =
    "https://resources.eveonline.com/6a/6acfa2b60ebcf519_bc74c2b89ad9993dcec23421c50da33e";

const FITTING_ICON: &str =
    "https://resources.eveonline.com/43/439fabfbd5ff83a6_04cea292fed935409daf1ff2f58f14dd";

/// EVE takes no fewer letters than this.
const EVE_LETTERS: usize = 3;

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
    /// What can be done with one row, while that is listed in place of what was found.
    menu: Option<Menu>,
    /// Counts the searches asked for, so an answer that comes back late is dropped.
    asked: u64,
    searching: bool,
    /// EVE was only asked for the exact name typed: none of the account's characters lets
    /// it search by part of one.
    whole_names: bool,
    /// What was picked on zKillboard so far, while it is that which is searched.
    board: Option<Board>,
    /// The commands that what is typed may be the start of, listed in place of the hits.
    suggested: Vec<Command>,
    /// The name looked up on zKillboard last, and what was found for those before it.
    asked_for: Option<Part>,
    answers: HashMap<Part, Vec<Page>>,
    /// The search whose answer is listed, by its count in `asked`. With another one out,
    /// the rows are left over from the letters before.
    listed: Option<u64>,
    /// The fittings of what the page lists, while they are looked through.
    preview: Option<Preview>,
    /// Enter pressed while a search was out: what to do with its first hit.
    waiting: Option<Picked>,
    /// The choice is made and the window is to go at the next frame.
    dismiss: bool,
    done: Option<Done>,
    _subscription: Subscription,
}

impl DestinationDialog {
    fn new(opening: Opening, window: &mut Window, cx: &mut Context<'_, Self>) -> Self {
        let Opening {
            client,
            map_id,
            pilots,
            find_home,
            start,
            done,
        } = opening;
        let board = (start != Start::Places).then(|| Board {
            for_fits: start == Start::Fits,
            ..Board::default()
        });
        let placeholder = board.as_ref().map_or(PLACEHOLDER, Board::placeholder);
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        input.update(cx, |input, cx| input.focus(window, cx));
        let subscription = cx.subscribe_in(&input, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                this.waiting = None;
                this.search(window, cx);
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
            menu: None,
            asked: 0,
            searching: false,
            whole_names: false,
            board,
            suggested: Vec::new(),
            asked_for: None,
            answers: HashMap::new(),
            listed: None,
            preview: None,
            waiting: None,
            dismiss: false,
            done: Some(done),
            _subscription: subscription,
        };
        dialog.find_way_home(window, cx);
        if dialog.board.is_some() {
            dialog.fetch_icons(cx);
        }
        if let Some(map_id) = map_id {
            dialog.read_pilots(map_id, window, cx);
        }
        if let Start::Seen(seen) = start {
            dialog.start_from(*seen, window, cx);
        }
        dialog
    }

    /// Look up what is typed: places to fly to, or what zKillboard has, when it is that
    /// which is searched. Commands are taken as they are completed.
    fn search(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        loop {
            // Only once it is zKillboard that is searched.
            if self.board.is_some() {
                self.fetch_icons(cx);
            }
            let text = self.input.read(cx).value();
            let typed = Typed::read(&text, self.board.as_ref());
            if !matches!(typed, Typed::Word(_)) {
                self.suggested.clear();
            }
            match typed {
                Typed::Taken(Command::Fits, _) => {
                    self.set_text("", window, cx);
                    return self.show_fits(window, cx);
                }
                Typed::Taken(command, rest) => {
                    self.command(command);
                    self.set_text(rest, window, cx);
                }
                Typed::Word(word) => return self.suggest(word, cx),
                Typed::Then("", rest) => self.set_text(rest, window, cx),
                Typed::Then(name, rest) => {
                    self.look_up(name, window, cx);
                    // Until it is known who is meant, the rest has to wait.
                    if !self.settled() || self.hits.is_empty() {
                        return;
                    }
                    self.lock();
                    self.set_text(rest, window, cx);
                }
                Typed::Name(name) if self.board.is_some() => {
                    // A word like "losses" needs no slash here: it is listed above the
                    // names that start the same.
                    let words = self.board.as_ref().map(|board| board.words(name));
                    self.suggested = words.unwrap_or_default();
                    return self.look_up(name, window, cx);
                }
                Typed::Name(name) => {
                    // A command needs no slash either: it is listed over the places that
                    // start the same. Not for one letter, which too much starts with.
                    let name = name.trim();
                    let word = name.chars().count() >= 2 && !name.contains(char::is_whitespace);
                    let offered = Board::offered(None);
                    self.suggested = if word {
                        Command::like(name, &offered)
                    } else {
                        Vec::new()
                    };
                    if !self.suggested.is_empty() {
                        self.fetch_icons(cx);
                    }
                    return self.search_places(name, cx);
                }
            }
        }
    }

    /// Put `text` in the field, as if it had been all that was typed.
    fn set_text(&self, text: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        let placeholder = self.board.as_ref().map_or(PLACEHOLDER, Board::placeholder);
        self.input.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx);
            input.set_value(text.to_string(), window, cx);
        });
    }

    /// Stop listing what was found, and drop what is still to come.
    fn forget_hits(&mut self) {
        self.asked += 1;
        self.asked_for = None;
        self.searching = false;
        self.whole_names = false;
        self.hits.clear();
        self.shortcuts.clear();
        self.forget_route();
        self.expanded = Spelled::No;
        self.selected = 0;
    }

    /// Which of the hits is selected: the words that what is typed may be come before them.
    fn hit(&self) -> Option<usize> {
        self.selected.checked_sub(self.suggested.len())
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
        self.fetch(wanted, cx);
    }

    /// Fetch pictures by their address, once each.
    /// The icons that say what is zKillboard and what is a fitting.
    fn fetch_icons(&mut self, cx: &mut Context<'_, Self>) {
        let icons = [WRECK_ICON, FITTING_ICON];
        self.fetch(icons.map(|url| (url.into(), ImageFormat::Png)).into(), cx);
    }

    fn fetch(&mut self, wanted: Vec<(String, ImageFormat)>, cx: &mut Context<'_, Self>) {
        // A test asks nothing of the internet.
        if cfg!(test) {
            return;
        }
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
        if self.settings.is_some() {
            return self.settings_key(event, window, cx);
        }
        if self.menu.is_some() {
            return self.menu_key(event, window, cx);
        }
        if self.preview.is_some() {
            return self.preview_key(event, window, cx);
        }
        if event.keystroke.key == "," && event.keystroke.modifiers.control {
            cx.stop_propagation();
            return self.toggle_settings(window, cx);
        }
        // On zKillboard Alt and a letter is a filter, or the fittings, without typing it.
        let keys = event.keystroke.modifiers;
        if let Some(board) = &mut self.board
            && keys.alt
            && !keys.control
        {
            let only = match event.keystroke.key.as_str() {
                "l" => Some(Only::Losses),
                "k" => Some(Only::Kills),
                "s" => Some(Only::Solo),
                "f" => {
                    cx.stop_propagation();
                    return self.show_fits(window, cx);
                }
                _ => None,
            };
            if let Some(only) = only {
                cx.stop_propagation();
                board.toggle(only);
                return cx.notify();
            }
        }
        let step = match event.keystroke.key.as_str() {
            "escape" => {
                cx.stop_propagation();
                return self.close(None, window, cx);
            }
            "enter" => {
                cx.stop_propagation();
                let keys = event.keystroke.modifiers;
                // Shift+Enter lists all there is to do with a place.
                if keys.shift && self.board.is_none() && self.hit().is_some() {
                    return self.open_menu(cx);
                }
                let picked = match (keys.control, keys.alt) {
                    (true, _) => Picked::Waypoint,
                    (false, true) => Picked::Direct,
                    (false, false) => Picked::One,
                };
                // On zKillboard Enter takes what is selected, as Tab does, and once more
                // opens the page; Shift+Enter does both at once. A command is only taken.
                if self.board.is_some() {
                    let then = if keys.shift { Then::Open } else { Then::TypeOn };
                    return self.enter(then, window, cx);
                }
                if self.selected < self.suggested.len() {
                    return self.enter(Then::TypeOn, window, cx);
                }
                // What is listed is still for what was typed before: wait for the answer.
                if self.searching {
                    self.waiting = Some(picked);
                    return;
                }
                return self.choose(self.selected, picked, window, cx);
            }
            // Held down to clear the name, it stops at the pills.
            "backspace"
                if self.board.is_some()
                    && !event.is_held
                    && self.input.read(cx).value().is_empty() =>
            {
                cx.stop_propagation();
                return self.take_back(window, cx);
            }
            // Completes what is typed, as in a shell.
            "tab" if self.board.is_some() || self.selected < self.suggested.len() => {
                cx.stop_propagation();
                if !self.input.read(cx).value().is_empty() {
                    self.enter(Then::TypeOn, window, cx);
                }
                return;
            }
            "tab" => {
                cx.stop_propagation();
                let step = if event.keystroke.modifiers.shift {
                    -1
                } else {
                    1
                };
                return self.cycle(step, window, cx);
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
        self.selected = stepped(self.selected, step, self.hits.len() + self.suggested.len());
        // The whole way was this row's: the next one starts with its stops.
        if self.expanded == Spelled::Full {
            self.expanded = Spelled::Stops;
        }
        cx.notify();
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
        let rows = self.rows(&theme, cx);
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
            None if self.menu.is_some() => {
                let rows = self.menu.as_ref();
                let rows = rows.map(|menu| Self::menu_rows(menu, &self.pictures, &theme));
                (rows.unwrap_or_default(), None, Self::menu_footer(&theme))
            }
            // Until the fittings are in, the page they are of stays as it was.
            None if self.preview.as_ref().is_some_and(|one| one.found.is_some()) => {
                let rows = self
                    .preview
                    .as_ref()
                    .map(|one| self.preview_rows(one, &theme));
                let copied = self
                    .preview
                    .as_ref()
                    .is_some_and(|one| one.copied == Some(one.at));
                let copy = if copied { "Copied" } else { "Copy as EFT" };
                (
                    rows.unwrap_or_default(),
                    None,
                    Self::preview_footer(copy, &theme),
                )
            }
            None if self.board.is_some() || query.starts_with(PREFIX) => {
                (rows, status, self.board_footer(&theme, &query))
            }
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

/// What the dialog searches when it opens.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Start {
    /// Somewhere to fly to.
    Places,
    /// zKillboard, as `/zkill` would have it.
    Zkill,
    /// zKillboard, for the fittings of a pilot's ship.
    Fits,
    /// zKillboard, with what was read off the screen.
    Seen(Box<Seen>),
}

/// What the dialog is opened with.
pub(crate) struct Opening {
    pub client: Client,
    /// The map whose pilots can be flown to.
    pub map_id: Option<i64>,
    /// Whose autopilot it is for: the first, and Tab goes on to the others.
    pub pilots: Vec<Pilot>,
    pub find_home: FindHome,
    pub start: Start,
    /// Hears how it was closed.
    pub done: Done,
}

/// The same, held so that whichever window opens can take it.
type Parts = std::rc::Rc<std::cell::RefCell<Option<Opening>>>;

/// Open the dialog.
pub(crate) fn open(opening: Opening, cx: &mut App) -> Opens {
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
    let parts = std::rc::Rc::new(std::cell::RefCell::new(Some(opening)));
    let build = |parts: Parts| {
        move |window: &mut Window, cx: &mut App| {
            let opening = parts.borrow_mut().take().expect("built once");
            cx.new(|cx| DestinationDialog::new(opening, window, cx))
        }
    };

    // A layer surface where there is a layer shell, and a pop-up window where there is not.
    #[cfg(target_os = "linux")]
    let layer = std::env::var_os("WAYLAND_DISPLAY").is_some().then(|| {
        use gpui_kit::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
        WindowKind::LayerShell(LayerShellOptions {
            namespace: "wormholesystems-destination".into(),
            layer: Layer::Overlay,
            // No edge: the compositor centres it.
            anchor: Anchor::empty(),
            exclusive_zone: None,
            exclusive_edge: None,
            margin: None,
            keyboard_interactivity: KeyboardInteractivity::Exclusive,
        })
    });
    #[cfg(not(target_os = "linux"))]
    let layer = None;
    let kinds = layer.into_iter().chain([WindowKind::PopUp]);
    let tries = kinds
        .map(|kind| bare(options(kind), build(std::rc::Rc::clone(&parts))))
        .collect();
    crate::opening::first(tries, cx)
}

#[cfg(test)]
mod ui_tests;
