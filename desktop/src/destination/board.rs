//! The search turned to zKillboard: names looked up at the server and then at EVE, taken
//! as pills, and the fittings of what a page lists. See [`crate::killboard`].

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::Theme;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext, ClipboardItem, Context, Div, ImageFormat, IntoElement, KeyDownEvent,
    ParentElement, Styled, Window, div, img,
};

use crate::fits::{self, Fit, Slot};
use crate::glimpse::Seen;
use crate::killboard::{Board, Command, Kind, Page, Part, Pill};
use crate::theme::HEADING;
use crate::ui::rpx;

use super::target::{Picked, Target};
use super::view::{ROW, fit_head, hint, icon, keycap, pill, rack};
use super::{
    DestinationDialog, EVE_LETTERS, FITTING_ICON, SETTLE_BOARD, SETTLE_EVE, WRECK_ICON, stepped,
};

/// How long zKillboard may take before it is said that it does.
const SLOW: Duration = Duration::from_secs(2);

/// What follows taking a row on zKillboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Then {
    /// Tab: it is a pill, and the next thing is typed.
    TypeOn,
    /// Enter: the page all of it comes to is opened.
    Open,
}

/// The fittings of what a zKillboard page lists, looked through one at a time.
pub(super) struct Preview {
    /// Where the kills were asked for, which says whose answer one is.
    url: String,
    /// `None` until zKillboard has answered, then the ships or why there are none.
    pub(super) found: Option<Result<Vec<Fit>, String>>,
    /// It takes long enough to say so.
    slow: bool,
    /// Which of them is shown.
    pub(super) at: usize,
    /// Which of them was copied last, to say so until another is turned to.
    pub(super) copied: Option<usize>,
}

impl Preview {
    fn fits(&self) -> &[Fit] {
        match &self.found {
            Some(Ok(fits)) => fits,
            _ => &[],
        }
    }
}

impl DestinationDialog {
    /// Start with who and what was read off the screen: with both, on the fittings that
    /// pilot lost in that ship. A name nobody has is typed in, to be put right.
    pub(super) fn start_from(
        &mut self,
        seen: Seen,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Seen {
            pilot, ship, text, ..
        } = seen;
        let both = pilot.is_some() && ship.is_some();
        let unknown = pilot.is_none();
        let board = self.board.get_or_insert_default();
        for page in [pilot, ship].into_iter().flatten() {
            board.add(Pill::Page(page));
        }
        let pictures = board.pages().filter_map(Page::picture).collect();
        self.fetch(pictures, cx);
        if both {
            self.show_fits(window, cx);
        } else if unknown {
            self.set_text(&text, window, cx);
            self.search(window, cx);
        }
    }

    /// List the commands that start with `word`. They are known, so they are there at once.
    pub(super) fn suggest(&mut self, word: &str, cx: &mut Context<'_, Self>) {
        let like = Command::like(word, &Board::offered(self.board.as_ref()));
        if like != self.suggested || like.is_empty() {
            self.forget_hits();
            self.suggested = like;
        }
        self.fetch_icons(cx);
        cx.notify();
    }

    pub(super) fn command(&mut self, command: Command) {
        self.forget_hits();
        self.suggested.clear();
        let board = self.board.get_or_insert_default();
        match command {
            // Fittings are shown by whoever asks for them, which takes the window.
            Command::Zkill | Command::Fits => {}
            Command::Kind(kind) => board.open = Some(kind),
            Command::Only(only) => board.add(Pill::Only(only)),
        }
    }

    /// Make a pill of the row that is selected.
    pub(super) fn lock(&mut self) {
        let hit = self.hit().and_then(|at| self.hits.get(at));
        let page = hit.and_then(Target::page).cloned();
        if let (Some(page), Some(board)) = (page, &mut self.board) {
            board.add(Pill::Page(page));
        }
        self.forget_hits();
    }

