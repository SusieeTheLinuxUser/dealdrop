# AGENTS.md

DealDrop is a Tauri 2 desktop app: a Rust backend (`src-tauri/`) and a plain HTML/CSS/JS UI (`renderer/`, no bundler). It polls store APIs, shows free games, store sales, hot deals and wishlists, and sends notifications from the tray. It runs on Linux, Windows and macOS.

Keep this file short: only what the next agent would get wrong without it. Delete what's outdated. No progress logs; git and PRs have those.

## Working on X? Read this first

| Working on | Read |
|---|---|
| Config file, polling, notifications, price targets, sign-in state | [docs/backend.md](docs/backend.md) |
| Store APIs, CheapShark, ProtonDB, sale detection | [docs/sources.md](docs/sources.md) |
| `renderer/`: window, themes, errors, redraws | [docs/ui.md](docs/ui.md) |
| Launchers, start at login, tray, Flatpak sandbox | [docs/desktop.md](docs/desktop.md) |
| Releases, the Flatpak repo, in-app updates | [docs/releasing.md](docs/releasing.md) |
| What was never tested for real | [docs/unverified.md](docs/unverified.md) |
| Why something is the way it is | [docs/history.md](docs/history.md) |
| Open work and known issues | [TODO.md](TODO.md) |
| Checks by hand | [TESTING.md](TESTING.md) |

## Commands

```bash
cd src-tauri
cargo check                                          # fast compile check
cargo test                                           # unit tests
node ../tools/preview/selfcheck.mjs                  # tests of the UI helpers
cargo test sources::live -- --ignored --nocapture --test-threads=1 # live API tests (needs network)
cargo tauri dev                                      # run the app (needs `cargo install tauri-cli`)
NO_UPLOAD=1 ../scripts/release-linux.sh              # build the Flatpak, publish nothing
```

CI runs `cargo test --locked` on Linux, Windows and macOS, and `selfcheck.mjs` on Linux. It runs on every PR and every push to `dev` or `main`.
Run CI manually or put `[windows-smoke]` in the PR body before a push to also test temporary registry entries and hidden WebView2 windows. Never point those tests at a store scheme or the real login key.

## Branches

- `dev` is the default branch. Commit and push daily work there, and open every PR against it, never against `main`.
- `main` holds what has been released. It only moves by fast-forwarding it to `dev`, as part of a release.
- GitHub blocks deleting and force-pushing both, and wants a straight history: PRs merge by squash or rebase. `v*` tags can never be moved or deleted.
- `gh-pages` is the live Flatpak repo, not a leftover branch.

## Releasing: always all three platforms

Steps: [docs/releasing.md](docs/releasing.md). What must not go wrong:

- Every release ships the Linux `.flatpak`, the Windows `.msi` and the macOS `.dmg`, **each with its `.sha256`**. Don't change the file names: the update check looks for them.
- The version is in four places: `Cargo.toml`, `Cargo.lock` and `tauri.conf.json` in `src-tauri/`, and `UA` in `sources.rs`.
- Test before you move `main` or make a tag. Neither can go back.
- **Linux first.** Fast-forward `main` (`git switch main && git merge --ff-only dev && git push`, then back to `dev`) and publish the Linux build. Only once the maintainer has confirmed that it works: `gh workflow run release.yml -f tag=vX.Y.Z` for the other two.

## Flatpak repo

`https://susieethelinuxuser.github.io/dealdrop/` is a signed repo that users install from. `scripts/publish-flatpak-repo.sh` signs on the maintainer's PC and pushes to `gh-pages`.

- **Signing key:** `DealDrop Flatpak Repo`, fingerprint `EE8C2F121453708D49272956C834AC19F6C137D8`, no email, passphrase or expiry, in its own GnuPG folder `~/.local/share/dealdrop-flatpak-gpg` (mode 700). **Never print it, commit it or hand it to a subagent.**
- **New PC or lost folder:** `mkdir -m 700 ~/.local/share/dealdrop-flatpak-gpg && gpg --homedir ~/.local/share/dealdrop-flatpak-gpg --import <backup .asc>`. A lost key can't be replaced quietly: every user would have to add the repo again.
- **Never turn GPG verification off,** not in the repo, the docs or the tests.

## Code map

