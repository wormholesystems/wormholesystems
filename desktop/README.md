# WormholeSystems desktop

A companion app for Windows, Linux and macOS that keeps mapping out of the browser. Copy the
probe scanner, press a key, and the scan lands on the map in the system you are in. An
overlay above the game shows that system's signatures and what the paste changed, and
deletes what the scan no longer sees with one click or key. When you jump out of the
chain, the overlay numbers the signatures it could have been; press the number and the
jump is mapped, with the bookmark for the way back on your clipboard. Keys mark the hole
you just flew and name the system you are in.

## How it works

- Where you are comes from EVE's Local chat log, which the game writes the moment you
  land. Keep "Log Chat to File" on in EVE's chat settings (it is by default). With several
  characters logged in, the one whose client is in front counts, or was last while
  something else is. Where the desktop cannot tell (it can on Hyprland and Windows), or
  if Settings says so, it is the one who moved last. Settings can also track one
  character: then only that character's system and jumps are used. The app finds the `Chatlogs`
  folder in Documents, OneDrive, the macOS client's folder and Steam's Proton prefix; set
  it by hand if yours is elsewhere.
- Pasting reads the clipboard like the website's signature panel does (`scan.rs` is a port
  of `parseScan` in `frontend/src/lib/map/signatures.ts`, localized clients included;
  change both together). It never deletes: rows the scan no longer sees are marked, and
  "Delete missing" removes them with the website's cascade. The system has to be on the
  map.
- A jump out of a system on the map is mapped the way the website's jump prompt does it
  (`jump.rs` ports the parts that decide; change both together). The wormholes and unknown
  signatures in the system left are offered, the ones whose type could lead to the new
  system's class first. A number key (Ctrl+Alt+1 to 9 by default, 0 for a hole nobody
  scanned) or a click picks one, and one `track-jump` places the system, connects it and
  links the signature, so a wrong pick is one undo. A hole already drawn as a ghost is
  named instead. The number keys are only taken while a jump waits, which is why bare
  digits are a choice too. Gate jumps and the map's ignore list are left alone, a hole
  already mapped is not asked about, and with nothing on the origin to pick from the jump
  is mapped unscanned. Aliases follow the website's "suggest alias" setting and the map's
  scheme.
- Once the jump is on the map, the bookmark for the far end goes to the clipboard, seen
  from where you are: in Rens after jumping from Jita, it names Jita. The naming is a port
  of `frontend/src/lib/naming/bookmark.ts`. If someone maps the jump on the website first,
  the question goes away and the bookmark is copied all the same.
- Ctrl+Alt+A opens a small window to name the system you are in. It takes the keyboard
  (on Wayland as a layer-shell surface, so it shows over the game): Enter saves, Esc
  closes.
- Ctrl+Alt+F opens a search for somewhere to fly to: type a system or a station, pick
  with the arrow keys, and Enter makes it the destination in the game. It goes to the
  character whose game window has the keyboard, where the desktop can tell, else to the
  one the app follows; the dialog names them, and Tab goes on to the next character the
  chat logs know. Shift+Enter lists all there is to do with the
  row: set it for everyone online, add a waypoint, or open it on zKillboard (the system,
  its constellation or region), on Dotlan, or on Anoik.is for a wormhole system. Ctrl+Enter adds it to the route as a waypoint right away. Typing `home` offers the way home: the autopilot only flies gates, so
  the destination is the system where the shortest route to the map's home leaves them
  for the chain. The character needs the waypoint scope, granted on the website.
- Ctrl+Alt+Z opens the same search on zKillboard (so does typing `zkill` in it, which lists it as a command to take). What
  you type is looked for among pilots, corporations, alliances, ships, systems (by name or
  alias) and stations at once. Enter (or Tab) makes a pill of the selected row and you type on
  to narrow the page down; Enter once more opens the page in the browser, and Shift+Enter
  takes the row and opens it at once. So
  `anna bell` Enter `loki` Enter Enter is the Lokis Anna Bell was on. `losses`, `kills` and `solo`
  are listed as you type them, and Alt+L, Alt+K and Alt+S switch them on and off without
  typing. Backspace on an empty field takes the last pill back. Where two kinds are called
  alike, a slash says which is meant: `/ship`, `/system`, `/station`, `/pilot`, `/corp` and
  `/alliance` each open a pill to type a name in. Finding somebody new by part of their
  name takes the search scope; without it, type the whole name.
- Alt+F, or `fittings` (`fit` or just `f` will do), shows what was fitted to the ships the page lists, the newest losses
  first: Tab and Shift+Tab go through them, Enter opens that kill on zKillboard, Esc goes
  back to the search. The kills come from our mirror of zKillboard (api.killmail.space),
  or from zKillboard when that cannot answer, and the names from EVE, straight
  from the app.
- Ctrl+Alt+T goes straight for the fittings: type a pilot, Enter, a ship, Enter, and the ones
  that pilot lost in it are shown. Enter without a ship shows those of all their ships.
- Ctrl+Alt+S looks up a pilot on the screen: drag a box around a row of the overview, the
  selected item, a target or the directional scan. With a ship next to the name, it goes
  straight to the fittings that pilot lost in one; without, to the pilot on zKillboard. One
  pilot at a time. The text is read on the computer itself (`ocr.rs`, with the models in
  `assets/ocr`), and only the names it could be are sent to EVE, to see which exist
  (`glimpse.rs`). A ship whose name was misread or cut off by the column is the closest one the server
  has. A name nobody has is put in the search to correct. Linux picks the
  box through the desktop portal (on Hyprland that needs `slurp` and `grim`), macOS through
  `screencapture`, which asks for the Screen Recording permission once.