    /// Enter or Tab on zKillboard, or on a command: take the row that is selected, and
    /// with `open` go on to the page all of it comes to. Tab only takes, to type on.
    pub(super) fn enter(&mut self, then: Then, window: &mut Window, cx: &mut Context<'_, Self>) {
        let open = then == Then::Open;
        if let Some(command) = self.suggested.get(self.selected).copied() {
            if command == Command::Fits {
                self.set_text("", window, cx);
                return self.show_fits(window, cx);
            }
            self.command(command);
            self.set_text("", window, cx);
            self.search(window, cx);
            // A kind is only the start of a name.
            if !(open && matches!(command, Command::Only(_))) {
                return;
            }
        } else if !self.input.read(cx).value().trim().is_empty() {
            if !self.settled() && !self.seen() {
                // Kept in the terms of a destination: a waypoint is what goes on.
                self.waiting = Some(if open { Picked::Waypoint } else { Picked::One });
                return;
            }
            if self.hits.is_empty() {
                return;
            }
            self.lock();
            self.set_text("", window, cx);
            self.search(window, cx);
            // Nothing more to say: a pilot and a ship are all a fitting takes.
            let said = self.board.as_ref().is_some_and(Board::is_a_fitting);
            if !open && !said {
                return;
            }
        }
        if self.board.as_ref().is_some_and(|board| board.for_fits) {
            return self.show_fits(window, cx);
        }
        if let Some(url) = self.board.as_ref().and_then(Board::url) {
            cx.open_url(&url);
            self.close(None, window, cx);
        }
    }

