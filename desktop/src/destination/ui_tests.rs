//! The dialog as it is used: opened in a window of GPUI's test platform, typed into and
//! steered with keys, against a server that answers what the test tells it to. Time is the
//! test's own, so "the server has answered, EVE has not" is a state a test can stand in.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::{TestAppContext, VisualTestContext};
use serde_json::json;

use super::menu::Act;
use super::*;
use crate::home::Ways;
use crate::killboard::Pill;
use crate::near::Atlas;
use crate::testing::Server;

/// What the dialog told whoever opened it, in order.
type Heard = Rc<RefCell<Vec<Option<Choice>>>>;

struct Opened<'a> {
    dialog: Entity<DestinationDialog>,
    heard: Heard,
    cx: &'a mut VisualTestContext,
}

fn open<'a>(start: Start, server: &Server, cx: &'a mut TestAppContext) -> Opened<'a> {
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::init(cx);
    });
    let client = server.client();
    let ways = Ways::new(
        client.clone(),
        None,
        HashMap::new(),
        Arc::default(),
        Arc::new(Atlas::default()),
    );
    let heard = Heard::default();
    let opening = Opening {
        client,
        map_id: None,
        pilots: Vec::new(),
        find_home: Arc::new(ways),
        start,
        done: Box::new({
            let heard = Rc::clone(&heard);
            move |choice, _| heard.borrow_mut().push(choice)
        }),
    };
    let (dialog, cx) = cx.add_window_view(|window, cx| DestinationDialog::new(opening, window, cx));
    cx.run_until_parked();
    Opened { dialog, heard, cx }
}

impl Opened<'_> {
    /// Type, and let no time pass.
    fn type_in(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.cx.run_until_parked();
    }

    fn press(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    fn wait(&mut self, time: Duration) {
        self.cx.executor().advance_clock(time);
        self.cx.run_until_parked();
    }

    /// Until the server's answer is listed, which is before EVE's.
    fn wait_for_server(&mut self) {
        self.wait(SETTLE_BOARD);
    }

    fn wait_for_eve(&mut self) {
        self.wait(SETTLE_EVE);
    }

    fn listed(&mut self) -> Vec<String> {
        self.dialog.read_with(self.cx, |dialog, _| {
            dialog
                .hits
                .iter()
                .map(|hit| hit.name().to_string())
                .collect()
        })
    }

    /// The pages taken on zKillboard so far.
    fn pills(&mut self) -> Vec<String> {
        self.dialog.read_with(self.cx, |dialog, _| {
            let pills = dialog.board.iter().flat_map(|board| &board.pills);
            pills
                .map(|pill| match pill {
                    Pill::Page(page) => page.name.clone(),
                    Pill::Only(only) => format!("{only:?}"),
                })
                .collect()
        })
    }

    fn typed(&mut self) -> String {
        self.dialog.read_with(self.cx, |dialog, cx| {
            dialog.input.read(cx).value().to_string()
        })
    }
}

fn pilot(id: i64, name: &str) -> serde_json::Value {
    json!({"subject_type": "character", "subject_id": id, "name": name})
}

fn ship(id: i64, name: &str) -> serde_json::Value {
    json!({"id": id, "name": name, "group_name": "Combat Battlecruiser"})
}

fn system(id: i64, name: &str) -> serde_json::Value {
    json!({"id": id, "name": name, "security": 0.9, "wormhole_class_id": null, "region": "The Forge"})
}

/// A server that knows the Hurricane, while EVE knows a pilot called like the start of it.
fn hurricanes() -> Server {
    let server = Server::start();
    server
        .serve("/api/ships/search", json!([ship(24702, "Hurricane")]))
        .serve("/api/access-subjects/search", json!([]))
        .serve("/api/systems/search", json!([]))
        .serve("/api/stations/search", json!([]))
        .serve(
            "/api/access-subjects/lookup",
            json!({"subjects": [pilot(1, "Hurr"), pilot(2, "Hurri")], "by_part": true}),
        );
    server
}

