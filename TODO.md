# TODO / known issues

## Next up

Left over from the 2026-10-18/19 overnight work (shipped in v0.9.0):

- **Cleanup done 2026-10-21** (date math, test SteamID, parser defaults, `loadJson`/`saveJson`, `makeHideButton`). Deliberately left: merging `keep_prices` into `carry_cheapest` (risks re-arming price targets); an `X-DealDrop-Exe` key in `autostart.rs` (changes the on-disk entry and still needs the `Exec=` reader for old ones); parsing CheapShark bodies once (mostly test churn); `settingRow`/dialog helpers (save about a line each).
- **Check for real** (see [docs/unverified.md](docs/unverified.md) and TESTING.md §8): notifications as Plasma shows them (sending is checked by `tools/e2e/`).
- **Flatpak start at login and self-update: done 2026-11-05** in a clean Plasma 6.8 VM, against the real v0.10.0 release: user and system-wide updates, offline, cancelling the password prompt, **Check for updates**, settings surviving, a real reboot into the tray, turning it off, taking over an AppImage entry. This found the system-wide update never worked (fixed in v0.10.1).
- **Tray on a real panel: done 2026-10-31** on the v0.10.0 Flatpak in Plasma 6: the icon shows and its menu reads Open DealDrop, Free now (23), Wishlist (70), Refresh all, Quit.
- **Rerun with the desktop unlocked: done 2026-10-31** on the v0.10.0 Flatpak: `flatpak.mjs`, `hidden-start.mjs`, `tray.mjs` and `close-to-tray.mjs` all pass.
- **Self-update hardening:** the bundle's `.sha256` check and the GitHub-only redirect list shipped in v0.10.4 (a checksum from the same release only catches a broken or swapped download, not a compromised repo; a signature would). The backend also refuses a second `install_update` while one runs (v0.10.5).

## Minimize animation on KDE Plasma (Wayland) flies to the pointer

**Cause (confirmed 2026-10-18):** a Plasma bug, not ours. A panel set to *Dodge Windows* / auto-hide is never laid out while hidden, so the taskbar publishes each task button with a width of 0 (`iconGeometry` = `38,1402 0x30`). KWin's Magic Lamp treats that as "no target" and aims at the pointer. Same shape as upstream [KDE bug 513815](https://bugs.kde.org/show_bug.cgi?id=513815) (open). The older bugs 232612, 398541, 342873, 222420 are not this one.

**Workaround:** set the panel's Visibility to **Always Visible**; the animation then goes to the taskbar icon (tested by the maintainer).

The app can't fix it: `xdg_toplevel.set_minimized` has no target rectangle and only the taskbar may call `set_minimized_geometry`. DealDrop already uses `window.minimize()` (`window_minimize` in `main.rs`).

If it still happens with an always-visible panel, file a new bug with 513815 in See Also.

## Release status

- Since the Flatpak move: Linux Flatpak first, then Windows `.msi` and universal macOS `.dmg` from CI.
- **Sale themes in a live sale: done 2026-12-24** in the Steam Winter Sale, with the release app headless and its clock moved to the sale's first and last hours: the notice and the theme come after 18:00 UTC on 17 December, your own theme is back after 18:00 UTC on 4 January. Steam's reply doesn't name the sale, so the dates in `SALES` decide. Autumn 2027 is still an estimate there (Steam says "TBD"): no "sale started" notice and no theme until its real dates are in `main.rs` and `app.js`.
- Unverified end to end: launcher detection on Windows/macOS (desk research says `reg query HKCR\<scheme> /ve` and the app-bundle paths are right, not tested on a real machine). The Epic deep link `store/p/<slug>` is reported valid alongside the documented `store/product/<slug>` (not tested on Epic's launcher).

## Windows window frame (unverified, needs a real Windows machine)

Desk check (2026-10-18): the main window is undecorated + transparent and never calls `.shadow(..)`. In tao 0.37.1 the Windows shadow defaults to on, which may draw a native frame/white border and fight the 14px CSS corners. Candidate fix, **not applied** because it can't be tested on Linux: build the window with `let mut w = …transparent(true);` then `#[cfg(windows)] { w = w.shadow(false).no_redirection_bitmap(true); }` before `.on_navigation(..).build()` (add `#[allow(unused_mut)]` for Linux). Check on Windows first: is there a frame, are the corners clean, is there a ghost titlebar (Tauri issues 14764 / 14859), is there a first-show flash? Also check: toast from the Start Menu shortcut, `navigator.clipboard.writeText` from `tauri.localhost`, config.json ACL.
