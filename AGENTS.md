# AGENTS.md

DealDrop is a Tauri 2 desktop app: Rust backend (`src-tauri/`) + plain HTML/CSS/JS UI (`renderer/`, no bundler).
It polls store APIs, shows free games / store sales / hot deals / wishlists, and sends desktop notifications from the tray.

## Layout

| Path | What |
|---|---|
| `src-tauri/src/main.rs` | App state, persistence (`config.json` in the OS config dir: `~/.config/dealdrop` / `%APPDATA%\dealdrop` / `~/Library/Application Support/dealdrop`), poll loop, notifications, tray, Tauri commands (see Backend notes) |
| `src-tauri/src/sources.rs` | Every no-account HTTP source (Steam, GOG, Epic free, GamerPower giveaways + loot, CheapShark) + offline parser fixtures + live smoke tests |
| `src-tauri/src/stores.rs` | Sign-in window + Steam/GOG/Epic auth, GOG & Epic wishlists, Epic sales |
| `src-tauri/src/autostart.rs` | "Start when I log in": per-OS entry (XDG autostart file / `Run` registry value / LaunchAgent) that runs the app with `--hidden` (tray only); the OS entry is the only record of the setting. In the Flatpak the Linux entry is `Exec=flatpak run com.dealdrop.desktop --hidden`. `refresh()` (Linux, release builds only, on a thread at startup) repoints an entry whose quoted app path is gone; the Flatpak always takes over a quoted (AppImage-era) entry; everything else in the file (e.g. `Hidden=true`) is kept |
| `src-tauri/src/update.rs` | Flatpak detection (`/.flatpak-info`), `use_host_dirs` (points `XDG_CONFIG_HOME`/`XDG_DATA_HOME` back at the host's folders so config.json and webview storage are the AppImage-era files) and the self-update: `flatpak-spawn --host flatpak install --user/--system --reinstall --bundle`, then a host helper waits for this instance (`flatpak ps`) to exit and runs `flatpak run` |
| `flatpak/` | `com.dealdrop.desktop.yml` (manifest: GNOME 51 runtime, builds with the Rust SDK extension and network; libayatana-appindicator from the `shared-modules` git submodule for the tray), the desktop file and the AppStream metainfo (`@VERSION@`/`@DATE@` filled in at build time from `Cargo.toml`) |
| `src-tauri/src/launchers.rs` | Open-in-launcher table, per-OS install detection, deep links |
| `src-tauri/src/tui.rs` | Optional read-only terminal UI (`dealdrop --tui`) for public free games, hot deals, and store sales |
| `.github/workflows/ci.yml` | Every push to `dev`/`main` and every PR → `cargo test` + `node tools/preview/selfcheck.mjs` on Linux, `cargo test` on Windows and macOS |
| `.github/workflows/release.yml` | Manual dispatch → builds Windows .msi + macOS .dmg and attaches them (each with a `.sha256`) to an existing release |
| `scripts/release-linux.sh` | Builds the Flatpak bundle `DealDrop_<ver>_x86_64.flatpak` + its `.sha256` (in `src-tauri/target/flatpak/`) and publishes them to the release (`NO_UPLOAD=1`: build only), then runs `publish-flatpak-repo.sh` |
| `scripts/publish-flatpak-repo.sh` | Signs the built Flatpak into the public OSTree repo and force-pushes it as the single commit on `gh-pages` (see "Flatpak repo") |
| `renderer/api.js` | `window.api` → Tauri `invoke` bridge (the only place the UI calls backend commands; `app.js` also calls two Tauri window/app APIs directly) |
| `renderer/app.js` | All UI rendering. `renderer/index.html`, `renderer/style.css`, `renderer/onboarding.js` / `onboarding.css` (first-run guide + tour) |
| `tools/preview/` | Dev-only browser preview harness with a local mock Tauri bridge; never bundled. Mock flags: `?stress=1&accounts=1&bigwishlist=1&sale=<key>` (also `errors`, `empty`, `stale`, `onboarded`, `update`; see its README). `selfcheck.mjs` asserts the pure helpers in `app.js` |
| `tools/e2e/flatpak-repo.sh` | Signed Flatpak repo, end to end, on 127.0.0.1 in a throwaway `FLATPAK_USER_DIR`: install, start, update, and refusing a tampered, wrongly signed or unsigned repo. `E2E_OLD_BUILD=1` with a build older than the latest release also checks the update button on a repo and a bundle install (`update-origin.mjs`) |
| `tools/e2e/` | Dev-only headless checks of the real release app: `run.sh <check.mjs>` isolates it (temp home, private D-Bus, `kwin_wayland --virtual`) and the check drives the webview through WebKitWebDriver (see its README). `DEALDROP_BIN=tools/e2e/flatpak.sh … flatpak.mjs` drives the installed Flatpak |

## Backend notes

- **Persistence:** `load_db` moves an unreadable `config.json` aside to `config.bad.json` (`config.bad2.json`, … never overwriting an earlier one) and starts from defaults. If it can't be moved, `CONFIG_STUCK` is set: nothing is saved that run, and **Copy error** says why. A config write that fails later (permissions, full disk) is kept in `AppState.save_error` and shown the same way until a write succeeds.
- **Seen/notify bookkeeping** (`seen_free_ids`, `seen_sale_ids`, `seen_deal_ids` in `Db`): `remember_*` records hidden items as seen too, so unhiding one never notifies it as new. Hidden games are filtered out of notifications (`is_hidden`), not out of bookkeeping. `seen_free_ids` is a pruning threshold, not a hard cap: once per poll — and only when no free-game source failed that poll — past 20 000 entries, only still-listed ids are kept (a current feed with more ids than that keeps all of its own ids). Pruning is skipped while any free-game source fails that poll, so during a longer outage the history can grow past the cap until all sources answer again; the next fully successful poll prunes it back. That pruning can also drop a hidden game's id, so unhiding and relisting it after the threshold may notify it as new. First-run seeding is per source (`Db.primed_sources`: "epic", "steam", "steam-ftk", "gamerpower", "steam-fw"): on a fresh install each free-game source's ids are recorded silently on that source's first success (`priming_plan`), and only seeded sources notify — so one source that keeps failing no longer blocks priming and free-game alerts. An upgraded config counts every source as seeded and notifies right away — legacy means the old `primed` flag, or seen ids stored while no per-source seeding had happened yet (`legacy_priming`); ids seeded per source must not flip a fresh install into legacy mode. The stored snapshot is tagged with the account generation it was polled at (`snapshot_is_current`): a waiting poll caller or `fetch_data` only takes it when it matches the current generation, so a sign-in during an in-flight poll forces a fresh poll instead of handing back the previous account's snapshot.
- **Price targets:** `Settings.price_targets` (`"store:id"` → USD, `normalize_targets`) and `Db.fired_targets` (key → the target that fired). `target_hits` fires once per target; it re-arms when the price rises above it or the target changes — unless CheapShark gave no answer for that item this poll (`unanswered`), in which case the fired state is kept, so the first poll after a restart or a sign-in during a CheapShark outage doesn't re-arm and notify again when CheapShark answers. Reset settings keeps hidden games and targets. Sign-in keeps the last good snapshot minus that store's wishlist rows (`signin_cleared_snapshot`) and starts a fresh poll, so a failed poll right after sign-in still has last-good data.
- **CheapShark:** every request goes through `cheapshark_get`, which shares one 429 cooldown (`CS_COOLDOWN`: Retry-After, else 15 min doubling to 2 h) and fails without touching the network while blocked; the poll keeps last good data, and `price_failure` drops the wishlist copy of the cooldown error so it shows once. `games?steamAppID=` takes a SINGLE appid (a list answers only the first), so appid → CheapShark gameID is one request per appid, cached in `Db.cs_appids` (and title → gameID in `Db.cs_titles` for items without an appid) with the same week/30-day rules as `proton`, at most `CS_LOOKUP_PER_POLL` new keys per group per poll, 4 at a time; `cs_lookup_keys` orders them most-discounted-first. The batched `games?ids=` lookup (25 gameIDs per request, 4 at a time) then answers every resolved game in one pass — its answer carries each game's offers in `deals[]` (there is no root `cheapest`/`cheapestDealID`; those belong to the `steamAppID=` search shape), so the cheapest offer is derived as the minimum valid `deals[].price` kept with its dealID and storeID, alongside the all-time low. `attach_cheapest_in` takes those maps and returns only the items CheapShark gave no answer for (failed batch, game not in the answer, past the caps, unknown store; a cached confident "no such game" counts as answered, so targets on it may re-arm — only failed/deferred lookups stay protected), and `carry_cheapest` keeps their last offer while the store's own price is unchanged, so a missed lookup doesn't drop an earlier offer or re-arm a price target; any item with an unchanged price also keeps its last lowest-ever when none came back; `carry_deal_lowest` does the same for hot deals (same dealID and price).

- **ProtonDB (Linux only):** `proton_tiers` in `main.rs` looks up `protondb_tier` (`sources.rs`, the public `reports/summaries/<appid>.json`; 404 = no rating) for every Steam appid listed, at most `PROTON_PER_POLL` per call (called twice per poll), 4 at a time, and caches the answer in `Db.proton` for a week (dropped after 30 days unlisted). `Snapshot.proton` (appid → tier) feeds the 🐧 tags in `app.js` (`protonTag`; only the five known tiers render) and single-game notifications (`proton_suffix`). A failed lookup keeps the old entry and only logs: it's not worth an error box.
  Games listed without a Steam appid (Epic free games, GOG/Epic sales and wishlists, CheapShark deals without `steamAppID`; not loot) are matched by title first (`steam_matches` in `main.rs`): `steam_appid_for_title` (`sources.rs`) asks Steam's `api/storesearch` (not CheapShark, so its 429 budget stays for prices) and `pick_steam_match` accepts only one app whose `norm_title` (lowercase, ™®© dropped, punctuation as spaces) is equal, else one equal after `base_title` drops a single purchase-tier suffix (Deluxe/Gold/Ultimate/GOTY… Edition; never Definitive/Remastered, often separate apps); two apps → no match. A wrong badge is worse than none. Answers are cached by normalised title in `Db.steam_ids` (same week/30-day rules, shared `proton_cached`, but at most `STEAM_MATCH_PER_POLL` = 20 searches per call: they share Steam's rate limit with the sales and wishlist fetches), the matched appid is never written into the item's `app_id`, and `Snapshot.steam_ids` (title → appid) lets `protonTier(appId, title)` and `proton_suffix` fall back to it.

