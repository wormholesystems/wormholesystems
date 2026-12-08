// No console window behind the app on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod alias;
mod api;
mod app;
mod chatlog;
mod classes;
mod config;
mod destination;
mod focus;
mod fresh;
mod guide;
mod home;
mod hotkeys;
mod instance;
mod jump;
#[cfg(not(target_os = "linux"))]
mod native;
mod near;
mod overlay;
mod plan;
#[cfg(any(target_os = "linux", windows))]
mod popover;
mod routing;
mod scan;
mod sigs;
mod snap;
mod theme;
mod tray;
mod ui;
mod update;

use std::time::Duration;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext, Bounds, Entity, Global, TitlebarOptions, WindowBounds,
    WindowOptions, px, size,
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
struct Shell {
    app: Option<Entity<app::DesktopApp>>,
    window: Option<AnyWindowHandle>,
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
            tray: Tray::new(),
        });
        // A first launch opens the setup guide in place of the main window.
        let first = config::Config::first_run();
        if first || config::Config::starts_minimized() {
            open(Start::Quiet, cx);
        } else {
            open_main(cx);
        }
        if let (true, Some(app)) = (first, cx.global::<Shell>().app.clone()) {
            app.update(cx, app::DesktopApp::open_guide);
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
}

/// Bring the main window up, opening it again around the running app if it was closed.
pub(crate) fn open_main(cx: &mut App) {
    open(Start::Shown, cx);
}

fn open(start: Start, cx: &mut App) {
    let quiet = start == Start::Quiet;
    let shell = cx.global::<Shell>();
    if let Some(window) = shell.window
        && window
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return;
    }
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
    match opened {
        Ok((window, app)) => {
            #[cfg(windows)]
            {
                let mode = cx.theme().mode;
                let _ = window.update(cx, |_, window, _| native::set_window_icon(window, mode));
            }
            let shell = cx.global_mut::<Shell>();
            shell.app = Some(app);
            if !quiet {
                shell.window = Some(window);
                cx.activate(true);
            } else if shell.tray.is_some() {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            } else {
                shell.window = Some(window);
                let _ = window.update(cx, |_, window, _| window.minimize_window());
            }
        }
        Err(e) => log(format_args!("could not open the window: {e:#}")),
    }
}