| Path | What |
|---|---|
| `src-tauri/src/main.rs` | State, config file, poll loop, notifications, tray, commands for the UI |
| `src-tauri/src/sources.rs` | Every request without an account, update download, parser and live tests |
| `src-tauri/src/stores.rs` | Sign-in window, Steam/GOG/Epic sign-in, GOG and Epic wishlists, Epic sales |
| `src-tauri/src/launchers.rs`, `autostart.rs`, `update.rs` | Store apps and deep links; start at login; Flatpak folders and self-update |
| `src-tauri/src/tui.rs` | `dealdrop --tui`: read-only terminal view, no accounts (Windows release builds have no console) |
| `renderer/api.js` | The UI's only bridge to backend commands |
| `renderer/app.js`, `onboarding.js` | All UI rendering; first-run guide and tour |
| `flatpak/`, `scripts/` | Flatpak manifest and public key; release scripts |
| `.github/workflows/` | `ci.yml` (tests), `release.yml` (.msi and .dmg, started by hand) |
| `tools/preview/` | The UI in a browser with fake data, plus `selfcheck.mjs`. Never shipped |
| `tools/e2e/` | Headless checks of the real app and the Flatpak repo |

## Security and privacy

- **No secrets in the repo.** The app has no API keys. Sign-in tokens live only in the user's `config.json`.
- **Secrets never go in URLs.** Send them in headers, and strip the URL from `reqwest` errors (`without_url()`): errors reach **Copy error**.
- **No telemetry.** Outside calls go through `sources.rs` and `stores.rs`; the webview never calls an external API.
- **Links open only through `open_url`, `open_in_app` and `open_deal_in_app`,** in the user's browser or store app. `safe_https` allows plain `https` with a real hostname: no other schemes, logins, IPs or localhost. Links into a store app (`link()` in `launchers.rs`) accept only that store's own domain, and check ids and slugs for odd characters.
- **Never show remote pages inside the app.** The only exception is the stores' own sign-in windows, and those get no access to the backend.
- Every outside address shown to the user is a clickable link (`<a data-href="https://…">`), hard-coded where possible. Nobody should have to type one.
- **Sign-in, account and API-key pages:** only the service's official domain, hard-coded. Never build such an address from fetched data or print it as plain text. Fake sites have spread malware that way.
- The main window only shows the bundled UI (`on_navigation`), and only it may call the backend (`capabilities/default.json`).
- Escape every remote string that goes into `innerHTML`, attributes too. The CSP forbids inline handlers and outside fonts.
- **The app's own updates** come only from this repo's GitHub releases, and only with a matching checksum.

## Other people's services

- GamerPower's credit must stay a working link to [GamerPower](https://www.gamerpower.com).
- CheapShark offers must use its redirect URLs, and requests our descriptive User-Agent. Send every call through `cheapshark_get`, which stops all of them after a "too many requests" reply.

## Gotchas everywhere

- Keep OS-specific code behind `cfg`, or the other two platforms stop compiling.
- A new setting goes in both `Settings` (`main.rs`) and `DEFAULT_SETTINGS` (`app.js`), or it gets lost. Never rename a key in `Db`: old configs use them.
- JSON for the UI is camelCase. Keep it in sync with `app.js`, which also matches source names from `run_poll` by text.
- Every source returns a `Result`. When one fails, the poll keeps its last good data and shows an error. An empty answer doesn't prove a list is empty. A broken CheapShark offer list must never reset a price alert.
- `SALES` (the Steam sale dates) is in `main.rs` and `app.js`. Change both.
- In the Flatpak, anything on the host goes through `flatpak-spawn --host`, and a new host folder needs a line in the manifest.
- When a store's API changes, also extend its `#[ignore]` live test.

## The owner's decisions, don't "fix" them

- Hot deals come from CheapShark only. IsThereAnyDeal was removed on purpose.
- Linux ships as a Flatpak from GitHub and our own repo: no AppImage, not on Flathub. Copies from the repo get no Update button.
- Errors show as a red "Something went wrong" box with **Copy error**, never as raw text in the sidebar.
- No sideways scrolling, ever. Only `#app` paints the background; `body` stays transparent.
- Free DLC & loot is off by default, never notified and never counted.
- Hidden games are still recorded as seen, so unhiding one doesn't announce it.
- Tray and sidebar counts stay at 20% off, whatever the notification setting says.
- No ProtonDB badge is better than a wrong one.
- GOG opens in GOG Galaxy or the browser only. Keep the guide and Settings on the same `launcherPreference` helper.