## Commands

```bash
cd src-tauri
cargo check                                          # fast compile check
cargo test -- --ignored --nocapture --test-threads=1 # live API smoke tests (needs network)
cargo tauri dev                                      # run the app (needs `cargo install tauri-cli`)
NO_UPLOAD=1 ../scripts/release-linux.sh             # Flatpak bundle → src-tauri/target/flatpak/
./target/release/dealdrop --tui                      # terminal UI (Windows release builds have no console)
```

## Branches

- `main` = what has been released (the fallback; every release is also a `vX.Y.Z` tag). Don't commit work-in-progress to it.
- `dev` = day-to-day work. Commit and push here, and open PRs against `dev`, never `main` (PRs #6–#8 went to `main` by mistake and the branches split; v0.10.2 joined them with a one-off merge commit, pushed with the linear-history rule switched off for a moment); to release, fast-forward `main` to `dev` (`git switch main && git merge --ff-only dev && git push`), then follow Releasing below and switch back to `dev`.
- GitHub rulesets: `main`/`dev` can't be deleted or force-pushed and need linear history (PRs merge by rebase or squash; merge commits are off). `v*` tags can't be moved or deleted.

## Releasing — ALWAYS all three platforms

Every release ships **Linux Flatpak + Windows .msi + macOS .dmg (universal: Intel + Apple Silicon)**. The file names matter: the in-app update check (`asset()` in `sources.rs`) only offers a release once this platform's `DealDrop_<ver>_x86_64.flatpak` / `DealDrop_<ver>_x64_en-US.msi` / `DealDrop_<ver>_universal.dmg` is attached. Never release just one.

**Every release from v0.10.4 on must also attach a `.sha256` next to each file** (`DealDrop_<ver>_x86_64.flatpak.sha256` etc., `sha256sum` format with the bare file name). `release-linux.sh` and `release.yml` publish them; if you upload a file by hand, upload its `.sha256` too. The Flatpak's self-update (`download` in `sources.rs`) refuses a bundle without a matching checksum, and it only installs releases newer than itself, so a missing `.sha256` is an error, not a fallback. Releases up to v0.10.3 have none, which is fine: no checksum-checking build ever installs them.

1. On `dev`: bump the version in all three places (see Rules); update the docs; commit; then fast-forward `main` to `dev` and push both.
2. **Linux first:** `RELEASE_NOTES="…" scripts/release-linux.sh` builds the Flatpak bundle inside the GNOME SDK and publishes it to the release. Needs `flatpak` and `flatpak-builder` (or the `org.flatpak.Builder` Flatpak); the SDK and Rust extension are installed per-user from Flathub. It then signs the build into the Flatpak repo (`publish-flatpak-repo.sh`), so repo installs get it from `flatpak update`/Discover. The maintainer tests it. Bundle installs see it on their next check (start, then every 6 h) and offer **Update to vX.Y.Z**.
3. **Only after the Linux build is confirmed working:** `gh workflow run release.yml -f tag=vX.Y.Z` — `.github/workflows/release.yml` builds the Windows .msi and macOS .dmg on GitHub runners and attaches them to that same release. (Windows/macOS can't be built locally on Linux; don't ship them for a build that's known broken.)
4. Check the release has all three assets and their three `.sha256` files before announcing it.

Testing before publishing (how v0.10.4 was done):

- `release-linux.sh` rebuilds on every run, so to publish the exact bundle you tested: build with `NO_UPLOAD=1`, test it, then fast-forward `main` and run the script's own `gh release create … --target main` line by hand, then `scripts/publish-flatpak-repo.sh` (it signs the build already in `src-tauri/target/flatpak/repo`, no rebuild). `main` and `v*` tags can't be moved back, so test before moving them.
- Test without touching an installed copy: `export FLATPAK_USER_DIR=$(mktemp -d)`, `flatpak install --user --noninteractive -y --bundle <file>`, then `DEALDROP_BIN=tools/e2e/flatpak.sh tools/e2e/run.sh tools/e2e/flatpak.mjs` (`flatpak.sh` keeps that variable; `flatpak.mjs` passes on a locked desktop). It doesn't run an update: installing needs `flatpak-spawn --host`, which its private bus doesn't have. The `.sha256` check has unit tests in `sources.rs`; a real install isn't tested here.
- The signed repo: `TMPDIR=<big enough folder> tools/e2e/flatpak-repo.sh` after a build. It uses throwaway keys unless `E2E_GPG_HOME` names one.
- Keep a build from taking over the PC: `nice -n 10 taskset -c 0-5 scripts/release-linux.sh`. flatpak-builder and Cargo both follow the CPU mask.
- `gh workflow run` uses `release.yml` from `main`, so fast-forward `main` first. The `.msi.sha256` has a `*` before the file name (Git Bash's `sha256sum`); `sha256sum -c` accepts it.

Builds are unsigned: Windows SmartScreen ("More info → Run anyway") and macOS Gatekeeper (right-click → Open, or `xattr -dr com.apple.quarantine /Applications/DealDrop.app`) will warn on first launch.

Platform code: launcher detection (`has_scheme` in `launchers.rs`) is per-OS via `cfg` — `xdg-mime` on Linux, a registry query on Windows, an app-bundle check on macOS. Keep any new OS-specific code behind `cfg` so all three keep compiling.

## Flatpak repo

`https://susieethelinuxuser.github.io/dealdrop/` is a GPG-signed OSTree repo: `repo/`, `dealdrop.flatpakrepo` and `com.dealdrop.desktop.flatpakref`. GitHub Pages serves the root of the `gh-pages` branch. `publish-flatpak-repo.sh` starts from what's on that branch, adds the new build (keeping 3), and force-pushes one commit, so old objects don't pile up in clones. No workflow or CI secret is involved.

- **Signing happens on the maintainer's PC**, where the Flatpak is already built. The key is `DealDrop Flatpak Repo` (fingerprint `EE8C2F121453708D49272956C834AC19F6C137D8`, no email, no passphrase, no expiry), in its own GnuPG folder `~/.local/share/dealdrop-flatpak-gpg` (mode 700). Never print it, commit it, or hand it to a subagent.
- **Public key:** `flatpak/dealdrop-repo.gpg`; the script embeds it in both descriptor files and signs with the key it names. Never turn GPG verification off, in the repo, docs or tests.
- **New PC or lost folder:** `mkdir -m 700 ~/.local/share/dealdrop-flatpak-gpg && gpg --homedir ~/.local/share/dealdrop-flatpak-gpg --import <backup .asc>`. A lost key can't be replaced quietly: every user would have to re-add the remote with a new key.
- **`RuntimeRepo` only works in the `.flatpakref`**: Flatpak ignores it in `.flatpakrepo`, so the `.flatpakref` is the install path for people without Flathub.
- **Switching an existing install** needs `flatpak remote-add` + `flatpak install --reinstall dealdrop …` (README). `--reinstall` with the `.flatpakref` URL fails with "already installed".
- **Repo installs get no in-app Update button:** the bundle isn't signed, so the signed remote would refuse it. When a release is on offer, `check_update` asks the host for this copy's origin (`update::from_repo`, the right `--user`/`--system`, 5 s limit, no cache); origin `dealdrop` sets `Update.via_repo`, the UI hides the button (`offeredUpdate`), About says to use `flatpak update`, and `install_update` refuses. No answer from the host counts as a bundle install: a bundle user must never silently lose updates, and a repo user only gets the old error until the next check.

## Themes & sale themes

- Themes are CSS variable sets keyed by `html[data-theme="…"]` in `renderer/style.css`; the JS lists live in `renderer/app.js` (`BASE_THEMES`, `SALE_THEMES`). Add a theme in both places.
- `live_sale` (from `detect_steam_sale`, the Steam spotlight banner) drives sale themes: first sight of a themed sale sets `settings.theme` + `lastSaleTheme`; a user's own pick afterwards sticks across restarts; when the sale ends the theme falls back to `baseTheme`. A sale detected without a themed banner (the spotlight rotated) is still reported, with the generic key `steam-sale`, so the UI keeps the sale theme while the sale is on instead of reading it as ended (`nextTheme` in `app.js`). If the first detected key is the generic `steam-sale` (no themed banner seen yet), `nextTheme` changes nothing — no sale theme is set until a themed key arrives.
- Falling-glyph effects live in `startFx` (canvas `#fx`); they respect `prefers-reduced-motion` and the `effects` setting.
- CSP forbids inline handlers (`onerror=`, `onclick=`): use listeners (see the global `error` handler for images, `data-href` for links).

## UI notes

- **Errors:** every source that fails lands in `Snapshot.source_errors` (built by `failure()` in `main.rs`, text capped at 400 chars; hot deals use `deals_error`, wishlists `wishlist_errors`) and the sidebar shows only a red "Something went wrong" box with a **Copy error** button (`renderErrors` / `copyError` in `app.js`), below accounts and above navigation. Never print raw error text in the sidebar; healthy state shows nothing.
- **Window:** it has no OS frame, so edges/corners are our own `.rz` handles calling `startResizeDragging` (permission `core:window:allow-start-resize-dragging`); corners are bigger than edges so they win. Min size is 570×420; below the content's size the main area scrolls **vertically only**. Never add horizontal scrolling: shrink the sidebar (`clamp()` width) instead.
- **Accounts:** sidebar rows show the store avatar (Steam, GOG) or the store logo (`logo()` / `LOGO_PATH` in `app.js`, simple-icons, CC0); clicking the name/avatar opens `Acct.profile_url` through `open_in_app` (Steam client if installed, else browser). Epic has no public profile page, so it links to the account page.
- The titlebar logo is `renderer/logo.png` (a copy of `src-tauri/icons/64x64.png`, same art as the tray icon); keep them in sync if the icon changes.

## Launchers

`src-tauri/src/launchers.rs` is the single table of launchers per store (`options()`), their URL schemes, and the deep links (`link()`, unit-tested). `has_scheme()` asks the OS which are installed (`xdg-mime` / Windows registry / macOS app bundles); "Auto" prefers `native`, then the browser, and the user can force one (or the browser) in Settings → Launchers (`launcherGog` / `launcherEpic`). GOG offers only GOG Galaxy; saved Heroic/Lutris preferences fall back to the first installed option.

GOG/Epic CheapShark deal titles are looked up on click only; exact matches open through the configured launcher and misses keep the CheapShark browser redirect.

- **GOG native Linux client (expected ~2027):** assumed to keep the `goggalaxy://` scheme. If it uses another, change the `native` row in `GOG` and the `("gog", "native")` arm in `link()` — nothing else needs touching.

## Rules

- **External URLs shown to the user must be clickable.** Any external service URL presented in the UI (hints, errors, docs, sign-up pages) must be an actionable hyperlink/button using a hard-coded, reviewed HTTPS URL where possible. Never make the user type or copy a URL by hand (`<a data-href="https://…">`, handled by the delegated click listener in `renderer/app.js` → `open_url`).
- **Opening links is centralised and validated.** All links open in the user's default browser via `open_url` / `open_in_app` (`main.rs`), which accept only plain `https` URLs with a real hostname (`safe_https`: no `file:`/`javascript:`/custom schemes, no embedded credentials, no IPs/localhost). Never open a URL any other way, and never render remote content in an in-app webview.
- **The main webview is locked to the bundled UI** (`on_navigation` in `main.rs`) and only the `main` window has IPC permissions (`capabilities/default.json`); the Steam/GOG/Epic sign-in windows load the stores' own pages with no access to Tauri APIs.
- **Security-sensitive destinations** (API-key, sign-in and account pages) use only the service's canonical official domain, hard-coded in the source. Never build such a URL from remotely fetched content, and never put it in a plain-text message that could be mistyped (typosquatted sites have served malware this way).
- No secrets in the repo. The app has no API keys; sign-in tokens live only in the user's config file.
- Hot deals come from CheapShark only (IsThereAnyDeal was removed: its key setup kept failing for users). Avatars: Steam (public profile XML) and GOG (`userData.json`); Epic has no public avatar API.
- GamerPower attribution in the UI must remain an active link to [GamerPower](https://www.gamerpower.com). CheapShark offer links must use its redirect URLs, and requests need a descriptive User-Agent.
- **Secrets never go in URLs.** Send tokens/keys in headers, and strip URLs from `reqwest` errors that could carry one (`e.without_url()`). Deep links (`launchers::link`) only accept the store's own domain and plain slugs. Escape every remote string put into `innerHTML` (including attribute values).
- **Rounded window = transparent window.** `main.rs` builds the window `.transparent(true)`; `html`/`body` stay transparent and `#app` paints the background (and gets the radius when `data-round="on"`). Don't give `body` a background colour: with a transparent `<html>` it spreads over the whole canvas and squares the corners off again. macOS needs `macos-private-api` (enabled in `Cargo.toml` / `tauri.conf.json`).
- **Fonts are bundled** (`renderer/fonts/`, DM Sans + DM Mono, OFL licences alongside). Never link a font CDN: the CSP is `font-src 'self'` and the webview must not contact third parties. Latin subset only.
- **First-run tour:** `settings.onboarded` (Rust `Settings`) stays false until the tour is finished or skipped; keep any new setting the tour touches in both `Settings` and the JS defaults so `saveSettings` never drops it.
- No telemetry. All external calls go through `sources.rs` / `stores.rs`; the webview never calls external APIs.
- JSON sent to the UI is camelCase (`#[serde(rename_all = "camelCase")]`); keep it in sync with `renderer/app.js`.
- Config keys in `Db` deliberately match the old Electron `electron-store` names so upgrades keep settings.
- Each source returns `Result`; the poll keeps the last good data when one fails and surfaces errors in the UI where it matters (hot deals, wishlists).
- When an upstream API changes, fix it and extend the matching `#[ignore]` live test in `sources.rs`.
- Wishlist items get `cheapest` from CheapShark (`attach_cheapest`) when another store is strictly cheaper; the UI opens that link first.
- Version lives in three places: `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`, the User-Agent in `sources.rs`. The update check compares the `releases/latest` redirect's `vX.Y.Z` tag with `CARGO_PKG_VERSION`.
- **Updates:** checked through the `github.com/…/releases/latest` redirect, never the API (60 requests/hour per IP, easily used up behind a shared address). Only a Flatpak installed from a bundle installs updates itself (repo installs: see "Flatpak repo"), and only from this repository's `releases/download/v<ver>/` URL; the UI never passes a URL to `install_update` (it re-checks). The bundle must match the release's `<file>.sha256` (fetched first; missing, malformed or mismatched → no install, error shown), and `update_client()` only follows redirects to `UPDATE_HOSTS` (`github.com`, `objects.githubusercontent.com`, `release-assets.githubusercontent.com`, where GitHub serves assets today). Other builds open the release page. A system-wide install goes through `pkexec flatpak install`: flatpak's own polkit prompt can't be used here, because `-y` turns it off ("InstallBundle not allowed for user") and without `-y` flatpak answers its "Proceed?" with no when there's no terminal.
- **Flatpak sandbox:** anything that must reach the host goes through `flatpak-spawn --host` (`update::install`, `has_scheme`'s `xdg-mime`); the tray icon file goes in `$XDG_RUNTIME_DIR/app/<id>` (the only runtime folder the host can read). A new host path needs a `--filesystem=` line in the manifest.

## Known issues

See [TODO.md](TODO.md) (e.g. the KDE minimize animation flying to the pointer instead of the taskbar icon: a Plasma-side problem, not fixable from the app).

## Known unverified paths

- Windows and macOS builds are CI-built only (not yet run by the maintainer on those OSes); their `has_scheme` detection and the unsigned-install flow are untested.
- Start at login on Windows (`reg add` of a `Run` value) and macOS (LaunchAgent plist with `RunAtLoad`) has not been run on a real machine (only the plist text is unit-tested; see [TESTING.md](TESTING.md)). Linux was run for real on 2026-11-05 (Flatpak, Plasma 6 VM, after a reboot).
- GOG/Epic wishlist sign-in works for the maintainer's accounts but follows the launchers' unofficial OAuth flows; if one breaks, the UI shows the error above the wishlist.
- Epic's `store/p/<slug>` deep link versus documented `store/product/<slug>` route is unverified. [Heroic issue #3342](https://github.com/Heroic-Games-Launcher/HeroicGamesLauncher/issues/3342) reports `/p/` works in the official Windows client; Linux without the official launcher falls back to the browser. See [TESTING.md](TESTING.md) for manual checks.
- The Windows/macOS tray and tooltip (Linux AppIndicator has no tooltips). The tray on a real Plasma 6 panel was seen working on 2026-10-31 (v0.10.0 Flatpak: icon, menu labels and counts). Registration, the icon file, menu labels/counts and the "Wishlist" shortcut are checked headless against a fake StatusNotifierWatcher (`tools/e2e/tray.mjs`, release binary and Flatpak), as is sending a new-free-game notification; how Plasma draws them is not.
- Notifications as the desktop shows them. Sending is checked headless against a fake notification server: price targets with a public Steam wishlist (`STEAM_ID=… tools/e2e/run.sh tools/e2e/price-target.mjs`: once, again on a changed target) and the "sale starts tomorrow" heads-up with the wall clock moved to the day before the next sale (`tools/e2e/sale-soon.mjs`, an `LD_PRELOAD` clock shim; release binary only).
- The Free DLC & loot section on a real desktop; the real app with live GamerPower data is checked headless (`tools/e2e/loot.mjs`: LOOT cards, no repeat of a Free to keep game, kept out of the notification and the tray count, hidden when switched off).
- `visibilitychange` on closing to the tray: checked headless (`tools/e2e/close-to-tray.mjs`, WebKitGTK 2.54 under `kwin_wayland --virtual`, release binary and Flatpak: hiding the window sets `document.hidden` and marks the open page seen). A never-shown `--hidden` window reports `document.hidden` and pauses `requestAnimationFrame` (what `state.pageShown` relies on; `tools/e2e/hidden-start.mjs`). Not yet seen on a real Plasma session.
- Sale-theme switching is unit-tested (`nextTheme` in `app.js`, asserted by `tools/preview/selfcheck.mjs`) and preview-checkable with `?sale=<key>`, but Steam spotlight banner detection (`detect_steam_sale`) during a real sale is still unverified.