#[gpui_kit::test]
fn enter_takes_the_row_that_is_listed_and_eve_does_not_change_it(cx: &mut TestAppContext) {
    let server = hurricanes();
    let mut at = open(Start::Zkill, &server, cx);
    at.type_in("hurr");
    at.wait_for_server();
    assert_eq!(at.listed(), ["Hurricane"]);

    at.press("enter");
    assert_eq!(at.pills(), ["Hurricane"]);
    assert_eq!(at.typed(), "");

    at.wait_for_eve();
    assert_eq!(
        at.pills(),
        ["Hurricane"],
        "EVE's answer comes too late to matter"
    );
    assert!(
        at.listed().is_empty(),
        "and lists nothing under an empty field"
    );
}

#[gpui_kit::test]
fn without_enter_eve_puts_its_pilots_above_the_ship(cx: &mut TestAppContext) {
    let server = hurricanes();
    let mut at = open(Start::Zkill, &server, cx);
    at.type_in("hurr");
    at.wait_for_server();
    at.wait_for_eve();
    assert_eq!(at.listed(), ["Hurr", "Hurri", "Hurricane"]);
}

#[gpui_kit::test]
fn enter_before_anything_is_listed_waits_for_the_whole_answer(cx: &mut TestAppContext) {
    let server = hurricanes();
    let mut at = open(Start::Zkill, &server, cx);
    at.type_in("hurr");
    at.press("enter");
    assert!(at.pills().is_empty(), "nothing was listed yet");

    at.wait_for_server();
    assert!(
        at.pills().is_empty(),
        "the ship was never seen when Enter was pressed"
    );

    at.wait_for_eve();
    assert_eq!(at.pills(), ["Hurr"], "the name typed is who was meant");
}

#[gpui_kit::test]
fn a_name_typed_out_is_taken_without_waiting_for_eve(cx: &mut TestAppContext) {
    let server = hurricanes();
    let mut at = open(Start::Zkill, &server, cx);
    at.type_in("hurricane");
    at.press("enter");
    at.wait_for_server();
    assert_eq!(at.pills(), ["Hurricane"]);
}

#[gpui_kit::test]
fn a_row_turned_to_is_the_one_enter_takes(cx: &mut TestAppContext) {
    let server = hurricanes();
    let mut at = open(Start::Zkill, &server, cx);
    at.type_in("hurr");
    at.wait_for_server();
    at.wait_for_eve();
    at.press("down");
    at.press("enter");
    assert_eq!(at.pills(), ["Hurri"]);
}

#[gpui_kit::test]
fn backspace_in_an_empty_field_takes_the_last_pill_back(cx: &mut TestAppContext) {
    let server = hurricanes();
    let mut at = open(Start::Zkill, &server, cx);
    at.type_in("hurr");
    at.wait_for_server();
    at.press("enter");
    assert_eq!(at.pills(), ["Hurricane"]);
    at.press("backspace");
    assert!(at.pills().is_empty(), "the pill is gone again");
}

#[gpui_kit::test]
fn zkill_as_a_word_or_a_command_turns_the_search_to_zkillboard(cx: &mut TestAppContext) {
    let server = hurricanes();
    let mut at = open(Start::Places, &server, cx);
    let on_board = |at: &mut Opened<'_>| {
        at.dialog
            .read_with(at.cx, |dialog, _| dialog.board.is_some())
    };
    assert!(!on_board(&mut at));
    // The word is listed above the places, and Enter takes it.
    at.type_in("zkill");
    assert!(!on_board(&mut at));
    at.press("enter");
    assert!(on_board(&mut at));
    assert_eq!(at.typed(), "");

    // With a slash it is taken as soon as it is typed out.
    let mut at = open(Start::Places, &server, cx);
    at.type_in("/zkill ");
    assert!(on_board(&mut at));
    assert_eq!(at.typed(), "");
}

