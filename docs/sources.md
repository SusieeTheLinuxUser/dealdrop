# Store APIs: prices, ratings, sale detection

Read this before you change `src-tauri/src/sources.rs` or the fetching in `src-tauri/src/stores.rs`. The steps for adding a source are in [CONTRIBUTING.md](../CONTRIBUTING.md).

## All sources

- Where a broken reply can be told apart from an empty one, return an error, not an empty list. The poll then keeps the last good rows. Examples: `steam_items_chunk`, `parse_gog_sales`, `game_id_of_first`.
- Take the URL out of `reqwest` errors (`without_url()`). The Steam wishlist URL contains the user's Steam ID, and errors end up in **Copy error**. `stores.rs` also cuts tokens out of the stores' own error texts (`redact`).
- When a store changes its API, fix the code and extend the matching `#[ignore]` live test in `sources.rs`.
- `GOG_ID`, `GOG_SECRET` and Epic's client in `stores.rs` are the stores' public launcher logins. They name the launcher, not a user, so they are not leaked secrets.
- GOG and Epic sign-in follows the launchers' unofficial flows and can break without notice. The UI then shows the error above the wishlist.
- Avatars: Steam from the public profile XML, GOG from `userData.json`. Epic has no public one.

## CheapShark

It supplies hot deals, cheaper offers in other stores and lowest-ever prices. It blocks apps that ask too often, so most rules here save requests.

- **Every request goes through `cheapshark_get`.** After an HTTP 429 ("too many requests") all calls share one pause (`CS_COOLDOWN`): the `Retry-After` time, else 15 minutes, doubling up to 2 hours. During the pause calls fail without touching the network and the poll keeps its last good data. `price_failure` drops the second copy of that error.
- **Offer links must be CheapShark's redirect URLs** (`https://www.cheapshark.com/redirect?dealID=…`), and requests need our descriptive User-Agent (`UA`).
- The store list is cached for 24 hours (`cheapshark_stores_cached`), and a failed refresh keeps the last good one. If no store names were ever fetched, `cheapshark_deals_with_stores` returns an error: old hot deals are better than every shop being called "store".
- **Game ids cost one request each.** `games?steamAppID=` answers only the first id of a list. Results are kept in `Db.cs_appids`, or in `Db.cs_titles` for games without a Steam app id. Title keys stay exactly as listed, because `exact=1` also matches punctuation.
- New id lookups: at most 20 per group per poll (`CS_LOOKUP_PER_POLL`), 4 at a time, biggest discount first (`cs_lookup_keys`). Answers are reused for a week, and games not listed for 30 days are dropped.
- **Prices come from `games?ids=`,** 25 games per request, 4 requests at a time. Its offers are only in `deals[]`; the top-level `cheapest` belongs to the `steamAppID=` reply. The cheapest offer is the lowest valid price in `deals[]`, with that deal's id and store.
- Per poll at most 250 Steam games (`STEAM_LOOKUP_CAP`) and 30 title matches (`TITLE_LOOKUP_CAP`), USD prices only.
- `cheapest` is set only if another store is strictly cheaper. The UI then opens that link first (`bestUrl`).
- **Price targets during outages.** `attach_cheapest_in` keeps targets from firing twice when a request fails, a game is missing, a store is unknown or a lookup is pending. A missing or unreadable `deals` list also leaves that game's target alone. Even one unreadable row could be the previous cheapest offer. An explicit `deals: []`, “no such game” and rows over the caps count as answered. Other games in the same batch keep their fresh offers.
- A readable offer in a partial list can still trigger a new alert. While the store's own price is unchanged, `carry_cheapest` keeps the better of the fresh and cached offers for an incomplete reply. It also keeps the last lowest-ever price of any game whose price is unchanged. `carry_deal_lowest` does that for hot deals with the same deal id and price.

## ProtonDB ratings (Linux only)

- `proton_tiers` looks up the rating of every listed game with a Steam app id (DLC & loot excluded). The 🐧 tags (`protonTag`) and single-game notifications (`proton_suffix`) show it.
- Per poll at most 60 ratings (`PROTON_PER_POLL`) and 20 title searches (`STEAM_MATCH_PER_POLL`), each for two groups: free games with deals, and the wishlist. 4 at a time. The searches are few because they share Steam's rate limit with the sales and wishlist requests. Answers are kept a week, and games not listed for 30 days are dropped.
- A failed lookup keeps the old answer and is only logged. It isn't worth an error box.
- **Games without a Steam app id are matched by title** (`steam_matches`), through Steam's own search, so CheapShark's budget stays for prices.
- **A wrong badge is worse than none.** `pick_steam_match` accepts exactly one app with the same cleaned title (`norm_title`). If there is none, it tries again without one edition word such as Deluxe or GOTY (`base_title`). Definitive and Remastered are never dropped: those are often separate games. Two matches count as no match.
- The matched id is never written into the item's `app_id`. It travels separately in `Snapshot.steam_ids`, by listed title.

## Is a Steam sale on?

- `combine_sale` says yes if any of these is true: a themed banner in Steam's spotlight, or today is inside an announced sale in the `SALES` calendar (from 10:00 Pacific on the first day to 10:00 Pacific on the last: 18:00 UTC in winter, 17:00 UTC in summer).
- **The calendar does the real work.** During major sales Steam sends no spotlight and few big specials.
- **`SALES` exists twice,** in `main.rs` and in `app.js`; a test fails if they differ. A row with `est: true` is a guess: its reminder says "may start tomorrow" and it never turns a sale on. When Steam announces dates, set them and `est: false` in both.
- "Fall" must match as a whole word, or "Fallout Day Sale" becomes the Autumn Sale. In the key pattern, digits may follow it directly, as in `/sale/fall2026`.
- One "off" poll in the middle of a sale doesn't end it for notifications. `sale_key_after_poll` forgets the sale after two in a row, so "Steam sale started" isn't sent twice. The UI does see the single "off" poll and may drop the sale theme until the next one.
- The generic key `steam-sale` and a themed key such as `winter` count as the same sale (`is_new_sale`).
- The "starts tomorrow" date is UTC, so it can come a few hours early or late.

What the UI does with a sale is in [ui.md](ui.md).

## GamerPower

- Its credit in the UI must stay a working link to [GamerPower](https://www.gamerpower.com).
- A finished giveaway can stay "Active" for days, so the end date counts too (`open_on`).
