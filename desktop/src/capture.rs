//! A piece of the screen, picked by dragging a box around it. Linux and macOS have their
//! own way to do that, which is used: the desktop portal (it asks what the desktop has,
//! like slurp and grim on Hyprland) and `screencapture`. Windows only has one that goes
//! through the clipboard, where the scan is, so there the box is drawn here.

use anyhow::Result;
#[cfg(not(windows))]
use gpui_kit::AppContext as _;
use gpui_kit::{App, Task};
use image::RgbImage;

/// Have a piece of the screen picked. `None` when it was called off.
pub(crate) fn select(cx: &mut App) -> Task<Result<Option<RgbImage>>> {
    #[cfg(target_os = "linux")]
    return cx.background_spawn(portal::select());
    #[cfg(target_os = "macos")]
    return cx.background_spawn(async { mac::select() });
    #[cfg(windows)]
    return windows::select(cx);
}

/// Read a picture that was only taken for this, and leave nothing of it behind.
#[cfg(not(windows))]
fn take(path: &std::path::Path) -> Result<Option<RgbImage>> {
    use anyhow::Context as _;

    // Some say it went well when it was called off, and just write nothing.
    let Ok(bytes) = std::fs::read(path) else {
        return Ok(None);
    };
    let _ = std::fs::remove_file(path);
    if bytes.is_empty() {
        return Ok(None);
    }
    let picture = image::load_from_memory(&bytes).context("could not read the screenshot")?;
    Ok(Some(picture.to_rgb8()))
}

#[cfg(target_os = "linux")]
mod portal {
    use std::collections::HashMap;
    use std::path::PathBuf;

    use anyhow::{Context as _, Result, anyhow, bail};
    use image::RgbImage;
    use zbus::export::ordered_stream::OrderedStreamExt as _;
    use zbus::{Connection, MatchRule, MessageStream, OwnedObjectPath, OwnedVariant, Variant};

    const PORTAL: &str = "org.freedesktop.portal.Desktop";
    /// What the answer is told apart by.
    const TOKEN: &str = "wormholesystems";

    pub(super) async fn select() -> Result<Option<RgbImage>> {
        let bus = Connection::session().await?;
        let me = bus.unique_name().context("no name on the session bus")?;
        let me = me.trim_start_matches(':').replace('.', "_");
        // Listened for before it is asked, so the answer cannot be missed.
        let answers = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface("org.freedesktop.portal.Request")
            .member("Response")
            .path(format!(
                "/org/freedesktop/portal/desktop/request/{me}/{TOKEN}"
            ))
            .build()?;
        let mut answers = MessageStream::for_match_rule(answers, &bus, None).await?;
        let options = HashMap::from([
            ("handle_token", Variant::from(TOKEN)),
            ("interactive", Variant::from(true)),
        ]);
        bus.call_method(
            Some(PORTAL),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.Screenshot"),
            "Screenshot",
            &("", options),
        )
        .await
        .context("this desktop has no portal that takes screenshots")?
        .body()
        .deserialize::<OwnedObjectPath>()?;
        let answer = answers.next().await.context("the portal went away")??;
        let (response, results): (u32, HashMap<String, OwnedVariant>) =
            answer.body().deserialize()?;
        match response {
            0 => {}
            1 => return Ok(None),
            _ => bail!("the desktop could not take a screenshot"),
        }
        let uri = results.get("uri").context("the portal sent no picture")?;
        let uri: &str = uri.downcast_ref()?;
        super::take(&path(uri).ok_or_else(|| anyhow!("no file at {uri}"))?)
    }

    /// The file a `file://` address is of.
    pub(super) fn path(uri: &str) -> Option<PathBuf> {
        let mut rest = uri.strip_prefix("file://")?.bytes();
        let mut path = Vec::new();
        while let Some(byte) = rest.next() {
            path.push(if byte == b'%' {
                let code = [rest.next()?, rest.next()?];
                u8::from_str_radix(std::str::from_utf8(&code).ok()?, 16).ok()?
            } else {
                byte
            });
        }
        Some(String::from_utf8(path).ok()?.into())
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use anyhow::{Context as _, Result};
    use image::RgbImage;

    pub(super) fn select() -> Result<Option<RgbImage>> {
        let name = format!("wormholesystems-{}.png", std::process::id());
        let path = std::env::temp_dir().join(name);
        // By dragging, without the sound. It exits well when called off too.
        std::process::Command::new("/usr/sbin/screencapture")
            .args(["-i", "-s", "-x"])
            .arg(&path)
            .status()
            .context("could not start screencapture")?;
        super::take(&path)
    }
}

#[cfg(windows)]
mod windows {
    use std::time::Duration;

    use anyhow::{Context as _, Result};
    use async_channel::Sender;
    use gpui_kit::component::ActiveTheme as _;
    use gpui_kit::{
        App, AppContext, Bounds, Context, CursorStyle, FocusHandle, InteractiveElement,
        IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
        ParentElement, Pixels, Point, Render, Styled, Task, Window, WindowBackgroundAppearance,
        WindowBounds, WindowKind, WindowOptions, div, hsla, point, px, size,
    };
    use image::RgbImage;

    use crate::opening;

    /// A box smaller than this was a click.
    const SMALLEST: f32 = 6.0;
    /// How long the screen takes to show the game without the box over it.
    const CLEARED: Duration = Duration::from_millis(80);

    type Answer = Result<Option<RgbImage>>;

