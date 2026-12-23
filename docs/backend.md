# Backend: config file, polling, notifications

Read this before you change `src-tauri/src/main.rs`. Fetching itself is in [sources.md](sources.md).

## Config file

- `config.json` sits in a `dealdrop` folder in the OS config folder: `~/.config/dealdrop`, `%APPDATA%\dealdrop` or `~/Library/Application Support/dealdrop`. It holds the sign-in tokens, so `write_config` writes a temp file with mode 0600 and then swaps it in.
- **Key names in `Db` come from the old Electron app.** Rename one and users lose that setting when they upgrade.
- **A new setting goes in two places:** `Settings` in `main.rs` and `DEFAULT_SETTINGS` in `renderer/app.js`. Rust drops keys it doesn't know, and a save without a key puts that setting back to its default.
- **A broken file is kept.** Malformed JSON is moved to `config.bad.json`, then `config.bad2.json`, and so on. A file that can't be read stays where it is. If reading or moving fails, `config_stuck` blocks every write until restart.
- **A failed save is reported.** `save_settings` returns the error at once and the choices stay active in memory. Each poll puts the latest write result in `Snapshot.save_error`, for **Copy error**.
- **First-run guide:** `onboarded` stays false until the guide is finished or skipped and that save worked. If it fails, Escape lets the user go on without saving, and the guide comes back next time.
- `save` skips a write when the text is the same as last time (`last_saved`). An idle poll can still write, because `sale_off_polls` and the seen-id times change.
- Hand-edited numbers are pulled back into range (`snap_cuts`). `WISHLIST_CUTS` and `BIG_DEAL_CUTS` must equal the `cuts` lists in `app.js`; a test checks it.
- **Reset settings** keeps launcher choices, hidden games, price targets and the finished guide.

## Polling

- One poll runs at a time (`poll_lock`). A second caller waits and gets the finished snapshot.
- **Every source returns a `Result`.** If one fails, the poll keeps its last good rows and reports the error through `failure()` (cut to 400 characters). Errors land in `Snapshot.source_errors`, `deals_error` (hot deals) or `wishlist_errors`.
- Old rows are found by id prefix (`restore_by_prefix`). `steam-` is also the start of `steam-ftk-` (free to keep), so restoring one must not swallow the other.
- Restored wishlist rows never notify (`answered_rows`), and restored free games are already recorded as seen. **A restored hot deal can still notify** if it was never recorded, for example because big-deal alerts were off until now. Restored Epic and GamerPower giveaways are dropped once their end date has passed. Steam rows have no end date, so an ended one can stay listed until its source answers again.
- **The UI matches source names by text.** "Epic free games", "Steam free games", "Steam free to keep", "Steam free weekends" and "GamerPower giveaways" in `run_poll` must equal `FREE_SOURCES` in `app.js`. `syncSaleTheme` looks for "Steam sale detection". Rename both sides together.
- Free DLC & loot is never notified, counted or part of first-run seeding.

## Signing in or out during a poll

- Every snapshot carries the account generation it was polled at. `fetch_data` and a waiting poll use a stored snapshot only if that is still the current one (`snapshot_is_current`, read under the snapshot lock). Otherwise they poll again, so nobody gets the previous account's wishlist.
- `account_changed_snapshot` raises the generation and removes that store's wishlist rows in one step. The rest of the last good data stays, in case the next poll fails.
- **Lock order: snapshot first, then db.** Never the other way round.
- Wishlist and price-target alerts check the generation, notify and write under one lock (`edit_at`). So a poll from before an account change can't send or record those. Its other alerts (Steam sale, giveaways, hot deals) don't depend on an account and still go out.
- A refreshed token is saved only if the slot still holds the token it started from (`fresh_tokens`). Otherwise a refresh could undo a sign-out.

## What counts as already seen

`Db` remembers what was announced: `seen_free_ids`, `seen_sale_ids`, `seen_deal_ids`. Free games are always recorded. Wishlist sales and hot deals are recorded only while their notification is on, and only from the chosen cut up.

- **Hidden games are recorded as seen too** (`remember_free`, `remember_wishlist`, `remember_big_deals`), so unhiding one never announces it as new. `is_hidden` filters notifications, not these records.
- **Free games:**
  - Each id has a last-seen time and a first-confirmed-absent time. Every poll refreshes the ids it saw, even when another source failed.
  - An id is forgotten 30 days (`SEEN_FREE_FORGET_MS`) after its first confirmed absence, so a giveaway that repeats months later notifies again. A listed id never ages out.
  - Only a poll where every free-game source answered can start that clock or delete ids. So a closed app never starts it, but once it runs, closed time counts too.
  - Above 20,000 ids (`SEEN_FREE_CAP`) only the listed ones are kept.
  - In the file, `seenFreeIds` stays a plain list so v0.10.5 can read it after a downgrade. The times are in `seenFreeAt`. Ids without a time count as seen now; ids missing from the list are dropped.
- **Wishlist sales:** a game is forgotten once its discount is known to be under 5%. A row without a price proves nothing, so it stays seen. A deeper cut doesn't notify again. A game that left the wishlist is forgotten too. Keys of a store that failed or listed nothing are kept (`prune_sale_keys`): an empty answer, such as a private Steam wishlist, is not an empty wishlist.
- **Hot deals:** pruned to the current list, but only if the fetch worked and the list isn't empty (`prune_deal_ids`). A deal is also forgotten when it drops more than 15 points below the chosen cut.

## First run

- Seeding is per source (`primed_sources`: `epic`, `steam`, `steam-ftk`, `gamerpower`, `steam-fw`). A source's first good answer is recorded silently (`priming_plan`). Only sources seeded before this poll may notify.
- It goes by who fetched the row (`seeded_free_keys`), not by `Free.source`. That field is the store, so a GamerPower row can say "gog" or "other".
- New games are compared with the seen list from before this poll's seeding. Otherwise one source's first answer could hide a giveaway that another source also lists.
- An upgraded config counts as fully seeded and notifies right away (`legacy_priming`): it has the old `primed` flag, or seen ids from before any per-source seeding. Ids seeded per source must not count as "old config".

## Price targets

- `Settings.price_targets` maps `"store:id"` to dollars (`normalize_targets`: $0.01 to $10,000, 500 at most). `Db.fired_targets` holds the ones that already fired. They work for USD prices only.
- `target_hits` notifies once per target. It fires again after the price went back above the target, or when the target changes.
- **Exception:** if CheapShark gave no answer for a game this poll (`unanswered`), its fired state stays. Otherwise the first poll after a restart or sign-in during a CheapShark outage would clear it, and the alert would repeat later.
- A hidden game doesn't notify, but its hit is recorded.

## Looks odd, is right

- Tray counts and sidebar badges always use 20% off (`tray_counts`, `onSaleItems`). Only notifications follow the user's threshold.
- The tray counts claimed games too. The UI keeps that list and the backend can't see it.
- After a failed giveaway source the UI keeps claimed games it can't match (`pruneClaimed`), or they would come back as unclaimed.
- A free weekend without a name is called `Free weekend (app <id>)` (`free_weekend_cards`). Cards and hidden games are matched by title, so every one needs its own.
