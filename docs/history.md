# History: why some things are the way they are

Only dated notes that still explain something. What changed in each version is in [CHANGELOG.md](../CHANGELOG.md).

- **2026-10-16, v0.7.6: IsThereAnyDeal removed.** It needed the user's own API key, and setting that up kept failing. Hot deals come from CheapShark only since then.
- **2026-10-18, v0.8.0: Heroic and Lutris removed for GOG.** Their links opened an install dialog instead of the store page. GOG Galaxy is the only choice left.
- **2026-10-31, v0.10.0: AppImage replaced by the Flatpak.** The Flatpak uses the same settings and saved UI state, and takes over the AppImage's login entry. That is why `use_host_dirs` and the entry repair in `autostart.rs` exist.
- **2026-11-05, v0.10.1: system-wide updates fixed.** They had never worked; a test in a clean Plasma machine showed it. They go through `pkexec` since then.
- **2026-11-08, v0.10.2: `main` and `dev` joined again.** PRs #6 to #8 had gone to `main` by mistake and the branches split. One merge commit repaired that, with the linear-history rule switched off for a moment. That is why PRs only go to `dev`.
- **2026-11-09, v0.10.4: first release with checksums.** The exact bundle that had been tested was published by hand, instead of building it again.
- **2026-11-15, v0.10.5: the signed Flatpak repo starts.** Copies installed from a bundle keep updating through the app's own button.
- **2026-12-08: CheapShark ids are looked up one by one.** `games?steamAppID=` had been given lists, but it only answers the first id, so most of a wishlist got no prices from other stores.
- **2026-12-10, v0.10.6: the tray icon file moved to `$XDG_DATA_HOME`.** Since version 0.27 the `tray-icon` library reports the real path of its folder. In the sandbox that path doesn't exist on the host, so the icon was gone. The same version opens launcher links through the host's `xdg-open`.
- **2026-12-20: sale detection uses the calendar.** Steam stopped sending its sale banner during major sales, so the app said "no sale" in the middle of one.
