// No console window behind the app on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod alias;
mod api;
mod app;
mod capture;
mod chatlog;
mod classes;
mod config;
mod destination;
mod fits;
mod focus;
mod fresh;
mod glimpse;
mod guide;
mod home;
mod hotkeys;
mod instance;
mod jump;
mod killboard;
#[cfg(not(target_os = "linux"))]
mod native;
mod near;
mod ocr;
mod opening;
mod overlay;
mod plan;
#[cfg(any(target_os = "linux", windows))]
mod popover;
mod routing;
mod scan;
mod sigs;
mod snap;
#[cfg(test)]
mod testing;
mod theme;
mod tray;
mod ui;
mod update;

use std::time::Duration;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext, Bounds, Entity, Global, QuitMode, TitlebarOptions,
    WindowBounds, WindowOptions, px, size,
};

use tray::{Tray, TrayEvent};

/// What the app calls itself: window title, tray, launcher.
pub(crate) const APP_NAME: &str = "WormholeSystems Desktop";

/// A line on stderr, the app's only log.
#[expect(clippy::print_stderr, reason = "stderr is the desktop app's only log")]
pub(crate) fn log(line: std::fmt::Arguments<'_>) {
    eprintln!("{line}");
}

/// What outlives the main window: the app itself, which keeps running in the tray with its
/// overlay and keys, and the window when one is open.
/// Who is calling, for the server, EVE and zKillboard: they ask for a way to find out more.
pub(crate) const USER_AGENT: &str = concat!(
    "wormholesystems-desktop/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/wormholesystems/wormholesystems)"
);

struct Shell {
    app: Option<Entity<app::DesktopApp>>,
    window: Option<AnyWindowHandle>,
    /// The main window is on its way, so it is not asked for a second time.
    opening: bool,
    tray: Option<Tray>,
}

impl Global for Shell {}

fn main() {
    // `--run <action>`: a key bound in the compositor, asking the running copy to do what
    // one of its shortcuts does. Never a copy of its own.
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("--run") {
        let action = args.next().unwrap_or_default();
        match hotkeys::Action::named(&action) {
            Some(action) if instance::run(action) => {}
            Some(_) => log(format_args!("the app is not running")),
            None => {
                let known: Vec<_> = hotkeys::Action::ALL.iter().map(|a| a.name()).collect();
                log(format_args!(
                    "no action called {action:?}; there are: {}",
                    known.join(", ")
                ));
            }
        }
        return;
    }
    // Started again, the app shows the window of the copy that is running.
    let Some(instance) = instance::claim() else {
        return;
    };
    let application = gpui_kit::application().with_assets(theme::Assets);
    // macOS: clicking the dock icon with the window closed.
    application.on_reopen(open_main);
    application.run(move |cx| {
        gpui_kit::init(cx);
        theme::init(cx);
        cx.set_global(Shell {
            app: None,
            window: None,
            opening: false,
            tray: Tray::new(),
        });
        // Started quietly with a tray there is no window at all for a moment, and GPUI
        // would quit over that anywhere but on macOS. Quitting is decided below.
        cx.set_quit_mode(QuitMode::Explicit);
        // A first launch opens the setup guide in place of the main window.
        if config::Config::first_run() {
            open(Start::First, cx);
        } else if config::Config::starts_minimized() {
            open(Start::Quiet, cx);
        } else {
            open_main(cx);
        }
        // The overlay and the alias dialog are windows too, so the app runs on with the
        // main one closed. Without a tray there would be nothing left to quit it from.
        cx.on_window_closed(|cx, id| {
            let shell = cx.global_mut::<Shell>();
            if shell.window.is_some_and(|w| w.window_id() == id) {
                shell.window = None;
                if shell.tray.is_none() {
                    cx.quit();
                }
            }
        })
        .detach();
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                cx.update(|cx| {
                    let mode = cx.theme().mode;
                    if let Some(tray) = cx.global_mut::<Shell>().tray.as_mut() {
                        tray.set_mode(mode);
                    }
                    let events = cx
                        .global::<Shell>()
                        .tray
                        .as_ref()
                        .map_or_default(Tray::events);
                    for event in events {
                        on_tray(event, cx);
                    }
                    for ask in instance.asked() {
                        match ask {
                            instance::Ask::Show => open_main(cx),
                            instance::Ask::Run(action) => {
                                if let Some(app) = cx.global::<Shell>().app.clone() {
                                    app.update(cx, |app, cx| app.run(action, cx));
                                }
                            }
                        }
                    }
                });
            }
        })
        .detach();
    });
}

fn on_tray(event: TrayEvent, cx: &mut App) {
    match event {
        TrayEvent::Open => open_main(cx),
        TrayEvent::ToggleOverlay => {
            if let Some(app) = cx.global::<Shell>().app.clone() {
                app.update(cx, app::DesktopApp::toggle_overlay);
            }
        }
        TrayEvent::Quit => cx.quit(),
    }
}

/// How the main window comes up.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Start {
    /// In front, with the keyboard.
    Shown,
    /// Out of the way, for "start minimized". The app needs a window to be made in, so one
    /// is opened and closed again, which leaves the app in the tray as closing it by hand
    /// does. Without a tray it stays, minimized, or there would be no way back to it.
    Quiet,
    /// The same on a first launch, with the setup guide opened once the app is there.
    First,
}

/// Bring the main window up, opening it again around the running app if it was closed.
pub(crate) fn open_main(cx: &mut App) {
    open(Start::Shown, cx);
}

fn open(start: Start, cx: &mut App) {
    let quiet = start != Start::Shown;
    let shell = cx.global::<Shell>();
    if shell.opening {
        return;
    }
    if let Some(window) = shell.window
        && window
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return;
    }
    cx.global_mut::<Shell>().opening = true;
    let running = cx.global::<Shell>().app.clone();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(980.), px(700.)),
            cx,
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some(APP_NAME.into()),
            ..Default::default()
        }),
        show: !quiet,
        focus: !quiet,
        ..Default::default()
    };
    let opened = gpui_kit::open_window(options, cx, |window, cx| match running {
        Some(app) => {
            app.update(cx, |app, cx| app.adopt(window, cx));
            app
        }
        None => cx.new(|cx| app::DesktopApp::new(window, cx)),
    });
    // The window opens on a later turn of the loop.
    cx.spawn(async move |cx| {
        let opened = opened.await;
        cx.update(|cx| {
            cx.global_mut::<Shell>().opening = false;
            match opened {
                Ok((window, app)) => opened_main(start, window, app, cx),
                Err(e) => log(format_args!("could not open the window: {e:#}")),
            }
        });
    })
    .detach();
}

/// The main window is open: keep it, or put it away again where it was to start quietly.
fn opened_main(start: Start, window: AnyWindowHandle, app: Entity<app::DesktopApp>, cx: &mut App) {
    #[cfg(windows)]
    {
        let mode = cx.theme().mode;
        let _ = window.update(cx, |_, window, _| native::set_window_icon(window, mode));
    }
    let shell = cx.global_mut::<Shell>();
    shell.app = Some(app);
    if start == Start::Shown {
        shell.window = Some(window);
        cx.activate(true);
    } else if shell.tray.is_some() {
        let _ = window.update(cx, |_, window, _| window.remove_window());
    } else {
        shell.window = Some(window);
        let _ = window.update(cx, |_, window, _| window.minimize_window());
    }
    if start == Start::First
        && let Some(app) = cx.global::<Shell>().app.clone()
    {
        app.update(cx, app::DesktopApp::open_guide);
    }
}
