# Changelog

All notable changes to DealDrop are documented in this file.

## [v0.10.6] - 2026-12-10
- Fixed: Linux Flatpak: a deal's **open in app** button now opens the store's launcher (Epic Games Launcher, Steam, GOG Galaxy) when it is installed, instead of silently ending up on the store website in the browser. The deep link is handed to the host's `xdg-open`, whose exit status is now checked, and a failed hand-off falls back to the browser.
- Fixed: Linux Flatpak: the tray icon was missing. tray-icon ≥ 0.27 canonicalizes the icon directory before reporting it to the panel, and in the sandbox `$XDG_RUNTIME_DIR` is a symlink to the sandbox-only `/run/flatpak`, so the reported path did not exist on the host. The icon file now goes in the host-shared `~/.local/share/com.dealdrop.desktop/tray-icon`.
- Fixed: GamerPower giveaways on the Epic Games Store (e.g. "Wondering Heart") now get the **Epic app** button like Epic's own listings: the card is treated as an Epic item and `open_deal_in_app` builds `com.epicgames.launcher://store/p/<slug>` from the title lookup, falling back to the browser. Steam giveaways from GamerPower get the Steam button via their app id.

## [v0.10.5] - 2026-11-15
- Linux: DealDrop now has its own signed Flatpak repository, so `flatpak update` and Discover / GNOME Software can keep it up to date (see the README for how to add it).
- A copy installed from that repository no longer shows the in-app **Update** button; About says to use `flatpak update` or your software center instead.
- Fixed: starting two updates at once is now refused, so they can't install over each other.

## [v0.10.4] - 2026-11-09
- Flatpak updates are safer: the app now checks the downloaded update against the release's `.sha256` checksum and won't install it if the checksum is missing or doesn't match. Update checks and downloads only follow redirects to GitHub's own addresses.

## [v0.10.3] - 2026-11-08
- Fixed: GOG wishlist: a sale priced in another currency (e.g. EUR) showed its old price in dollars ("$19.99" next to "4.99 EUR"). Both now use the same currency.
- Fixed: the sales calendar showed a Steam sale as over during its whole last day. It now counts as live until the day ends (UTC).
- Fixed: screen readers: filtering Store sales announced "N deals shown". It now says "N store sales shown".

## [v0.10.2] - 2026-11-08
- Fixed: one Steam sale could send "Steam sale started!" more than once when Steam rotated its sale banner. It now notifies once per sale.
- Fixed: a wishlist sale alert with no price shown by the store read "50% off — now  on Steam". It now says "50% off on Steam".
- Fixed: near New Year, a sales calendar range could show the year on one date and not the other.
- Fixed: Linux: "Start when I log in" showed On after you switched it off in KDE's or GNOME's own autostart settings.
- Fixed: GOG wishlist: when GOG's profile or prices request failed, the wishlist showed prices in USD or no prices at all, with no error. It now keeps the last good list and shows the error. An unexpected answer from GOG also shows an error instead of an empty wishlist.
- Fixed: Windows: in the terminal UI (`--tui`) every key acted twice.
- macOS: turning on "Start when I log in" while DealDrop runs from the DMG now asks you to move it to Applications first (the entry stopped working once the DMG was ejected).

## [v0.10.1] - 2026-11-05
- Fixed: **Update** on a system-wide Flatpak install failed with "not allowed for user" and never asked for the password. It now asks. Copies already on v0.10.0 need one update by hand: `sudo flatpak install --system --reinstall --bundle DealDrop_<version>_x86_64.flatpak`.
- Fixed: a giveaway GamerPower still marks active after its end date no longer shows under Free now or counts towards the sidebar and tray numbers.

## [v0.10.0] - 2026-10-31
- Fixed: the sales calendar showed every date a day early west of UTC (the Americas).
- Fixed: Settings → About → **Check for updates** says GitHub couldn't be reached when the check fails, instead of "You're on the latest version." A failed check also no longer hides an update that was already offered.
- Linux: DealDrop is now a **Flatpak** (`DealDrop_<version>_x86_64.flatpak`) instead of an AppImage. Install it once by hand; settings, sign-ins and "Start when I log in" carry over from the AppImage (same `~/.config/dealdrop/`). The AppImage gets no more updates.
- **Update to vX.Y.Z** in the sidebar when a newer release is out (checked at start and every 6 hours). The Flatpak downloads and installs it and restarts; Windows and macOS open the release page.
- Settings → About has a **Check for updates** button that says whether you're on the latest version (or that GitHub couldn't be reached).
- The Flatpak carries AppStream info: software centers show its description, version and links when you open the `.flatpak`, and `flatpak info` shows the version.
- Linux: free games, store sales, hot deals and wishlist games show their **ProtonDB rating** (🐧 Platinum … Borked: how well they run through Proton), and a single-game alert names it ("Hades is free on Steam! · ProtonDB: Platinum"). Looked up by Steam app id, cached for a week; not shown on Windows/macOS.
- Updated dependencies for two TLS certificate advisories (RUSTSEC-2026-0381, RUSTSEC-2026-0382).
- Fixed: with Free DLC & loot on, a DLC Steam gives away (listed under Free to keep as "… (DLC)") no longer shows a second time as a loot card.

