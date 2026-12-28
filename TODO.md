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

## Desktop checks (2026-12-26)

- **Launchers.** The old Windows `reg query HKCR\<scheme> /ve` succeeded for a description alone. Check the URL Protocol marker and open command instead. The macOS filesystem test caught an incomplete `Steam.app` being offered. All three launchers now need a `Contents/Info.plist` file in the system or user Applications folder. The macOS runner passed that bundle test and the `plutil` LaunchAgent check on 2026-12-26.
- **Windows frame.** In the [Windows runner test](https://github.com/SusieeTheLinuxUser/dealdrop/actions/runs/51979076175/job/160717351516), a hidden 980×660 client measured 996×669 outside with the native shadow and 980×660 without it. Disabled the shadow only on the Windows main window. First paint was invisible, so leave `no_redirection_bitmap` alone.
- **Seen tags.** Both offline checks passed in virtual KWin with one test deal. A rate-limited CheapShark reply previously made the shown-window check fail because an empty feed correctly preserves the previous IDs.
- **Still manual.** [The desktop checklist](docs/unverified.md) separates the registry, bundle and login tests from real launcher links (including Epic), sign-in, tray, installation, Windows appearance and profile permissions.