#[gpui_kit::test]
fn losses_needs_no_slash_on_zkillboard(cx: &mut TestAppContext) {
    let server = hurricanes();
    let mut at = open(Start::Zkill, &server, cx);
    at.type_in("losses");
    at.press("enter");
    assert_eq!(at.pills(), ["Losses"]);
}

/// A server that has Jita and nothing else.
fn jita() -> Server {
    let server = Server::start();
    server
        .serve("/api/systems/search", json!([system(30_000_142, "Jita")]))
        .serve("/api/stations/search", json!([]));
    server
}

fn chosen(at: &Opened<'_>) -> Vec<Option<(String, Route)>> {
    let heard = at.heard.borrow();
    heard
        .iter()
        .map(|choice| {
            let choice = choice.as_ref()?;
            Some((choice.target.name().to_string(), choice.route))
        })
        .collect()
}

#[gpui_kit::test]
fn enter_sets_the_destination(cx: &mut TestAppContext) {
    let server = jita();
    let mut at = open(Start::Places, &server, cx);
    at.type_in("jita");
    at.wait(SETTLE);
    assert_eq!(at.listed(), ["Jita"]);
    at.press("enter");
    assert_eq!(chosen(&at), [Some(("Jita".to_string(), Route::Replace))]);
}

#[gpui_kit::test]
fn enter_before_the_answer_is_in_takes_its_first_row(cx: &mut TestAppContext) {
    let server = jita();
    let mut at = open(Start::Places, &server, cx);
    at.type_in("jita");
    at.press("enter");
    assert!(chosen(&at).is_empty(), "there is nothing to take yet");
    at.wait(SETTLE);
    assert_eq!(chosen(&at), [Some(("Jita".to_string(), Route::Replace))]);
}

#[gpui_kit::test]
fn ctrl_enter_adds_a_waypoint(cx: &mut TestAppContext) {
    let server = jita();
    let mut at = open(Start::Places, &server, cx);
    at.type_in("jita");
    at.wait(SETTLE);
    at.press("ctrl-enter");
    assert_eq!(chosen(&at), [Some(("Jita".to_string(), Route::Add))]);
}

#[gpui_kit::test]
fn shift_enter_lists_what_can_be_done_with_a_place(cx: &mut TestAppContext) {
    let server = jita();
    let mut at = open(Start::Places, &server, cx);
    at.type_in("jita");
    at.wait(SETTLE);
    at.press("shift-enter");
    let acts = at.dialog.read_with(at.cx, |dialog, _| {
        let menu = dialog.menu.as_ref().expect("the menu is open");
        menu.acts.iter().map(Act::label).collect::<Vec<_>>()
    });
    assert_eq!(
        acts[..4],
        [
            "Set destination",
            "Add waypoint",
            "Set destination for everyone online",
            "Set destination by gate only",
        ]
    );
    assert!(acts.len() > 4, "and its pages on the websites");
    assert!(chosen(&at).is_empty(), "nothing is set by opening it");

    // The second row is the waypoint.
    at.press("down");
    at.press("enter");
    assert_eq!(chosen(&at), [Some(("Jita".to_string(), Route::Add))]);
}

#[gpui_kit::test]
fn escape_closes_with_nothing_chosen(cx: &mut TestAppContext) {
    let server = jita();
    let mut at = open(Start::Places, &server, cx);
    at.type_in("jita");
    at.wait(SETTLE);
    at.press("escape");
    assert_eq!(chosen(&at), [None]);
}

/// The right edge of what says `what` in the footer, and the left edge of "Close", which
/// is pushed to the far side.
fn footer_fits(at: &mut Opened<'_>, last: &'static str) {
    let width = px(WIDTH);
    at.cx.simulate_resize(size(width, px(HEIGHT)));
    at.cx.run_until_parked();
    let last = at.cx.debug_bounds(last).expect("it is in the footer");
    let close = at.cx.debug_bounds("Close").expect("so is Close");
    assert!(close.right() <= width, "Close ends inside the window");
    assert!(last.right() <= close.left(), "and nothing runs into it");
}