- Hole keys act on the last hole jumped and copy the updated bookmark afterwards, so a
  `{mass}` or `{life}` token in your format stays right.
- On a map split over tabs, the app works on the tab that draws the system you are in:
  pastes, signatures and jumps go there. When you move to a system only another tab draws,
  it goes to that tab. A tab picked by hand (the overlay's quick settings, or Settings)
  holds until you move. The website leaves a watched character's jumps to the app on every
  tab of the map.
- The gear in the overlay's header opens its quick settings: which character is mapped
  from, the map and tab, whether jumps copy their bookmark, and how the overlay shows.
- A signature's type is picked with a search, like the website's (`matches_query` in
  `sigs.rs` ports `matchesTypeQuery`; change both together). Enter picks the first match.
- The overlay cannot be typed into and only hears clicks that land on it, so on Wayland
  its popups (the pickers and the quick settings) open in a surface of their own over the
  screen: a click anywhere else or Esc closes them.
- The overlay sits in a screen corner and takes clicks, never the keyboard. With more than
  one monitor, Settings picks the one it is on. On Wayland it
  is a layer-shell surface, which compositors keep above everything (GNOME has no layer
  shell and gets a pop-up window); elsewhere it is a pop-up window.

Default keys: Ctrl+Alt+V pastes the scan, Ctrl+Alt+D deletes what it no longer sees,
Ctrl+Alt+O shows or hides the overlay, Ctrl+Alt+A names the system, Ctrl+Alt+F searches
for a destination, Ctrl+Alt+Z searches zKillboard, Ctrl+Alt+T searches for fittings, Ctrl+Alt+S looks up a pilot on the screen, Ctrl+Alt+B copies the bookmark again, and Ctrl+Alt+R, C and E mark the hole reduced, critical or end of life.
The hole keys wait until a jump's signature is picked.

Closing the window keeps the app running in the tray, overlay and keys included. Click the
tray icon to open the window again; Quit is in its menu. On Linux that takes a
StatusNotifier tray (Waybar, KDE, GNOME with the AppIndicator extension); without one,
closing the window quits. Starting the app while it runs opens that window too, rather
than a second copy.

Sign in with a personal access token from Settings, Tokens on the website. Settings are
kept in `wormholesystems/desktop.toml` in the system's config folder. One that does not
parse is moved to `desktop.toml.broken` instead of being overwritten.

On Linux, global shortcuts go through X11. Under Wayland they fire while an X11 window has
focus, which EVE under Proton is.
To have them everywhere, bind a key in the compositor to
`wormholesystems --run <action>`, which asks the running app to do what a shortcut does:
`paste_scan`, `delete_missing`, `toggle_overlay`, `set_alias`, `destination`, `zkill`,
`fits`, `read_pilot`, `copy_bookmark`, `mass_reduced`, `mass_critical`, `mass_stable`, `eol` or `life_stable`.

## Look

The dark theme follows EVE's Photon UI: near-black frames, a cyan accent, flat outlined
buttons. The light one keeps the website's palette. Both are in `assets/theme.json`, and
the shared pieces (buttons, frames, notices) in `src/ui.rs`. Saira Semi Condensed stands in
for the game's condensed face; it and Inter are bundled from Google Fonts (OFL, licenses
next to them). Class, signature group and hole colors are in `src/theme.rs`, copied from
the website.

## Building

```sh
cargo run --release
```

Linux needs the usual GPUI libraries: on Debian or Ubuntu, `libxkbcommon-dev
libxkbcommon-x11-dev libwayland-dev libxcb1-dev libfontconfig-dev libfreetype-dev
libvulkan-dev`.

It is its own Cargo workspace so the server's builds never need any of that.

## Releasing

CI (`.github/workflows/desktop.yml`) builds and packages Linux x86_64, Windows x86_64 and
macOS (Apple silicon and Intel) on every change here, with cargo-packager (settings under
`[package.metadata.packager]` in `Cargo.toml`). To release, bump `version` in `Cargo.toml`,
merge, then tag that commit:

```sh
git tag desktop-v0.1.0-alpha.1 && git push origin desktop-v0.1.0-alpha.1
```

The tag has to match the version, and a version with a pre-release part (`-alpha.1`) goes
out as a GitHub pre-release. The release gets a setup exe and a portable exe for Windows, a
DMG per Mac, an AppImage and a plain binary for Linux, `SHA256SUMS`, and `latest.json`. It
is never marked as the repo's latest release: that one stays wsctl's, which `install.sh`
downloads.

The app updates itself from those releases (`src/update.rs`). It asks GitHub for the newest
`desktop-v*` release, newer pre-releases included while it is one itself, and offers the
update in the sidebar. Where it runs from the installed exe, the `.app` or the AppImage, it
downloads the signed bundle listed in `latest.json`, checks it against the public key built
in, installs it and restarts; anywhere else it opens the release page. The key pair lives in
the repository's `DESKTOP_UPDATER_PRIVATE_KEY` and `DESKTOP_UPDATER_PRIVATE_KEY_PASSWORD`
secrets and the `DESKTOP_UPDATER_PUBKEY` variable. Losing the private key means existing
installs can no longer update themselves, so keep a copy somewhere safe.

Code is not signed. Windows SmartScreen asks once ("More info", "Run anyway"). On macOS the
app is only ad-hoc signed, so the first start is refused; allow it under System Settings,
Privacy & Security, "Open Anyway".