## [v0.9.2] - 2026-10-20
- Linux: the AppImage's embedded update info is back to naming the `.zsync` file. v0.9.1 dropped it and Gear Lever then no longer detected the update info (Update management showed an empty source); install v0.9.2 to get automatic update detection again.

## [v0.9.1] - 2026-10-20
- Linux: the AppImage's embedded update info now names the AppImage itself (`DealDrop_*_amd64.AppImage`) instead of its `.zsync` file, so Gear Lever shows a plain file name and compares the release asset's checksum. The `.zsync` is still published so copies installed before this release keep finding updates.

## [v0.9.0] - 2026-10-20
- Fixed: a hand-edited check interval in `config.json` is held to 5 minutes..1 day (a huge value could overflow the poll timer), and edited notification cuts are clamped on load (a `0` could crash the poll).
- Fixed: when `config.json` can't be written (permissions, full disk) the error box says "Settings aren't being saved" instead of silently losing your settings.
- Fixed: signing in to Steam no longer makes GOG and Epic wishlist sales notify again; signing out of an unknown store no longer signs you out of Epic.
- Fixed: the "Steam sale started" notification fires once per sale, even when the banner text changes during it.
- Fixed: store rows with a missing, NaN or negative price, or a blank id or title, are skipped instead of showing $0; GOG wishlist and Epic prices ignore absurd amounts; a 100% off Steam row without an original price no longer shows a broken regular price.
- Fixed: HTML entities in titles (`&#039;`, `&apos;`, `&amp;lt;`) decode correctly, and a title made only of symbols is kept.
- Fixed: an end date that can't be read no longer shows "Ends soon", and a missing price is never a price-target hit.
- Fixed: links reject `localhost.` and `*.localhost`; a GOG username can't redirect the profile link away from gog.com; an empty Steam app id no longer builds a broken `steam://` link.
- Fixed: a slow answer for a wishlist game you clicked earlier no longer overwrites the deal panel; hiding the window or refreshing an account no longer redraws the wishlist under an open price-target editor.
- Fixed: a successful refresh clears an earlier "Couldn't update" error; store sales hidden by a filter keep their "New" tag; a failed settings or accounts read at startup keeps the defaults.
- Fixed: choosing a launcher in Settings, or a refresh that brings the same data, no longer drops keyboard focus.
- Settings: the Notifications rows are spaced evenly.

