//! How the dialog is drawn: the rows of the list, the field on top, and the keys said in
//! the line under it.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::Theme;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, Context, Div, FontWeight, Hsla, Image, ImageFormat,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Stateful, Styled, Svg, div, img,
    pulsating_between, px, svg,
};

use crate::fits::{self, Fit, Slot};
use crate::home::{Entrance, Leg, Mapped, Near, Shortcut, WayHome};
use crate::killboard::{Command, Kind, PREFIX};
use crate::theme::HEADING;
use crate::ui::rpx;

use super::target::{Picked, Target, asks_home};
use super::{DestinationDialog, FITTING_ICON, Lines, Spelled, WRECK_ICON};

pub(super) const ROW: f32 = 34.0;

const HEADING_ROW: f32 = 24.0;

/// One line of a fitting, which has more of them than a list has rows.
const MODULE_ROW: f32 = 26.0;

/// The line that names the kind of rows under it.
pub(super) fn heading(label: &str, theme: &Theme) -> Div {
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

pub(super) fn icon(path: &'static str, size: f32, color: Hsla) -> Svg {
    svg()
        .path(path)
        .size(rpx(size))
        .flex_none()
        .text_color(color)
}

/// A key as the footer shows it.
pub(super) fn keycap(theme: &Theme) -> Div {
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
pub(super) fn hint(keys: Vec<Div>, what: &'static str, theme: &Theme) -> Div {
    div()
        // Found by what it says, where a test measures the line.
        .debug_selector(|| what.to_string())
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
        Target::Killboard(page) => match (page.class, page.kind) {
            (Some((class, security)), _) => {
                let (label, color) = crate::theme::class_meta(class, Some(security));
                (color, div().child(label).into_any_element())
            }
            (None, kind) => {
                let path = if kind == Kind::Pilot {
                    "icons/user.svg"
                } else {
                    "icons/building-2.svg"
                };
                let color = theme.muted_foreground;
                (color, icon(path, 13.0, color).into_any_element())
            }
        },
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
pub(super) fn detail(target: &Target, shortcut: Option<&Shortcut>) -> String {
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
        Target::Killboard(page) => page
            .detail
            .clone()
            .unwrap_or_else(|| page.kind.label().into()),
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
        Target::Killboard(page) => div()
            .flex()
            .items_baseline()
            .gap(rpx(6.0))
            .child(div().min_w_0().truncate().child(page.name.clone()))
            .children(page.beside.clone().map(|beside| {
                div()
                    .flex_none()
                    .text_size(rpx(11.5))
                    .text_color(muted)
                    .child(beside)
            })),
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

/// A row of the list, without what is in it.
fn line(
    index: usize,
    selected: usize,
    theme: &Theme,
    cx: &mut Context<'_, DestinationDialog>,
) -> Stateful<Div> {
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
}

/// A command that can be completed, with what it does.
fn command_row(
    index: usize,
    (command, slash): (Command, &'static str),
    picture: Option<Arc<Image>>,
    selected: usize,
    theme: &Theme,
    cx: &mut Context<'_, DestinationDialog>,
) -> impl IntoElement + use<> {
    let chosen = index == selected;
    line(index, selected, theme, cx)
        .children(picture.map(|one| img(one).flex_none().size(rpx(18.0))))
        .child(
            div()
                .flex_none()
                .w(rpx(90.0))
                .text_color(theme.primary)
                .child(match (slash, command.word()) {
                    // Typed after a slash it is a command, by itself a word like any other.
                    ("", word) => format!("{}{}", word[..1].to_uppercase(), &word[1..]),
                    (slash, word) => format!("{slash}{word}"),
                }),
        )
        .child(
            div()
                .flex_1()
                .text_size(rpx(12.5))
                .text_color(theme.muted_foreground)
                .child(command.about()),
        )
        .when(chosen, |d| {
            d.child(icon("icons/corner-down-left.svg", 12.0, theme.primary))
        })
}

/// Something that was picked, in front of what is typed.
pub(super) fn pill(theme: &Theme) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(rpx(5.0))
        .h(rpx(24.0))
        .max_w(rpx(190.0))
        .px(rpx(7.0))
        .rounded(px(3.0))
        .border_1()
        .border_color(theme.foreground.opacity(0.14))
        .bg(theme.foreground.opacity(0.06))
        .text_size(rpx(12.5))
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
    line(index, selected, theme, cx)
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

/// The pictures that are in, by address.
pub(super) type Pictures = HashMap<String, Option<Arc<Image>>>;

/// The square a picture goes in, there before the picture is.
fn framed(url: &str, side: f32, pictures: &Pictures, theme: &Theme) -> Div {
    let picture = pictures.get(url).cloned().flatten();
    div()
        .flex_none()
        .size(rpx(side))
        .rounded(px(2.0))
        .bg(theme.foreground.opacity(0.06))
        .children(picture.map(|one| img(one).size(rpx(side)).rounded(px(2.0))))
}

/// What a fitting is of: the ship, where and when it was lost, what it was worth, and
/// which of the fittings it is.
pub(super) fn fit_head(fit: &Fit, nth: String, pictures: &Pictures, theme: &Theme) -> Div {
    let muted = theme.muted_foreground;
    let ship = div()
        .truncate()
        .font_family(HEADING)
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(rpx(16.0))
        .child(fit.ship.clone());
    let lost = div()
        .truncate()
        .text_size(rpx(12.0))
        .text_color(muted)
        .child(match fit.ago(chrono::Utc::now().date_naive()) {
            // EVE's day, which the kill is dated in.
            Some(ago) => format!("{}  ·  {}  ·  {ago}", fit.system, fit.day),
            None => format!("{}  ·  {}", fit.system, fit.day),
        });
    let worth = div()
        .font_family(HEADING)
        .text_size(rpx(14.0))
        .text_color(theme.primary)
        .children(fit.worth().map(|worth| format!("{worth} ISK")));
    let nth = div().text_size(rpx(11.5)).text_color(muted).child(nth);
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(rpx(12.0))
        .px(rpx(14.0))
        .py(rpx(8.0))
        .child(framed(&fit.picture(), 44.0, pictures, theme))
        .child(div().flex_1().min_w_0().child(ship).child(lost))
        .child(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .items_end()
                .child(worth)
                .child(nth),
        )
}

/// What sat in one kind of slot, a line each.
pub(super) fn rack(
    slot: Slot,
    modules: &[fits::Module],
    pictures: &Pictures,
    theme: &Theme,
) -> Div {
    let lines = modules.iter().map(|module| {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(rpx(8.0))
            .h(rpx(MODULE_ROW))
            .px(rpx(14.0))
            .text_size(rpx(12.5))
            .child(framed(&module.picture(), 20.0, pictures, theme))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(module.name.clone()),
            )
            .when(module.count > 1, |d| {
                let count = format!("×{}", module.count);
                d.child(
                    div()
                        .flex_none()
                        .text_color(theme.muted_foreground)
                        .child(count),
                )
            })
    });
    div()
        .flex()
        .flex_col()
        .child(heading(slot.label(), theme))
        .children(lines)
}

pub(super) const STEP: f32 = 28.0;

/// The way to a row, under it: one line for each run of gates and each hole, top down,
/// each with how it is flown and what the system it ends in is.
pub(super) fn steps(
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

const PROMPT: &str =
    "Type a system, an alias, a station or a pilot, h for home, or zkill for zKillboard.";

pub(super) const PLACEHOLDER: &str = "System, alias, station, pilot, or what you need nearby";

impl DestinationDialog {
    /// The line under the search when there is nothing to list, or something to add.
    pub(super) fn status(&self, query: &str) -> Option<String> {
        if !self.suggested.is_empty() {
            return None;
        }
        if query.trim_start().starts_with(PREFIX) {
            let what = match self.board {
                Some(_) => "There is no such filter. A slash by itself lists them.",
                None => "There is no such command. A slash by itself lists them.",
            };
            return Some(what.into());
        }
        if let Some(board) = &self.board {
            return self.board_status(board).map(Into::into);
        }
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

    /// Whether an answer is on its way: what is shown is still what was there before.
    fn loading(&self) -> bool {
        let fits = self.preview.as_ref();
        self.searching || fits.is_some_and(|preview| preview.found.is_none())
    }

    /// The icon the search starts with, which breathes while an answer is on its way. That
    /// is all that says so: the list keeps what it had, and nothing moves.
    fn search_icon(&self, theme: &Theme) -> AnyElement {
        let icon = icon("icons/search.svg", 16.0, theme.primary);
        if !self.loading() {
            return icon.into_any_element();
        }
        let breath = Animation::new(Duration::from_millis(900))
            .repeat()
            .with_easing(pulsating_between(0.2, 1.0));
        div()
            .flex_none()
            .child(icon)
            .with_animation("destination-loading", breath, Styled::opacity)
            .into_any_element()
    }

    pub(super) fn header(&self, theme: &Theme) -> Div {
        if let Some(board) = &self.board {
            return div()
                .flex()
                .flex_none()
                .items_center()
                .gap(rpx(8.0))
                .min_h(rpx(46.0))
                .py(rpx(8.0))
                .pl(rpx(14.0))
                .pr(rpx(12.0))
                .border_b_1()
                .border_color(theme.foreground.opacity(0.1))
                .child(self.search_icon(theme))
                .child(self.board_field(board, theme));
        }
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
            .child(self.search_icon(theme))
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

    /// The keys of the search. A waypoint and the way by gate have theirs said in the list
    /// under "More": the line has no room for every one.
    pub(super) fn footer(theme: &Theme) -> Div {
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
                "More",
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

    /// What was found, or the commands there are, a line each.
    pub(super) fn rows(&self, theme: &Theme, cx: &mut Context<'_, Self>) -> Vec<AnyElement> {
        let selected = self.selected;
        let hits = self.hits.clone();
        // A heading wherever the kind of row changes, so stations do not run on from systems.
        let mut rows = Vec::with_capacity(hits.len() + 4);
        // The words what is typed may be come first: they are few, and there at once.
        let slash = self.input.read(cx).value().trim_start().starts_with(PREFIX);
        let slash = if slash { "/" } else { "" };
        if !self.suggested.is_empty() {
            rows.push(heading("Commands", theme).into_any_element());
        }
        let commands = self.suggested.iter().enumerate();
        rows.extend(commands.map(|(index, command)| {
            let icon = match command {
                Command::Fits => Some(FITTING_ICON),
                Command::Zkill => Some(WRECK_ICON),
                Command::Kind(_) | Command::Only(_) => None,
            };
            let icon = icon.and_then(|url| self.pictures.get(url).cloned().flatten());
            command_row(index, (*command, slash), icon, selected, theme, cx).into_any_element()
        }));
        let words = self.suggested.len();
        let mut section = None;
        for (index, target) in hits.iter().enumerate() {
            if target.section() != section {
                section = target.section();
                if let Some(label) = &section {
                    // A line over every heading but the one the list starts with.
                    let heading = heading(label, theme).when(index + words > 0, |d| {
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
            let at = index + words;
            rows.push(row(at, target, pictures, shortcut, selected, theme, cx).into_any_element());
            if at != selected {
                continue;
            }
            match (self.expanded, shortcut) {
                (Spelled::Stops, Some(shortcut)) => {
                    let steps = steps(&shortcut.legs, Lines::Stretches, &self.pictures, theme);
                    rows.extend(steps.into_iter().map(IntoElement::into_any_element));
                }
                (Spelled::Full, _) => rows.push(self.whole_way(theme).into_any_element()),
                _ => {}
            }
        }
        rows
    }
}
