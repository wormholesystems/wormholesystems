//! The setup guide: a small window in the middle of the screen that a first launch opens
//! in place of the main one, taking a newcomer through signing in, the map, the chat logs,
//! the keys and the overlay one step at a time. What it shows and does is the app's own,
//! so it is drawn by the app; this is only the window around it.

use gpui_kit::{
    AnyWindowHandle, App, AppContext, Bounds, Context, Entity, IntoElement, Render, Subscription,
    TitlebarOptions, Window, WindowBounds, WindowKind, WindowOptions, px, size,
};

use crate::app::DesktopApp;

const WIDTH: f32 = 640.0;
const HEIGHT: f32 = 600.0;

struct Guide {
    app: Entity<DesktopApp>,
    /// Signing in, a map picked, a key set: whatever changes in the app shows here.
    _watch: Subscription,
    _looks: Subscription,
}

impl Render for Guide {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        self.app.update(cx, DesktopApp::guide_view)
    }
}

/// Open the guide in the middle of the screen. It does not take the keyboard for itself:
/// making a token means going to the browser and back.
pub(crate) fn open(app: Entity<DesktopApp>, cx: &mut App) -> anyhow::Result<AnyWindowHandle> {
    let scale =
        f32::from(gpui_kit::component::ActiveTheme::theme(cx).font_size) / crate::ui::BASE_FONT;
    let bounds = Bounds::centered(None, size(px(WIDTH * scale), px(HEIGHT * scale)), cx);
    let options = |kind, titlebar| WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar,
        focus: true,
        kind,
        is_resizable: false,
        is_minimizable: false,
        app_id: Some("wormholesystems-guide".into()),
        ..Default::default()
    };
    let build = |app: Entity<DesktopApp>| {
        move |window: &mut Window, cx: &mut App| {
            // On a first launch this is the first window there is to ask whether the
            // desktop is dark.
            crate::theme::apply(app.read(cx).appearance(), window, cx);
            cx.new(|cx| Guide {
                _watch: cx.observe(&app, |_, _, cx| cx.notify()),
                // The window learns the desktop's light or dark a moment after it opens.
                _looks: cx.observe_window_appearance(window, |this: &mut Guide, window, cx| {
                    crate::theme::apply(this.app.read(cx).appearance(), window, cx);
                }),
                app,
            })
        }
    };

    #[cfg(target_os = "linux")]
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        use gpui_kit::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
        // A layer surface, since a tiling compositor would stretch a window over half the
        // screen. Under the overlays, and focused like a window when it is clicked.
        let layer = WindowKind::LayerShell(LayerShellOptions {
            namespace: "wormholesystems-guide".into(),
            layer: Layer::Top,
            anchor: Anchor::empty(),
            exclusive_zone: None,
            exclusive_edge: None,
            margin: None,
            keyboard_interactivity: KeyboardInteractivity::OnDemand,
        });
        if let Ok((handle, _)) = gpui_kit::open_window(options(layer, None), cx, build(app.clone()))
        {
            return Ok(handle);
        }
    }

    let titlebar = Some(TitlebarOptions {
        title: Some("Set up WormholeSystems".into()),
        ..Default::default()
    });
    let (handle, _) = gpui_kit::open_window(options(WindowKind::Normal, titlebar), cx, build(app))?;
    Ok(handle)
}