- Keyboard: **J / K** move to the next / previous item on Hot deals, Store sales, Wishlist and Free now (Enter opens it); listed under `?`.
- Optional **Free DLC & loot** section on Free now (Settings → Free now, off by default): in-game items and DLC giveaways from GamerPower, hideable and searchable, never notified or counted in the badge.
- Wishlist price targets: a game's **Target** button sets "tell me at or below $X"; one notification when its price (or a cheaper offer elsewhere) reaches it, again only after it rises above or the target changes. USD prices only.
- Fixed: wishlist "cheaper elsewhere" stores come from the batched CheapShark game lookup DealDrop already makes, instead of one extra request per game every refresh (up to ~280 at once), the likely cause of CheapShark rate-limiting.
- Fixed: a price target no longer notifies twice when one refresh misses CheapShark's cheaper offer for the game (a failed lookup, or a long wishlist where the game fell outside the lookups); the last offer is kept while the store's own price is unchanged.
- Fixed: leaving Store sales marks only the sales you were shown as seen; new GOG or Epic sales (or a sale that arrives on a tab after you left it) keep their "New" tag and dot until you open their tab.
- Fixed (Linux): "Start when I log in" keeps working after an AppImage update renames the file: if the app the login entry points to is gone, or a newer `DealDrop_….AppImage` sits next to it (AppImageUpdate keeps the old file), the next start points it at the running copy (it used to start nothing, or the old version, while the toggle showed On). A copy run from another folder doesn't take the entry over, and turning DealDrop off in your desktop's own autostart settings is kept.
- Fixed: a game that went free, on sale or into a big deal while hidden no longer notifies as new when you unhide it.
- Fixed: "Reset settings to defaults" keeps your hidden games and price targets (it resets appearance, alerts and interval, as the button says).
- Fixed: a background refresh no longer closes an open price-target editor (and loses what you typed); the list updates when you close it. Leaving the Wishlist with an editor open no longer stops other pages from refreshing.
- Fixed: in a narrow window the Wishlist sidebar item no longer shrinks its icon and "New" dot or spills its on-sale count out of the badge when both are shown.
- Fixed: in a narrow window (720 px or less) the Wishlist "On sale now" rows hide the struck-through original price so the game title has room next to the Target button; screen readers still hear it.
- Fixed: an unreadable `config.json` (cut short by a crash, not valid text, or not readable) is moved to `config.bad.json` (`config.bad2.json`, … if that exists) instead of being overwritten with defaults on the next save, so sign-ins and settings can be recovered by hand; saves are flushed to disk before replacing the old file. If it can't even be moved (e.g. locked by antivirus or a sync tool), DealDrop doesn't save at all that run, and **Copy error** explains why.
- Fixed: if a Steam sale starts or ends while Settings is open, the theme chips update right away (the "· live" sale chip appears or goes) instead of after leaving the page; keyboard focus stays on the theme chip.
- Fixed: while CheapShark is rate-limiting, "Copy error" lists the cooldown once (under Hot deals) instead of repeating it for wishlist prices.
- Fixed: if the Steam sale check fails right after DealDrop starts during a sale (e.g. offline at login), the theme you picked is kept; it used to drop to your base theme and then switch back to the sale theme on the next good check.
- Fixed: after CheapShark rate-limits DealDrop (HTTP 429), every CheapShark request pauses until it allows them again (its Retry-After, else 15 min doubling up to 2 h) instead of retrying each poll and prolonging the block; hot deals and wishlist prices keep their last good data meanwhile.
- Long wishlists (public Steam wishlists can hold 10,000+ games) show 100 games at a time with a "Show more games" button, so the Wishlist page opens and searches quickly; Ctrl+K still jumps to any game.
- Hot deals show the Steam user rating ("92% · Very Positive", just the percent in a narrow window) and can be sorted by "Best rated".
- Fixed: refreshing an Epic sign-in no longer renames the account to "Epic user" or drops the refresh token when Epic leaves them out of the response (which forced a new sign-in later).
- Wishlist games that went on sale since you last looked are tagged "New", with a dot on the Wishlist sidebar item until you've looked; a game whose discount changes (or that goes back to full price and sells again) counts as new again.
- A notification the day before a Steam major sale starts ("Steam Winter Sale starts tomorrow"); toggle in Settings → Notifications.
- Daylight theme: all text meets WCAG AA contrast (FREE, weekend and discount tags, cheaper-store prices, Steam badges, hints, counts and dates are a little darker).
- Search everything with Ctrl+K (⌘K on macOS): one box finds games across Free now, Store sales, Hot deals and Wishlist; Enter jumps to the game on its page.
- Fixed: Steam account names containing "]" (clan tags like "[TAG] Name") are no longer cut short; Epic free games whose listing has a placeholder slug link to the game instead of the generic free-games page.
- Fixed: very large Steam wishlists no longer trip CheapShark's rate limit; GOG wishlist prices in other currencies show their currency and are no longer compared with US-dollar prices.
- Wishlist games on sale at their all-time low (CheapShark) show a "Lowest ever" badge; USD prices only.
- Settings can choose wishlist sale and big-deal notification thresholds.
- Hide games by title across free games, hot deals, store sales, and notifications (hidden wishlist games stay listed but send no sale alerts); manage hidden titles in Settings.
- Hot deals and Store sales tag deals you haven't seen yet as "New", with a dot on the sidebar item until you've looked.
- Hot deals show a "Lowest ever" badge when their price matches CheapShark's historical low.
- CI runs the unit tests and renderer self-check on every push and pull request.
- GOG and Epic CheapShark deals open in their installed launcher after an exact-title lookup, with the CheapShark link as fallback.
- Hot deals can be filtered by store (Steam, GOG, Fanatical…), with a count per store; the choice is remembered.
- Free now: mark giveaways as claimed; claimed games are dimmed, sorted last and left out of the sidebar count.
- Tray icon: the menu has "Free now" and "Wishlist" shortcuts (with counts) that open those pages; on Windows and macOS the tooltip shows the same counts (Linux tray icons have no tooltips).
- Settings → Notifications: "Start DealDrop when I log in" (off by default) starts it hidden in the tray.
- Free now: a "Coming next on Epic" section lists the next free Epic games with the date they turn free (no notification, not counted in the badge).
- Accessibility: after Hide or Unhide, keyboard focus moves to the next row instead of being lost; clearer button names (Unhide, Sign out, launcher choices) and selected states on theme, interval and launcher choices; "New", "Lowest ever" and "Claimed" readable in the Daylight theme; free games say when they end and whether they are claimed to screen readers.