    /// A see-through window over a whole screen that a box is dragged on.
    struct Selector {
        from: Option<Point<Pixels>>,
        to: Point<Pixels>,
        /// The box is drawn, and its picture is about to be taken: show nothing.
        taking: bool,
        focus: FocusHandle,
        answer: Sender<Answer>,
    }

    impl Selector {
        fn area(&self) -> Option<Bounds<Pixels>> {
            let from = self.from?;
            let corner = point(from.x.min(self.to.x), from.y.min(self.to.y));
            let far = point(from.x.max(self.to.x), from.y.max(self.to.y));
            Some(Bounds::from_corners(corner, far))
        }

        fn call_off(&self) {
            let _ = self.answer.try_send(Ok(None));
        }

        fn take(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
            let Some(area) = self.area().filter(|_| !self.taking) else {
                return;
            };
            if area.size.width < px(SMALLEST) || area.size.height < px(SMALLEST) {
                self.from = None;
                return cx.notify();
            }
            self.taking = true;
            cx.notify();
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(CLEARED).await;
                this.update_in(cx, |this, window, _| {
                    let picture = crate::native::picture_of(window, area);
                    let picture = picture.context("Windows did not hand over the screen");
                    let _ = this.answer.try_send(picture.map(Some));
                })
                .ok();
            })
            .detach();
        }
    }

    impl Render for Selector {
        fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
            let whole = window.viewport_size();
            let dim = |left: Pixels, top: Pixels, width: Pixels, height: Pixels| {
                div()
                    .absolute()
                    .left(left)
                    .top(top)
                    .w(width)
                    .h(height)
                    .bg(hsla(0.0, 0.0, 0.0, 0.35))
            };
            // Around the box and never in it, so what is in it stays as the game has it.
            let shade = match self.area() {
                _ if self.taking => Vec::new(),
                None => vec![dim(px(0.0), px(0.0), whole.width, whole.height)],
                Some(area) => {
                    let (right, bottom) = (area.right(), area.bottom());
                    let line = px(1.0);
                    vec![
                        dim(px(0.0), px(0.0), whole.width, area.top()),
                        dim(px(0.0), bottom, whole.width, whole.height - bottom),
                        dim(px(0.0), area.top(), area.left(), area.size.height),
                        dim(right, area.top(), whole.width - right, area.size.height),
                        div()
                            .absolute()
                            .left(area.left() - line)
                            .top(area.top() - line)
                            .w(area.size.width + line * 2.0)
                            .h(area.size.height + line * 2.0)
                            .border_1()
                            .border_color(cx.theme().primary),
                    ]
                }
            };
            div()
                .size_full()
                .track_focus(&self.focus)
                .cursor(CursorStyle::Crosshair)
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, _| {
                    if event.keystroke.key == "escape" {
                        this.call_off();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseDownEvent, _, cx| {
                        this.from = Some(event.position);
                        this.to = event.position;
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _: &MouseDownEvent, _, _| this.call_off()),
                )
                .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                    if this.from.is_some() && !this.taking {
                        this.to = event.position;
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseUpEvent, window, cx| this.take(window, cx)),
                )
                .children(shade)
        }
    }

    /// Over every screen, since the game may be on any, until a box is drawn on one.
    pub(super) fn select(cx: &mut App) -> Task<Answer> {
        let back = crate::native::foreground();
        let (answer, answered) = async_channel::bounded(1);
        let opens: Vec<_> = cx
            .displays()
            .into_iter()
            .map(|screen| {
                let options = WindowOptions {
                    titlebar: None,
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        screen.bounds().origin,
                        size(screen.bounds().size.width, screen.bounds().size.height),
                    ))),
                    display_id: Some(screen.id()),
                    app_id: Some("wormholesystems-capture".into()),
                    window_background: WindowBackgroundAppearance::Transparent,
                    kind: WindowKind::PopUp,
                    focus: true,
                    is_movable: false,
                    is_resizable: false,
                    is_minimizable: false,
                    ..Default::default()
                };
                let answer = answer.clone();
                let open = opening::bare(options, move |window, cx| {
                    window.activate_window();
                    cx.new(|cx| {
                        let focus = cx.focus_handle();
                        window.focus(&focus, cx);
                        Selector {
                            from: None,
                            to: point(px(0.0), px(0.0)),
                            taking: false,
                            focus,
                            answer,
                        }
                    })
                });
                open(cx)
            })
            .collect();
        // Only the windows can answer from here on: with none open, nobody is waited for.
        drop(answer);
        cx.spawn(async move |cx| {
            let mut windows = Vec::new();
            for open in opens {
                windows.extend(open.await);
            }
            let picked = answered.recv().await.unwrap_or(Ok(None));
            for window in windows {
                window
                    .update(cx, |_, window, _| window.remove_window())
                    .ok();
            }
            // With a picture the search opens next, and takes the keyboard itself.
            if !matches!(picked, Ok(Some(_)))
                && let Some(back) = back
            {
                crate::native::give_back(back);
            }
            picked
        })
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    #[test]
    fn the_file_of_an_address_is_found() {
        let path = |uri| super::portal::path(uri).map(|path| path.display().to_string());
        assert_eq!(
            path("file:///tmp/Screen%20shot%C3%A9.png").as_deref(),
            Some("/tmp/Screen shot\u{e9}.png")
        );
        assert_eq!(path("https://example.com/a.png"), None);
    }
}