#[gpui_kit::test]
fn the_keys_under_the_destination_search_fit_the_line(cx: &mut TestAppContext) {
    let server = jita();
    let mut at = open(Start::Places, &server, cx);
    footer_fits(&mut at, "Settings");
}

#[gpui_kit::test]
fn the_keys_under_zkillboard_fit_the_line(cx: &mut TestAppContext) {
    let server = hurricanes();
    let mut at = open(Start::Zkill, &server, cx);
    footer_fits(&mut at, "Take back");
    // With a whole page picked there is the most to say.
    at.type_in("hurr");
    at.wait_for_server();
    at.press("enter");
    footer_fits(&mut at, "Take back");
}

#[gpui_kit::test]
fn a_pilot_read_off_the_screen_is_a_pill_to_type_on_from(cx: &mut TestAppContext) {
    let server = Server::start();
    let pilot = Page::from(crate::api::Subject {
        kind: crate::api::SubjectKind::Character,
        id: 1,
        name: "Anna Bell".into(),
        ticker: None,
        member_of: None,
    });
    let seen = Seen {
        pilot: Some(pilot),
        ship: None,
        text: "Anna Bell".into(),
        ..Seen::default()
    };
    let mut at = open(Start::Seen(Box::new(seen)), &server, cx);
    assert_eq!(at.pills(), ["Anna Bell"]);
    assert_eq!(at.typed(), "");
}

#[gpui_kit::test]
fn a_name_nobody_has_is_typed_in_to_be_put_right(cx: &mut TestAppContext) {
    let server = Server::start();
    let seen = Seen {
        text: "Anna Bel1".into(),
        ..Seen::default()
    };
    let mut at = open(Start::Seen(Box::new(seen)), &server, cx);
    assert_eq!(at.pills(), Vec::<String>::new());
    assert_eq!(at.typed(), "Anna Bel1");
}

/// A server that knows a pilot and a ship, and finds each by any name.
fn anna_in_a_loki() -> Server {
    let server = Server::start();
    server
        .serve("/api/ships/search", json!([ship(29990, "Loki")]))
        .serve(
            "/api/access-subjects/search",
            json!([pilot(1, "Anna Bell")]),
        )
        .serve("/api/systems/search", json!([]))
        .serve("/api/stations/search", json!([]));
    server
}

fn looks_through_fits(at: &mut Opened<'_>) -> bool {
    at.dialog
        .read_with(at.cx, |dialog, _| dialog.preview.is_some())
}

#[gpui_kit::test]
fn a_pilot_and_a_ship_are_all_it_takes_for_the_fittings(cx: &mut TestAppContext) {
    let server = anna_in_a_loki();
    let mut at = open(Start::Fits, &server, cx);
    at.type_in("anna bell");
    at.wait_for_server();
    at.press("enter");
    assert_eq!(at.pills(), ["Anna Bell"]);
    assert!(!looks_through_fits(&mut at), "the ship is still to come");

    at.type_in("loki");
    at.wait_for_server();
    at.press("enter");
    assert_eq!(at.pills(), ["Anna Bell", "Loki"]);
    assert!(looks_through_fits(&mut at));
}

#[gpui_kit::test]
fn without_a_ship_enter_shows_the_fittings_of_all_of_them(cx: &mut TestAppContext) {
    let server = anna_in_a_loki();
    let mut at = open(Start::Fits, &server, cx);
    at.type_in("anna bell");
    at.wait_for_server();
    at.press("enter");
    at.press("enter");
    assert!(looks_through_fits(&mut at));
}

#[gpui_kit::test]
fn on_zkillboard_a_pilot_and_a_ship_are_still_typed_on_from(cx: &mut TestAppContext) {
    let server = anna_in_a_loki();
    let mut at = open(Start::Zkill, &server, cx);
    for name in ["anna bell", "loki"] {
        at.type_in(name);
        at.wait_for_server();
        at.press("enter");
    }
    assert_eq!(at.pills(), ["Anna Bell", "Loki"]);
    assert!(!looks_through_fits(&mut at));
}
