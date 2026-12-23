# What nobody has tested for real

These parts pass their tests but were never seen working on a real desktop or against a real store event. Say so when you change one. Remove a line once someone has checked it. The steps for checking by hand are in [TESTING.md](../TESTING.md); the headless checks named here are described in [tools/e2e/README.md](../tools/e2e/README.md).

## Windows and macOS

- The maintainer has never run either build. CI only compiles them and runs the unit tests.
- Not tried: installing the unsigned files, finding installed launchers (`has_scheme`), the tray with its tooltip, and start at login (a `Run` registry value on Windows, a LaunchAgent on macOS; only the LaunchAgent text has a unit test).
- Windows may draw its own frame around our window. [TODO.md](../TODO.md) has a possible fix, not applied because it can't be tested on Linux.

## Store behaviour

- **Epic links:** we open `store/p/<slug>`, while the documented address is `store/product/<slug>`. [Heroic issue #3342](https://github.com/Heroic-Games-Launcher/HeroicGamesLauncher/issues/3342) says `/p/` works in the official Windows app. On Linux without that app the browser opens.
- **GOG and Epic sign-in** works with the maintainer's accounts, but follows the launchers' unofficial flows.
- **Sale themes during a real Steam sale:** the switching is tested (`nextTheme` in `selfcheck.mjs`, and `?sale=<key>` in the preview), but nobody has watched the real app do it.

## Linux: checked headless only

| Part | Checked by | Still open |
|---|---|---|
| Notifications: new free game, price target, "sale starts tomorrow" | `tray.mjs`, `price-target.mjs` (needs `STEAM_ID`), `sale-soon.mjs` (release binary only) | how Plasma draws them |
| Free DLC & loot section | `loot.mjs`, with live data | how it looks on a real desktop |
| Closing to the tray marks the open page as seen | `close-to-tray.mjs` | a real Plasma session |
| A `--hidden` start marks nothing as seen | `hidden-start.mjs` | a real Plasma session |

Seen working with the Flatpak in Plasma 6: the tray icon and its menu on a real panel (2026-10-31), and start at login after a reboot in a virtual machine (2026-11-05).