## [v0.8.0] - 2026-10-18
- New: first-run setup guide (theme, notifications, stores) with an optional tour
- New: Steam games that are 100% off to keep now show up with the free games
- New: keyboard shortcuts (press ?), search, sort and minimum-discount filters on deal lists, "Updated N min ago" label
- New: wishlist search, sort and "on sale" filter; free games show when they end
- New: Wishlist shows Steam/GOG/Epic sign-in buttons when no store is connected
- New: your sort and filter choices and the last open page are remembered; "12 of 40" result counts
- Improved: loading placeholders instead of a blank list, smoother page changes, full titles on hover
- Improved: layout uses big windows well; animations respect "reduce motion"
- Improved: the error box sits right under your accounts, so Copy error is always in view
- Security: sign-in tokens are kept out of error messages; a sign-out during a refresh can't bring the old account back
- Improved: a store that fails keeps its last good results instead of emptying the list
- Improved: no burst of notifications on first run
- Improved: keyboard and screen-reader support, stronger text contrast in every theme
- Fixed: Steam sale calendar now uses Steam's published 2026–27 dates
- Fixed: sale themes, sign-out and reset keep the UI in sync
- Improved: themed dropdown menus; the guide's last button starts the tour; GOG games open in GOG Galaxy or the browser (Heroic and Lutris opened an install dialog instead of the store page, so they're gone); Steam hot deals open in the Steam app
- Privacy: fonts are bundled, so the app no longer contacts Google Fonts

## [v0.7.9] - 2026-10-16
- Fixed sidebar profile links to open user profiles properly in-app or browser
- Renamed "Check now" button and menu item to "Refresh all"
- Set minimum window dimensions to 570×420

## [v0.7.8] - 2026-10-16
- Added store logos, category tags, and direct profile links in the sidebar
- Added red error notification box with a "Copy error" button for failed sources
- Implemented custom border resize handles and adjusted minimum window sizing
- Added app icon to the titlebar and system tray

## [v0.7.7] - 2026-10-16
- Embedded AppImage update metadata for Gear Lever and AppImageUpdate integration

## [v0.7.6] - 2026-10-16
- Removed IsThereAnyDeal dependency and requirement for a Steam Web API key
- Added Steam and GOG user avatar images to the sidebar
- Switched deal search to keyless CheapShark API

## [v0.7.5] - 2026-10-16
- Fixed window background transparency so rounded window corners render correctly

## [v0.7.4] - 2026-10-16
- Hardened config file security by setting 0600 permissions upon creation
- Restricted OAuth sign-in windows strictly to HTTPS destinations
- Limited launcher deep links to canonical store domains and safe slugs

## [v0.7.3] - 2026-10-16
- Added X-AppImage-Version desktop entry to display the version number in Gear Lever

## [v0.7.2] - 2026-10-16
- Added an option for rounded window corners in Settings
- Improved error messages when API keys fail validation

## [v0.7.1] - 2026-10-16
- Added application version number display at the bottom of the sidebar

## [v0.7.0] - 2026-10-16
- Added official Windows (.msi) and macOS (.dmg) builds
- Implemented cross-platform launcher detection for Windows and macOS

## [v0.6.2] - 2026-10-16
- Restricted link opening exclusively to validated HTTPS URLs in the default browser
- Locked the main application webview strictly to bundled app UI

## [v0.6.1] - 2026-10-16
- Added launcher preference settings for GOG and Epic Games (Auto, native launcher, or browser)
- Added support for launching GOG games through Heroic Games Launcher and Lutris

## [v0.6.0] - 2026-10-16
- Added 6 base themes and automated seasonal Steam sale themes with canvas effects
- Linked wishlist items directly to the cheapest store via CheapShark
- Added quick-launch buttons to open games directly in installed store desktop clients
- Connected sale calendar entries directly to Steam sale event pages

## [v0.5.0] - 2026-10-16
- Rewrote backend in Rust using Tauri 2 for lower memory usage and improved performance
- Added dedicated Store Sales page for Steam, GOG, and Epic Games discounts
- Added GOG and Epic Games account sign-in and wishlist synchronization
- Added verification of Steam OpenID authentication assertions

## [v0.4.0 / v0.3.0] - 2026-05-11
- Fixed Steam OpenID login callback handling
- Improved Steam wishlist synchronization and price parsing

## [v0.2.1] - 2026-04-21
- Added game deal panel to wishlist items with live deal fetching

## [v0.2.0] - 2026-04-21
- Overhauled Electron desktop application core files and UI rendering

## [v0.0.1] - 2026-04-20
- Initial release tracking free games, store sales, and Steam wishlists with notifications
