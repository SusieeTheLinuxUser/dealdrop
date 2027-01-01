# TODO / known issues

## Steam Autumn Sale 2027

[Steam's calendar](https://partner.steamgames.com/doc/marketing/upcoming_events) still lists the dates as TBD. Once Valve announces them, update `SALES` in both `src-tauri/src/main.rs` and `renderer/app.js` and set `est: false`. Until then, the estimated dates can trigger a heads-up but cannot start a sale or switch the theme.

## Release signatures

The maintainer still needs to decide whether to sign GitHub release downloads. A checksum from the same release catches a broken or swapped download. If someone compromises the repository, they can replace both the download and its checksum. A signature verified with a trusted key would protect against that.

## Desktop checks

- Check how Plasma displays notifications, free DLC and loot, and seen tags on a real panel.
- Check installed launchers and Epic links, sign-in and token refresh, startup, tray behaviour, Windows appearance and profile permissions. See the [desktop checklist](docs/unverified.md) and [manual steps](TESTING.md#8-unreleased-features-manual-checks).

## Minimize animation on KDE Plasma (Wayland) flies to the pointer

**Cause (confirmed 2026-10-18):** a Plasma bug, not ours. A panel set to *Dodge Windows* / auto-hide is never laid out while hidden, so the taskbar publishes each task button with a width of 0 (`iconGeometry` = `38,1402 0x30`). KWin's Magic Lamp treats that as "no target" and aims at the pointer. Same shape as upstream [KDE bug 513815](https://bugs.kde.org/show_bug.cgi?id=513815) (open). The older bugs 232612, 398541, 342873, 222420 are not this one.

**Workaround:** set the panel's Visibility to **Always Visible**; the animation then goes to the taskbar icon (tested by the maintainer).

The app can't fix it: `xdg_toplevel.set_minimized` has no target rectangle and only the taskbar may call `set_minimized_geometry`. DealDrop already uses `window.minimize()` (`window_minimize` in `main.rs`).

If it still happens with an always-visible panel, file a new bug with 513815 in See Also.