    /// Ask zKillboard for the kills the page lists, and show what was fitted to the first.
    pub(super) fn show_fits(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(url) = self.board.as_ref().and_then(Board::kills_url) else {
            return;
        };
        self.forget_hits();
        self.suggested.clear();
        self.preview = Some(Preview {
            url: url.clone(),
            found: None,
            slow: false,
            at: 0,
            copied: None,
        });
        cx.notify();
        // A test asks nothing of the internet.
        if cfg!(test) {
            return;
        }
        cx.spawn({
            let url = url.clone();
            async move |this, cx| {
                cx.background_executor().timer(SLOW).await;
                this.update(cx, |this, cx| {
                    if let Some(preview) = this.preview.as_mut().filter(|one| one.url == url) {
                        preview.slow = true;
                        cx.notify();
                    }
                })
                .ok();
            }
        })
        .detach();
        cx.spawn_in(window, async move |this, cx| {
            let found = cx
                .background_spawn({
                    let url = url.clone();
                    async move { fits::fetch(&url).map_err(|err| err.to_string()) }
                })
                .await;
            this.update(cx, |this, cx| {
                // Closed since, or asked again for another page.
                let Some(preview) = this.preview.as_mut().filter(|one| one.url == url) else {
                    return;
                };
                preview.found = Some(found);
                this.fetch_fit_pictures(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The next fitting, or the one before, round at either end.
    fn step_fit(&mut self, step: isize, cx: &mut Context<'_, Self>) {
        if let Some(preview) = &mut self.preview {
            preview.at = stepped(preview.at, step, preview.fits().len());
            self.fetch_fit_pictures(cx);
            cx.notify();
        }
    }

    /// The pictures of the fitting that is shown and of the one after it, so that one is
    /// there when it is turned to.
    fn fetch_fit_pictures(&mut self, cx: &mut Context<'_, Self>) {
        let Some(preview) = &self.preview else {
            return;
        };
        let fits = preview.fits().iter().skip(preview.at).take(2);
        let wanted = fits.flat_map(Fit::pictures);
        let wanted = wanted.map(|url| (url, ImageFormat::Png)).collect();
        self.fetch(wanted, cx);
    }

    /// The keys while fittings are looked through: they take them all.
    pub(super) fn preview_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        cx.stop_propagation();
        let back = event.keystroke.modifiers.shift;
        match event.keystroke.key.as_str() {
            // Back to the page they are of.
            "escape" | "backspace" => {
                self.preview = None;
                cx.notify();
            }
            "enter" => {
                let preview = self.preview.as_ref();
                let fit = preview.and_then(|preview| preview.fits().get(preview.at));
                if let Some(url) = fit.map(Fit::url) {
                    cx.open_url(&url);
                    self.close(None, window, cx);
                }
            }
            // The fitting as EFT writes it, for the game's fitting window or a tool.
            "c" => {
                let Some(preview) = &mut self.preview else {
                    return;
                };
                if let Some(fit) = preview.fits().get(preview.at) {
                    cx.write_to_clipboard(ClipboardItem::new_string(fit.eft.clone()));
                    preview.copied = Some(preview.at);
                    cx.notify();
                }
            }
            "tab" => self.step_fit(if back { -1 } else { 1 }, cx),
            "right" | "down" => self.step_fit(1, cx),
            "left" | "up" => self.step_fit(-1, cx),
            _ => {}
        }
    }

    /// Backspace with nothing typed: take the last pill back, or leave zKillboard.
    pub(super) fn take_back(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !self.board.as_mut().is_some_and(Board::take_back) {
            self.board = None;
        }
        self.forget_hits();
        self.set_text("", window, cx);
        self.search(window, cx);
    }

    /// Look `name` up for zKillboard: what the server knows first, then whoever EVE adds.
    pub(super) fn look_up(&mut self, name: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        let part = Part {
            kind: self.board.as_ref().and_then(|board| board.open),
            name: name.split_whitespace().collect::<Vec<_>>().join(" "),
            narrows: self.board.as_ref().is_some_and(Board::narrows),
        };
        // Only what comes after it was typed on.
        if self.asked_for.as_ref() == Some(&part) {
            return;
        }
        self.asked += 1;
        let asked = self.asked;
        let letters = part.name.chars().count();
        self.asked_for = Some(part.clone());
        self.whole_names = false;
        self.selected = 0;
        cx.notify();
        if let Some(pages) = self.answers.get(&part).cloned() {
            self.searching = false;
            self.listed = Some(asked);
            return self.show_pages(pages, cx);
        }
        // What is listed stays until the answer is in, so the list does not blink with
        // every letter: the search icon says that it is on its way.
        self.searching = letters >= 2;
        if !self.searching {
            self.hits.clear();
            return;
        }
        let client = self.client.clone();
        let ways = Arc::clone(&self.find_home);
        let ask_eve = part.asks_eve() && letters >= EVE_LETTERS;
        cx.spawn_in(window, async move |this, cx| {
            let current = |this: &Self| this.asked == asked;
            cx.background_executor().timer(SETTLE_BOARD).await;
            if !this.read_with(cx, |this, _| current(this)).unwrap_or(false) {
                return;
            }
            let known = cx
                .background_spawn({
                    let (client, part) = (client.clone(), part.clone());
                    async move {
                        let mapped = |name: &str| {
                            let called = ways.called(name, None).into_iter();
                            called
                                .filter_map(|one| Some((one.alias?, one.system)))
                                .collect()
                        };
                        part.known(&client, &mapped)
                    }
                })
                .await;
            let shown = this.update_in(cx, |this, window, cx| {
                if current(this) {
                    this.searching = ask_eve;
                    if !ask_eve {
                        this.remember(&part, &known);
                    }
                    this.show_pages(known.clone(), cx);
                    // Enter from before this was listed still waits for EVE: it was
                    // for the name, not for a row nobody had seen yet.
                    this.carry_on(window, cx);
                    this.listed = Some(asked);
                }
            });
            if shown.is_err() || !ask_eve {
                return;
            }
            cx.background_executor().timer(SETTLE_EVE).await;
            if !this.read_with(cx, |this, _| current(this)).unwrap_or(false) {
                return;
            }
            let found = cx
                .background_spawn({
                    let part = part.clone();
                    async move {
                        let found = client.lookup_subjects(&part.name).ok()?;
                        Some((found.by_part, part.with_people(&known, found.subjects)))
                    }
                })
                .await;
            this.update_in(cx, |this, window, cx| {
                if !current(this) {
                    return;
                }
                this.searching = false;
                // Without an answer, whoever was known stays.
                if let Some((by_part, pages)) = found {
                    this.whole_names = !by_part;
                    this.remember(&part, &pages);
                    this.show_pages(pages, cx);
                }
                this.carry_on(window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Keep what was found, so it is there at once the next time. Not that nothing was: that
    /// may have been the connection.
    fn remember(&mut self, part: &Part, pages: &[Page]) {
        if !pages.is_empty() {
            self.answers.insert(part.clone(), pages.to_vec());
        }
    }

    /// An answer is in: go on with what was typed or pressed before it was.
    fn carry_on(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.search(window, cx);
        if let Some(picked) = self.waiting.take() {
            let then = if picked == Picked::Waypoint {
                Then::Open
            } else {
                Then::TypeOn
            };
            self.enter(then, window, cx);
        }
    }

    /// Whether the row that is selected is one that was seen: listed for the name as it is
    /// typed now. Enter takes it as it is, and does not wait for whoever EVE may still put
    /// above it.
    fn seen(&self) -> bool {
        self.listed == Some(self.asked) && !self.hits.is_empty()
    }

    /// Whether the row that is selected is the one that is meant: the answer is in, or it
    /// was typed out or turned to, whoever else EVE may still add.
    pub(super) fn settled(&self) -> bool {
        let first = self.hits.first().and_then(Target::page);
        let exactly = first
            .zip(self.asked_for.as_ref())
            .is_some_and(|(page, part)| part.names(page));
        !self.searching || exactly || (self.selected > 0 && !self.hits.is_empty())
    }

    /// List what was found, with the row that was selected still selected.
    fn show_pages(&mut self, pages: Vec<Page>, cx: &mut Context<'_, Self>) {
        let words = self.suggested.len();
        let turned_to = self.hit().filter(|_| self.selected > 0);
        let was = turned_to.and_then(|at| self.hits.get(at).cloned());
        self.hits = pages.into_iter().map(Target::Killboard).collect();
        // A word that is selected stays so; a row that was turned to is found again.
        if self.selected >= words {
            let at = was.and_then(|was| self.hits.iter().position(|hit| *hit == was));
            self.selected = at.map_or(0, |at| at + words);
        }
        self.fetch_pictures(cx);
        cx.notify();
    }

    /// The same while something is looked up on zKillboard.
    pub(super) fn board_status(&self, board: &Board) -> Option<&'static str> {
        if self.preview.as_ref().is_some_and(|one| one.slow) {
            return Some("zKillboard is slow to answer. This can take up to a minute…");
        }
        let part = self.asked_for.as_ref();
        if part.is_none_or(|part| part.name.chars().count() < 2) {
            return Some(board.prompt());
        }
        let line = if !self.hits.is_empty() {
            return None;
        } else if self.searching {
            "Looking…"
        } else if self.whole_names {
            "Nobody by that name. Type all of it, or grant Search on the website to find parts."
        } else if part.is_some_and(|part| part.kind.is_some_and(Kind::is_somebody)) {
            "Nobody by that name."
        } else {
            "Nothing by that name."
        };
        Some(line)
    }

    /// What was picked on zKillboard, and the name being typed in a pill of its own when it
    /// is of a kind.
    pub(super) fn board_field(&self, board: &Board, theme: &Theme) -> Div {
        let label = |label: &'static str| {
            div()
                .flex_none()
                .font_family(HEADING)
                .text_size(rpx(11.0))
                .text_color(theme.muted_foreground)
                .child(label)
        };
        let logo = self.pictures.get(WRECK_ICON).cloned().flatten();
        // What is shown is fittings, once there are any to show.
        let shown = self.preview.as_ref();
        let fits = shown.is_some_and(|one| one.found.is_some()).then(|| {
            let icon = self.pictures.get(FITTING_ICON).cloned().flatten();
            pill(theme)
                .children(icon.map(|icon| img(icon).flex_none().size(rpx(16.0))))
                .child("Fits")
        });
        let pills = board.pills.iter().map(|one| match one {
            Pill::Only(only) => pill(theme).child(only.label()),
            Pill::Page(page) => {
                let picture = page.picture();
                let picture = picture.and_then(|(url, _)| self.pictures.get(&url).cloned());
                let picture = picture.flatten();
                pill(theme)
                    .child(label(page.kind.label()))
                    .children(picture.map(|one| img(one).flex_none().size(rpx(16.0))))
                    .child(div().min_w_0().truncate().child(page.name.clone()))
            }
        });
        let input = || {
            div()
                .flex_1()
                .child(Input::new(&self.input).appearance(false))
        };
        let field = match board.open {
            None => input().min_w(rpx(150.0)),
            Some(kind) => pill(theme)
                .flex_1()
                .min_w(rpx(200.0))
                .max_w(rpx(320.0))
                .border_color(theme.primary.opacity(0.6))
                .bg(theme.primary.opacity(0.08))
                .child(label(kind.label()))
                .child(input().min_w_0()),
        };
        div()
            .flex()
            .flex_1()
            .flex_wrap()
            .items_center()
            .gap(rpx(6.0))
            .min_w_0()
            .child(
                pill(theme)
                    .border_color(theme.primary.opacity(0.45))
                    .text_color(theme.primary)
                    .children(logo.map(|logo| img(logo).flex_none().size(rpx(14.0))))
                    .child("zKill"),
            )
            .children(pills)
            .children(fits)
            .child(field)
    }

    /// What the keys do on zKillboard and in the list of commands.
    pub(super) fn board_footer(&self, theme: &Theme, query: &str) -> Div {
        let fg = theme.foreground.opacity(0.8);
        let key = |path| keycap(theme).child(icon(path, 11.0, fg));
        let typed = !query.trim().is_empty();
        let listed = !self.hits.is_empty() || !self.suggested.is_empty();
        let on_board = self.board.is_some();
        let whole = self.board.as_ref().is_some_and(|b| b.url().is_some());
        let for_fits = self.board.as_ref().is_some_and(|board| board.for_fits);
        // What is listed is taken; with nothing more typed Enter goes on to the page.
        let enter = match (on_board, listed) {
            (_, true) => Some("Take"),
            (true, false) if !typed && whole => Some(if for_fits { "Fits" } else { "Open" }),
            _ => None,
        };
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
            .when(listed, |d| {
                let keys = vec![key("icons/arrow-up.svg"), key("icons/arrow-down.svg")];
                d.child(hint(keys, "Pick", theme))
            })
            .children(enter.map(|what| hint(vec![key("icons/corner-down-left.svg")], what, theme)))
            .when(on_board && listed, |d| {
                let keys = vec![
                    keycap(theme).child("Shift"),
                    key("icons/corner-down-left.svg"),
                ];
                d.child(hint(
                    keys,
                    if for_fits {
                        "Take and show fits"
                    } else {
                        "Take and open"
                    },
                    theme,
                ))
            })
            .when(on_board && !listed, |d| {
                // One Alt for all of them: the line has no room for four.
                let letter = |letter: &'static str| vec![keycap(theme).child(letter)];
                let alt = vec![keycap(theme).child("Alt"), keycap(theme).child("L")];
                d.child(hint(alt, "Losses", theme))
                    .child(hint(letter("K"), "Kills", theme))
                    .child(hint(letter("S"), "Solo", theme))
                    .when(whole, |d| d.child(hint(letter("F"), "Fits", theme)))
            })
            .when(!typed && on_board, |d| {
                d.child(hint(vec![key("icons/delete.svg")], "Take back", theme))
            })
            .child(
                hint(vec![keycap(theme).child("Esc")], "Close", theme)
                    .ml_auto()
                    .flex_none(),
            )
    }

    /// The fitting that is looked at: the ship and where it died, then what sat in each
    /// kind of slot, in two columns.
    pub(super) fn preview_rows(&self, preview: &Preview, theme: &Theme) -> Vec<AnyElement> {
        let note = |text: String| {
            div()
                .flex()
                .items_center()
                .h(rpx(ROW))
                .px(rpx(14.0))
                .text_size(rpx(12.5))
                .text_color(theme.muted_foreground)
                .child(text)
                .into_any_element()
        };
        let fits = match &preview.found {
            None => return Vec::new(),
            Some(Err(why)) => return vec![note(format!("zKillboard gave no answer: {why}"))],
            Some(Ok(fits)) => fits,
        };
        let Some(fit) = fits.get(preview.at) else {
            return vec![note("Nothing with a fitting was lost here.".into())];
        };
        let nth = format!("{} of {}", preview.at + 1, fits.len());
        // What does the work on the left, what holds it together on the right.
        let left = |slot: &Slot| matches!(slot, Slot::High | Slot::Mid | Slot::Drones);
        let column =
            |on_left: bool| {
                let racks = fit.racks.iter().filter(|(slot, _)| left(slot) == on_left);
                div().flex().flex_col().flex_1().min_w_0().children(
                    racks.map(|(slot, modules)| rack(*slot, modules, &self.pictures, theme)),
                )
            };
        let racks = div()
            .flex()
            .flex_none()
            .items_start()
            .pb(rpx(6.0))
            .border_t_1()
            .border_color(theme.foreground.opacity(0.08))
            .child(column(true))
            .child(column(false));
        vec![
            fit_head(fit, nth, &self.pictures, theme).into_any_element(),
            racks.into_any_element(),
        ]
    }

    /// What the keys do while fittings are looked through.
    pub(super) fn preview_footer(copy: &'static str, theme: &Theme) -> Div {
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
            .child(hint(vec![keycap(theme).child("Tab")], "Next", theme))
            .child(hint(
                vec![keycap(theme).child("Shift"), keycap(theme).child("Tab")],
                "Previous",
                theme,
            ))
            .child(hint(
                vec![key("icons/corner-down-left.svg")],
                "Open the kill",
                theme,
            ))
            .child(hint(vec![keycap(theme).child("C")], copy, theme))
            .child(
                hint(vec![keycap(theme).child("Esc")], "Back", theme)
                    .ml_auto()
                    .flex_none(),
            )
    }
}
