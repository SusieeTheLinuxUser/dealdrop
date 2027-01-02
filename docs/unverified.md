# What still needs a desktop

See [TESTING.md](../TESTING.md) for the manual steps and [tools/e2e](../tools/e2e/README.md) for the isolated Linux checks. A test folder or registry entry can't prove that an installed store opens the right game.

## Windows and macOS

| Still to try by hand | What the tests cover (2026-12-26) |
|---|---|
| Install the unsigned MSI or DMG, use the tray and hover for counts | `tray_text_counts_unhidden_free_games_and_wishlist_sales` checks the labels and counts. |
| Find and open installed Steam, Epic and GOG clients, then try browser fallback | Windows CI uses a temporary class under `HKCU\Software\Classes` and queries it through `HKCR`. On 2026-12-26 the macOS runner passed `mac_launchers_need_a_bundle_in_either_applications_folder` for all three bundle names under both Applications folders in a temporary tree. |
| Sign out and back in with startup enabled, then disabled | Windows CI writes and removes a quoted command under a temporary key outside `Run`. On 2026-12-26 the macOS runner passed `macos_reads_the_launch_agent_arguments`: `plutil` read the generated LaunchAgent arguments without installing it. |
| Windows white edge, rounded corners, ghost title bar and first-show flash | [Hidden WebView2 windows](https://github.com/SusieeTheLinuxUser/dealdrop/actions/runs/51979076175/job/160717351516) measured a 980×660 client at 996×669 outside with the native shadow and 980×660 without it. DealDrop disables the shadow only on the Windows main window. The smoke test checked only size and visibility. It inspected no visible pixels. The effect of `no_redirection_bitmap` is unproven, so don't change it without a real Windows check. |
| Windows Start Menu toast, Copy error from `tauri.localhost`, and who can read the installed profile's `config.json` | Check these in the installed app under a normal user account. |

The [CI workflow](../.github/workflows/ci.yml) runs the Windows desktop tests on manual runs or when a PR body contains `[windows-smoke]`. The macOS checks run with the unit tests.

## Store behaviour

- **Epic links** use `store/p/<slug>`. The `deep_links` test checks the generated URL. [Heroic issue #3342](https://github.com/Heroic-Games-Launcher/HeroicGamesLauncher/issues/3342) reports it works alongside `store/product/<slug>`. Confirm the product page in Epic's launcher.
- **GOG and Epic sign-in** worked with the maintainer's accounts. Their unofficial flows need real accounts to recheck sign-in and token refresh.
- The release app switched themes at both Winter Sale boundaries in a headless check with live Steam replies and a shifted clock on 2026-12-24. See [TODO.md](../TODO.md) for the dates still awaiting confirmation.

## Linux

| Needs a real Plasma session | Already checked headless |
|---|---|
| Appearance of new-game, target and sale notifications | Delivery to a private notification service in `tray.mjs`, `price-target.mjs` and `sale-soon.mjs` |
| Free DLC & loot layout | Live cards, counts and exclusions in `loot.mjs` |
| Confirm seen tags on a real panel | On 2026-12-26, `hidden-start.mjs` kept the old IDs while hidden and recorded the test deal when shown. `close-to-tray.mjs` recorded it when the window hid. Both ran offline under virtual KWin with a debug build. |

The maintainer saw the Flatpak tray menu on a real panel on 2026-10-31 and verified login after a VM reboot on 2026-11-05. The unlocked Flatpak reruns used a virtual desktop.
