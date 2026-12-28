# Desktop: launchers, start at login, tray, Flatpak sandbox

Read this before you change `launchers.rs`, `autostart.rs`, `update.rs`, the tray code in `main.rs` or the Flatpak manifest.

## Opening a page in the store's app

- `launchers.rs` is the only launcher table: which apps a store has (`options()`), their URL schemes, and the links that open a page in them (`link()`, "deep links").
- `has_scheme()` asks the OS what is installed: `xdg-mime` on Linux, the registry on Windows, the app folder on macOS. Each question starts a program, so answers are cached for the session. The `launchers` command clears that cache (`refresh_schemes`).
- Settings and the welcome guide share `launcherPreference` in `app.js`. Settings always lists Auto, the detected apps and Browser for GOG and Epic. The guide skips stores without a detected app. Steam always uses Auto.
- Each store has at most one option, even with several clients installed. Heroic and Lutris have no separate entries. Auto and unavailable choices use the first detected app, then the browser. Choosing Browser leaves the installed app in `options` but clears `chosen`. Refresh both after saving so existing cards use the new choice.
- **`link()` only accepts the store's own domain and plain ids or slugs,** because the address comes from remote data. One exception: a Steam page without an app id is passed on as a whole (`steam://openurl/…`), still only on Steam's own domain. `STORE_DOMAINS` in `app.js` lists the same domains.
- A card can point somewhere else: GamerPower cards link to gamerpower.com. For those, `cardLauncherOpen` opens Steam by app id, and looks Epic and GOG games up by exact title when clicked. DLC & loot get the browser only. Their cleaned title is the base game's, so a lookup would open the wrong page.
- GOG and Epic hot deals are looked up by exact title too, and only on click (`open_deal_in_app`). If nothing matches, the CheapShark link opens in the browser.
- **GOG's own Linux client** (expected around 2027) will probably keep the `goggalaxy://` scheme. If not, change the `native` row in `GOG` and the `("gog", "native")` arm in `link()`. Nothing else needs touching.

## Start when I log in

- The OS entry is the only record of this setting; `config.json` knows nothing about it. It is an autostart file on Linux, a `Run` registry value on Windows and a LaunchAgent on macOS. It starts the app with `--hidden`: tray only.
- In the Flatpak the line is `Exec=flatpak run com.dealdrop.desktop --hidden`.
- On Linux, release builds repair the entry at startup when the app it names is gone (`refresh`). The Flatpak also takes over an entry left by the old AppImage.
- Everything else in that file stays as it is. `Hidden=true`, for example, comes from the desktop's own autostart settings and means "off".

## Tray

- **In the Flatpak the icon file goes in `$XDG_DATA_HOME/com.dealdrop.desktop/tray-icon`** (`tray_icon_temp_dir`), never in `$XDG_RUNTIME_DIR`. Inside the sandbox that folder is a link to a path the host doesn't have, so the panel would show no icon.
- Linux tray icons have no tooltip. The counts are in the menu.
- If the tray can't be created, the app starts anyway, and a `--hidden` start shows the window.

## Flatpak sandbox

- **Whatever must run on the host goes through `flatpak-spawn --host`:** installing an update (`update::install`), asking `xdg-mime` (`has_scheme`), opening launcher links (`host_deep_link_cmd`).
- Launcher links use the host's `xdg-open` and wait at most 5 seconds. A timeout (exit code 124) means the app is still starting, so it counts as opened. Any other failure opens the browser.
- A new host folder needs a `--filesystem=` line in `flatpak/com.dealdrop.desktop.yml`.
- `use_host_dirs` points `XDG_CONFIG_HOME` and `XDG_DATA_HOME` back at the host's folders, so settings and saved UI state are the same files as before the Flatpak. It must run before any thread starts.
- The tray library is built from the `flatpak/shared-modules` git submodule, because the GNOME runtime doesn't have it.
- The app isn't on Flathub: its build needs the network, and it talks to the host's Flatpak to update itself.
