#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod launchers;
mod sources;
mod stores;
mod tui;
mod update;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sources::*;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use stores::Tokens;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;
use tokio::sync::{Mutex as AsyncMutex, Notify};

// ─── Persistent data ──────────────────────────────────────────────────────────
// Same file and key names the Electron version used (~/.config/dealdrop/config.json),
// so existing users keep their keys, settings and Steam sign-in after upgrading.

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase", default)]
struct Settings {
    notify_major_sale: bool,
    notify_sale_soon: bool,
    notify_free_game: bool,
    notify_free_weekend: bool,
    notify_wishlist_sale: bool,
    wishlist_min_cut: u32,
    notify_big_deal: bool,
    big_deal_min_cut: u32,
    check_interval: u64,
    /// Active theme; `base_theme` is the user's own pick to return to when a sale theme ends,
    /// `last_sale_theme` remembers which sale we already auto-switched for (so a restart
    /// doesn't undo the user switching away from it).
    theme: String,
    base_theme: String,
    last_sale_theme: String,
    rounded: bool,
    effects: bool,
    /// Where GOG / Epic links open: "auto" | "native" | "browser"; old GOG preferences fall back to the first available option.
    launcher_gog: String,
    launcher_epic: String,
    /// Free DLC & loot section on the Free page (opt-in: one extra GamerPower request per poll).
    show_loot: bool,
    /// The first-run tour has been completed or skipped.
    onboarded: bool,
    hidden: Vec<String>,
    /// Wishlist price targets in USD, keyed like `sale_key` ("steam:<id>").
    price_targets: HashMap<String, f64>,
}
impl Default for Settings {
    fn default() -> Self {
        Self { notify_major_sale: true, notify_sale_soon: true, notify_free_game: true, notify_free_weekend: true,
               notify_wishlist_sale: true, wishlist_min_cut: 20, notify_big_deal: false, big_deal_min_cut: 75, check_interval: 60,
               theme: "midnight".into(), base_theme: "midnight".into(), last_sale_theme: String::new(),
               rounded: false, effects: true, launcher_gog: "auto".into(), launcher_epic: "auto".into(), show_loot: false, onboarded: false, hidden: Vec::new(), price_targets: HashMap::new() }
    }
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct SteamProfile { steam_id: String, name: String, avatar: Option<String> }

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Db {
    settings: Settings,
    steam_id: Option<String>,
    steam_profile: Option<SteamProfile>,
    gog: Option<Tokens>,
    epic: Option<Tokens>,
    last_sale_key: Option<String>,
    /// Consecutive "sale is off" polls; `last_sale_key` is cleared only after 2+ of them.
    sale_off_polls: u64,
    /// Start date ("2026-12-17") of the sale we already sent the day-before heads-up for.
    last_sale_soon_key: Option<String>,
    /// Saved as `seenFreeIds` (id array) + `seenFreeAt` (timestamps), see `SeenFreeIds`.
    #[serde(flatten)]
    seen_free_ids: SeenFreeIds,
    seen_sale_ids: HashSet<String>,
    seen_deal_ids: HashSet<String>,
    /// Price targets already notified: key → the target that fired (a changed target fires again).
    fired_targets: HashMap<String, f64>,
    /// The first poll has recorded the free list (absent in old config files, so false). With
    /// `primed_sources` below: per-source first-run seeding.
    primed: bool,
    /// Free-game sources whose silent first-run seed is done: "epic", "steam", "steam-ftk",
    /// "gamerpower", "steam-fw". An upgraded config (primed, or seen ids stored) counts every
    /// source as seeded.
    primed_sources: HashSet<String>,
    /// ProtonDB lookups by Steam appid (`proton_tiers`), so each game is asked about once a week.
    proton: HashMap<String, ProtonEntry>,
    /// Normalised title → Steam appid; a missing tier records a confident negative match.
    steam_ids: HashMap<String, ProtonEntry>,
    /// Steam appid → CheapShark gameID (`cheapshark_game_for_appid`; `games?steamAppID=` takes a
    /// single appid — a list answers only the first), same week/30-day rules as `proton`.
    cs_appids: HashMap<String, ProtonEntry>,
    /// Store title → CheapShark gameID for wishlist items without a Steam appid, same rules.
    /// Keyed by the title as listed, not `norm_title`: CheapShark `exact=1` needs the punctuation.
    cs_titles: HashMap<String, ProtonEntry>,
}

/// When a seen free-giveaway id was last listed (`last`) and when it was first observed absent
/// (`absent_since`, 0 while listed). The forget clock runs on CONFIRMED absence, so an
/// unobserved polling gap (app closed for a month) does not count as time unlisted.
#[derive(Serialize, Deserialize, Clone, Copy, Default, PartialEq, Debug)]
struct SeenAt { last: u64, absent_since: u64 }

/// Seen free-giveaway ids → last-seen / first-absent. Saved as two config keys so v0.10.5 can
/// still read the file after a downgrade: `seenFreeIds` stays a plain id array (all v0.10.5
/// reads) and the timestamps go under `seenFreeAt` (v0.10.5 ignores it). Ids without a
/// timestamp (v0.10.5 configs) load with the current time as `last`, so they get the full grace
/// period; an object `seenFreeIds` (pre-release 0.10.6 dev builds) still loads.
#[derive(Clone, Default)]
struct SeenFreeIds(HashMap<String, SeenAt>);

impl Serialize for SeenFreeIds {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        // sorted, so identical state gives identical text (`last_saved` skips the write)
        let at: std::collections::BTreeMap<&String, &SeenAt> = self.0.iter().collect();
        let mut m = s.serialize_map(Some(2))?;
        m.serialize_entry("seenFreeIds", &at.keys().collect::<Vec<_>>())?;
        m.serialize_entry("seenFreeAt", &at)?;
        m.end()
    }
}

fn seen_at(v: Value) -> Option<SeenAt> {
    match v {
        Value::Number(n) => Some(SeenAt { last: n.as_u64()?, absent_since: 0 }), // older map form: id → last-seen ms
        Value::Array(a) if a.len() == 2 => Some(SeenAt { last: a[0].as_u64()?, absent_since: a[1].as_u64()? }),
        v => serde_json::from_value(v).ok(),
    }
}

impl SeenFreeIds {
    fn contains(&self, id: &str) -> bool { self.0.contains_key(id) }
    fn is_empty(&self) -> bool { self.0.is_empty() }
    fn len(&self) -> usize { self.0.len() }
    fn insert(&mut self, id: String, at: SeenAt) { self.0.insert(id, at); }
    /// The id is listed right now: refresh last-seen, clear the absence clock.
    fn listed_now(&mut self, id: String, now: u64) { self.0.insert(id, SeenAt { last: now, absent_since: 0 }); }
}

impl<'de> Deserialize<'de> for SeenFreeIds {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Raw { #[serde(rename = "seenFreeIds")] ids: Value, #[serde(rename = "seenFreeAt")] at: Value }
        let raw = Raw::deserialize(d)?;
        let now = now_ms();
        let mut out: HashMap<String, SeenAt> = match raw.ids {
            // a plain array of seen ids — timestamps (if any) come from seenFreeAt below
            Value::Array(a) => a.into_iter().filter_map(|x| x.as_str().map(|s| (s.to_string(), SeenAt { last: now, absent_since: 0 }))).collect(),
            Value::Object(m) => m.into_iter().filter_map(|(k, x)| Some((k, seen_at(x)?))).collect(),
            _ => HashMap::new(),
        };
        // only for ids still in the array: one v0.10.5 dropped after a downgrade stays dropped
        if let Value::Object(m) = raw.at {
            for (k, x) in m { if let (Some(slot), Some(at)) = (out.get_mut(&k), seen_at(x)) { *slot = at; } }
        }
        Ok(SeenFreeIds(out))
    }
}

/// A cached lookup answer and when it was fetched (ms). `tier` holds the answered string — a
/// ProtonDB tier, a Steam appid or a CheapShark gameID — and `None` records a confident negative.
#[derive(Serialize, Deserialize, Clone)]
struct ProtonEntry {
    /// None: the lookup answered "nothing" (no rating, no such game/app).
    tier: Option<String>,
    /// When it was looked up (ms).
    at: u64,
}

// ─── App state ────────────────────────────────────────────────────────────────

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    free_games: Vec<Free>,
    free_weekends: Vec<Free>,
    /// Epic's next giveaways: shown on the Free page, never notified or counted.
    free_upcoming: Vec<Free>,
    /// GamerPower DLC & in-game items (only when `show_loot`): shown, never notified or counted.
    free_loot: Vec<Free>,
    sales: Sales,
    live_sale: Option<LiveSale>,
    deals: Vec<Deal>,
    deals_source: String,
    deals_error: Option<String>,
    wishlist: Vec<WishItem>,
    wishlist_private: bool,
    wishlist_errors: HashMap<String, String>,
    /// Sources that failed this round ("Epic sales: HTTP 500"); the sidebar shows them in a red box.
    source_errors: Vec<String>,
    save_error: Option<String>,
    last_checked: u64,
    /// Steam appid → ProtonDB tier ("platinum" … "borked") for the games listed above. Linux only.
    proton: HashMap<String, String>,
    /// Listed title → matched Steam appid for non-Steam items.
    steam_ids: HashMap<String, String>,
}

/// Write `text` to `path` (0600: it holds API keys and tokens), swapping it in atomically.
fn write_config(path: &std::path::Path, text: &str) -> Result<(), String> {
    let e = |e: std::io::Error| e.to_string();
    if let Some(dir) = path.parent() { std::fs::create_dir_all(dir).map_err(e)?; }
    let tmp = path.with_extension("tmp");
    // Created 0600 from the start (never briefly world-readable), then swapped in atomically.
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    { use std::os::unix::fs::OpenOptionsExt; o.mode(0o600); }
    o.open(&tmp).and_then(|mut f| { std::io::Write::write_all(&mut f, text.as_bytes())?; f.sync_all() }).map_err(e)?;
    // mode() is ignored when config.tmp already exists; rename would publish that mode.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(err) = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e(err));
        }
    }
    std::fs::rename(&tmp, path).map_err(e)
}

struct AppState {
    path: PathBuf,
    db: Mutex<Db>,
    /// The last snapshot and the account generation it was polled at: a snapshot from an older
    /// generation (a sign-in landed while a poll was in flight) is last-good data only — it must
    /// not be handed to a waiting poll or to loadData as if it were current.
    snapshot: Mutex<Option<(u64, Snapshot)>>,
    poll_lock: AsyncMutex<()>,
    account_generation: AtomicU64,
    wake: Notify,
    /// An unread config must stay untouched for this run.
    config_stuck: bool,
    /// A startup error, or the last failed write until a save succeeds.
    save_error: Mutex<Option<String>>,
    /// Unreadable config was moved aside; kept until the process exits so a save cannot hide it.
    config_reset: Mutex<Option<String>>,
    /// The config text as last written; `save` skips the write when it is unchanged, so the
    /// several `edit` calls per poll don't each serialize+fsync the whole file under the db lock.
    last_saved: Mutex<Option<String>>,
}

impl AppState {
    fn from_config(path: PathBuf, loaded: Result<Db, String>) -> Self {
        let (db, error) = match loaded {
            Ok(db) => (db, None),
            Err(e) => { eprintln!("{e}"); (Db::default(), Some(e)) }
        };
        Self {
            db: Mutex::new(db),
            path,
            snapshot: Mutex::new(None),
            poll_lock: AsyncMutex::new(()),
            account_generation: AtomicU64::new(0),
            wake: Notify::new(),
            config_stuck: error.is_some(),
            save_error: Mutex::new(error),
            config_reset: Mutex::new(None),
            last_saved: Mutex::new(None),
        }
    }

    /// Mutate the db and persist it (0600: it holds API keys and tokens).
    fn edit<T>(&self, f: impl FnOnce(&mut Db) -> T) -> T { self.edit_at(None, f).unwrap() }
    /// `edit` for a poll that started at account generation `at` (`None`: not a poll): once the account
    /// changed, nothing is written. Login and logout bump the generation under the same lock, so the
    /// check and the write can't be split.
    fn edit_at<T>(&self, at: Option<u64>, f: impl FnOnce(&mut Db) -> T) -> Option<T> {
        let mut db = self.db.lock().unwrap();
        if at.is_some_and(|at| self.account_generation.load(Ordering::SeqCst) != at) { return None; }
        let out = f(&mut db);
        self.save(&db);
        Some(out)
    }
    /// Write the db to disk; a failure is kept in `save_error` (and printed), a success clears it.
    /// An unchanged db is not rewritten (the per-poll edits would otherwise fsync the whole
    /// config several times per poll while the sync UI commands wait on this lock).
    fn save(&self, db: &Db) {
        if self.config_stuck { return; }
        let Ok(text) = serde_json::to_string_pretty(db) else {
            let msg = "config.json couldn't be serialized".to_string();
            eprintln!("{msg}");
            *self.save_error.lock().unwrap() = Some(msg);
            return;
        };
        if self.last_saved.lock().unwrap().as_deref() == Some(text.as_str()) {
            // The file already holds exactly this config: a save_error left over from an
            // intermediate failed write must not keep claiming the config isn't saved.
            *self.save_error.lock().unwrap() = None;
            return;
        }
        let saved = write_config(&self.path, &text);
        if saved.is_ok() { *self.last_saved.lock().unwrap() = Some(text); }
        *self.save_error.lock().unwrap() = saved.err().map(|e| {
            let msg = format!("{} couldn't be written ({e}). Check the folder's permissions and free space.", self.path.display());
            eprintln!("{msg}");
            msg
        });
    }
    fn read<T>(&self, f: impl FnOnce(&Db) -> T) -> T { f(&self.db.lock().unwrap()) }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Display name for a store/source id in notification text.
fn store_label(id: &str) -> &str {
    match id { "steam" => "Steam", "epic" => "Epic Games", "gog" => "GOG", "other" => "another store", o => o }
}

fn notify(app: &AppHandle, title: &str, body: &str) {
    let _ = app.notification().builder().title(title).body(body).show();
}

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

// ─── Tray ─────────────────────────────────────────────────────────────────────

/// Tray menu shortcuts whose labels carry the latest counts.
struct TrayItems { free: MenuItem<tauri::Wry>, wishlist: MenuItem<tauri::Wry> }

/// Free games + free weekends that aren't hidden, and wishlist games at least 20% off.
/// Matches the sidebar badges except claimed games (the UI keeps those, the tray can't see them).
/// Hidden games stay in the wishlist count because the Wishlist page and its badge still list them.
/// Keep tray counts and sidebar badges fixed at 20%; only notifications use the preference.
fn tray_counts(s: &Snapshot, hidden: &[String]) -> (usize, usize) {
    let free = s.free_games.iter().chain(&s.free_weekends).filter(|g| !is_hidden(hidden, &g.title)).count();
    (free, s.wishlist.iter().filter(|w| discount(w) >= 20).count())
}

/// "DealDrop: 3 free games · 1 wishlist game on sale"; zero parts are left out.
fn tray_tooltip(free: usize, sale: usize) -> String {
    let mut parts = vec![];
    if free > 0 { parts.push(format!("{free} free game{}", if free == 1 { "" } else { "s" })); }
    if sale > 0 { parts.push(format!("{sale} wishlist game{} on sale", if sale == 1 { "" } else { "s" })); }
    if parts.is_empty() { "DealDrop".into() } else { format!("DealDrop: {}", parts.join(" · ")) }
}

/// "Free now (3)", or just "Free now" at zero.
fn with_count(label: &str, n: usize) -> String {
    if n > 0 { format!("{label} ({n})") } else { label.into() }
}

/// Where the tray icon PNG goes in a Flatpak, if anywhere. The panel reads the file by the path the
/// StatusNotifierItem reports, and tray-icon >= 0.27 canonicalizes this dir before reporting it:
/// in the sandbox `$XDG_RUNTIME_DIR` (`/run/user/<uid>`) is a symlink to `/run/flatpak`, so the
/// reported `/run/flatpak/app/<id>/...` path does not exist on the host and the panel shows no icon
/// (the v0.10.6 missing-tray-icon regression; before 0.27 the path was passed through unchanged).
/// The manifest's `--filesystem=xdg-data/<id>:create` bind-mounts that dir at the same path on both
/// sides, so it survives canonicalization. `None` outside a Flatpak: tray-icon's default
/// `$XDG_RUNTIME_DIR/tray-icon` is already a host-visible path there.
fn tray_icon_temp_dir(in_flatpak: bool, env: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    if !in_flatpak { return None; }
    // XDG_DATA_HOME is the host dir here (update::use_host_dirs repointed it before the tray builds).
    let data = match env("XDG_DATA_HOME").filter(|p| !p.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => PathBuf::from(env("HOME")?).join(".local/share"),
    };
    Some(data.join(update::APP_ID).join("tray-icon"))
}

/// Show the latest snapshot's counts in the tray. Queued on the main thread, which runs callers in
/// order and reads the snapshot only then, so a slower caller can't put older counts back (a poll
/// that finished just before a sign-out). No lock is held across the tray calls, which wait for the
/// main thread when made from elsewhere.
fn refresh_tray(app: &AppHandle) {
    let h = app.clone();
    let _ = app.run_on_main_thread(move || {
        let snap = h.state::<AppState>().snapshot.lock().unwrap().clone();
        if let Some((_, snap)) = snap { update_tray(&h, &snap); }
    });
}

fn update_tray(app: &AppHandle, snap: &Snapshot) {
    let hidden = app.state::<AppState>().read(|d| d.settings.hidden.clone());
    let (free, sale) = tray_counts(snap, &hidden);
    if let Some(t) = app.tray_by_id("main") { let _ = t.set_tooltip(Some(tray_tooltip(free, sale))); }
    if let Some(items) = app.try_state::<TrayItems>() {
        let _ = items.free.set_text(with_count("Free now", free));
        let _ = items.wishlist.set_text(with_count("Wishlist", sale));
    }
}

/// "Foo: Bar!" → "foobar", so the same game from two sources compares equal.
fn title_key(title: &str) -> String { title.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect() }

/// Collapse "Foo" / "foo!" duplicates reported by both a store API and GamerPower.
fn dedupe_free(list: Vec<Free>) -> Vec<Free> {
    let mut seen = HashSet::new();
    list.into_iter().filter(|g| {
        seen.insert(free_key(g))
    }).collect()
}

fn free_key(g: &Free) -> String {
    let mut key = title_key(&g.title);
    if key.is_empty() { key = normalize_title(&g.title); }
    format!("{}:{key}", g.kind)
}

/// Loot that is already a free game (Steam's free-to-keep DLC, which it titles "… (DLC)") is shown once, as the game.
fn drop_listed_loot(loot: Vec<Free>, free: &[Free]) -> Vec<Free> {
    let listed: HashSet<String> = free.iter().map(|g| title_key(g.title.trim_end_matches(" (DLC)"))).collect();
    loot.into_iter().filter(|g| { let key = title_key(&g.title); key.is_empty() || !listed.contains(&key) }).collect()
}

// ─── Sale calendar ────────────────────────────────────────────────────────────

/// Steam's major sales; mirrors `SALES` in renderer/app.js (a test fails if they drift).
struct Sale { name: &'static str, start: &'static str, end: &'static str, est: bool }

const SALES: &[Sale] = &[
    Sale { name: "Spring Sale", start: "2026-03-19", end: "2026-03-26", est: false },
    Sale { name: "Summer Sale", start: "2026-06-25", end: "2026-07-09", est: false },
    Sale { name: "Autumn Sale", start: "2026-10-01", end: "2026-10-08", est: false },
    Sale { name: "Winter Sale", start: "2026-12-17", end: "2027-01-04", est: false },
    Sale { name: "Spring Sale", start: "2027-03-18", end: "2027-03-25", est: false },
    Sale { name: "Summer Sale", start: "2027-06-24", end: "2027-07-08", est: false },
    Sale { name: "Autumn Sale", start: "2027-10-07", end: "2027-10-14", est: true },
];

/// "2026-12-17" → (2026, 12, 17).
fn ymd(s: &str) -> (i64, u32, u32) {
    let mut p = s.split('-').map(|n| n.parse::<i64>().unwrap_or(0));
    let (y, m, d) = (p.next().unwrap_or(0), p.next().unwrap_or(0), p.next().unwrap_or(0));
    (y, m as u32, d as u32)
}

/// Days since 1970-01-01 (Howard Hinnant's days_from_civil).
fn days_from_civil((y, m, d): (i64, u32, u32)) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m as i64 + 9) % 12) + 2) / 5 + d as i64 - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// The sale whose first day is the day after `today` (days since 1970-01-01).
fn sale_starting_tomorrow(today: i64) -> Option<&'static Sale> {
    SALES.iter().find(|s| days_from_civil(ymd(s.start)) == today + 1)
}

/// When a sale opens or closes on one of the calendar's days: 10:00 Pacific, which is 18:00 UTC in
/// winter and 17:00 UTC in daylight saving time (`saleMoment` in renderer/app.js is the same rule).
/// The dates are whole days but the sale is not: before that hour on the first day it must not
/// notify or theme yet, and after it on the last day it is over.
// ponytail: the month decides, so a date before mid-March or in the first days of November would be
// an hour off; no Steam sale opens or closes then, and selfcheck.mjs fails if the calendar gets one.
fn sale_moment_ms(day: &str) -> u64 {
    let (y, m, d) = ymd(day);
    let hour_utc = if matches!(m, 11 | 12 | 1 | 2) { 18 } else { 17 };
    days_from_civil((y, m, d)) as u64 * 86_400_000 + hour_utc * 3_600_000
}

/// The announced (non-`est`) calendar sale that is open at `now_ms`.
fn calendar_sale_on(now_ms: u64) -> Option<&'static Sale> {
    SALES.iter().find(|s| !s.est && (sale_moment_ms(s.start)..sale_moment_ms(s.end)).contains(&now_ms))
}

/// Theme key for a calendar sale's name, the same keyword list app.js `saleKey` uses ("Winter Sale" → "winter").
fn sale_theme_key(name: &str) -> String {
    let lower = name.to_lowercase();
    ["lunar", "spring", "summer", "halloween", "autumn", "winter"]
        .into_iter().find(|k| lower.contains(*k)).map(str::to_string).unwrap_or_else(|| "steam-sale".into())
}

/// Live sale detection combined with the calendar. Steam's featuredcategories no longer carries the
/// sale spotlight (`cat_spotlight`) during major sales, so the API alone answers "no sale" in the middle
/// of one (no "sale started" notice, no sale theme, no `live_sale`). The announced calendar window keeps
/// the sale "on"; the API's themed banner still wins when present (it carries the sale page URL).
fn combine_sale(api: (bool, Option<LiveSale>), now_ms: u64) -> (bool, Option<LiveSale>) {
    let cal = calendar_sale_on(now_ms);
    (api.0 || cal.is_some(), api.1.or_else(|| cal.map(|s| LiveSale {
        key: sale_theme_key(s.name),
        name: s.name.to_string(),
        url: None,
    })))
}

/// ("Steam Winter Sale starts tomorrow", "Dec 17 – Jan 4. Time to check your wishlist.")
fn sale_soon_notice(sale: &Sale) -> (String, String) {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let day = |s| { let (_, m, d) = ymd(s); format!("{} {d}", MONTHS[(m.clamp(1, 12) - 1) as usize]) };
    let dates = format!("{} – {}", day(sale.start), day(sale.end));
    let body = if sale.est { format!("Expected to start tomorrow ({dates}, dates not announced yet). Time to check your wishlist.") }
               else { format!("{dates}. Time to check your wishlist.") };
    let when = if sale.est {
        "may start tomorrow"
    } else {
        "starts tomorrow"
    };
    (format!("Steam {} {when}", sale.name), body)
}

// ─── Poll ─────────────────────────────────────────────────────────────────────

/// Whether a stored snapshot was polled at `generation`: only such a snapshot is current enough to
/// hand to a waiting poll caller or to the UI (fetch_data); an older one is last-good fallback data.
fn snapshot_is_current(stored: Option<u64>, generation: u64) -> bool { stored == Some(generation) }

async fn poll(app: &AppHandle) -> Snapshot {
    let st = app.state::<AppState>();
    // One poll at a time; a second caller just waits for the first one's result, unless a sign-in
    // cleared it meanwhile: then it polls itself rather than hand the UI an empty snapshot.
    let _guard = match st.poll_lock.try_lock() {
        Ok(g) => g,
        Err(_) => {
            let g = st.poll_lock.lock().await;
            // Hand over the stored snapshot only when it was polled at the current account
            // generation; a sign-in that landed while the running poll was in flight left an
            // older one, and this caller must poll itself rather than return it as fresh.
            // The generation is read under the snapshot lock: a sign-in bumps it (db lock)
            // BEFORE clearing the store's rows (snapshot lock), so a cleared snapshot tagged
            // with the old generation can never pass this check.
            let current = {
                let stored = st.snapshot.lock().unwrap();
                let generation = st.account_generation.load(Ordering::SeqCst);
                stored.as_ref().filter(|(sgen, _)| snapshot_is_current(Some(*sgen), generation)).map(|(_, s)| s.clone())
            };
            if let Some(s) = current { return s; }
            g
        }
    };
    let snap = loop {
        let generation = st.account_generation.load(Ordering::SeqCst);
        let snap = run_poll(app, &st, generation).await;
        let mut snapshot = st.snapshot.lock().unwrap();
        if st.account_generation.load(Ordering::SeqCst) != generation { continue; }
        *snapshot = Some((generation, snap.clone()));
        break snap;
    };
    let _ = app.emit("data-update", &snap);
    refresh_tray(app);
    snap
}

/// "Epic sales: <reason>": not shown, only copied by the sidebar's "Copy error" button.
fn failure(name: &str, err: &str) -> String {
    format!("{name}: {}", err.chars().take(400).collect::<String>())
}

/// "Wishlist prices: <reason>", or None when hot deals already report the same CheapShark cooldown
/// (the "N min" can differ between the two calls, so match the cooldown, not the text).
fn price_failure(err: &str, deals_error: Option<&str>) -> Option<String> {
    let cooldown = |e: &str| e.starts_with(CS_BLOCKED);
    (!(cooldown(err) && deals_error.is_some_and(cooldown))).then(|| failure("Wishlist prices", err))
}

/// Fetch one wishlist store; on failure keep the last good items for that store.
fn keep_or_fail(res: R<Vec<WishItem>>, store: &str, prev: &Snapshot, errors: &mut HashMap<String, String>) -> Vec<WishItem> {
    match res {
        Ok(items) => items,
        Err(e) => {
            eprintln!("[wishlist:{store}] {e}");
            errors.insert(store.into(), e);
            // Drop the old "cheaper elsewhere" offer: attach_cheapest only ever sets one, so a stale offer
            // would outlive its deal. carry_cheapest brings it back when CheapShark gives no answer.
            prev.wishlist.iter().filter(|w| w.store == store).cloned().map(|mut w| { w.cheapest = None; w }).collect()
        }
    }
}

/// Rows from stores that answered this poll: a failed store's restored rows only show, never notify.
fn answered_rows(items: &[WishItem], errors: &HashMap<String, String>) -> Vec<WishItem> {
    items.iter().filter(|w| !errors.contains_key(&w.store)).cloned().collect()
}

/// When CheapShark's answer is missing or incomplete, keep the better of the cached and
/// fresh offers while the store's own price is unchanged.
/// Every item whose price is unchanged also keeps its last lowest-ever price when none came back: a failed
/// `games?ids=` batch leaves it unset on answered items too. It only ever falls, so a fresh one wins.
fn carry_cheapest(items: &mut [WishItem], prev: &[WishItem], unanswered: &[usize]) {
    let old: HashMap<(&str, &str), &WishItem> = prev.iter().map(|p| ((p.store.as_str(), p.id.as_str()), p)).collect();
    let unanswered: HashSet<usize> = unanswered.iter().copied().collect();
    let own = |w: &WishItem| w.price_info.as_ref().map(|p| (p.fin, p.currency.clone()));
    for (i, w) in items.iter_mut().enumerate() {
        let Some(&p) = old.get(&(w.store.as_str(), w.id.as_str())) else { continue };
        if own(p) != own(w) { continue }
        if unanswered.contains(&i) {
            if let Some(old) = &p.cheapest {
                if w.cheapest.as_ref().is_none_or(|fresh| old.price < fresh.price) {
                    w.cheapest = Some(old.clone());
                }
            }
        }
        w.lowest = w.lowest.or(p.lowest);
    }
}

/// A failed `games?ids=` batch leaves a hot deal without its lowest-ever price for one poll: keep the last
/// one while the deal (same CheapShark dealID, so same store and game) still has the same price.
/// Prior rows are matched by id AND price — CheapShark can list one dealID twice at different prices,
/// and each price keeps its own carried lowest (the first prior row per id+price wins, as before).
fn carry_deal_lowest(deals: &mut [Deal], prev: &[Deal]) {
    let mut old: HashMap<(&str, u64), &Deal> = HashMap::new();
    for p in prev { old.entry((p.id.as_str(), p.price.to_bits())).or_insert(p); }
    for d in deals {
        let Some(&p) = old.get(&(d.id.as_str(), d.price.to_bits())) else { continue };
        d.lowest = d.lowest.or(p.lowest);
    }
}

/// Last-good rows for one source. `steam-` is also a prefix of `steam-ftk-`, so a featured
/// restore must not swallow free-to-keep rows. Any other id with that prefix is kept (`steam-fw-` stays).
fn restore_by_prefix(old: &[Free], prefix: &str) -> Vec<Free> {
    old.iter().filter(|g| g.id.starts_with(prefix) && !(prefix == "steam-" && g.id.starts_with("steam-ftk-"))).cloned().collect()
}

/// Per-source first-run seeding: which sources still need their silent seed (`ok` = answered this
/// poll and never seeded), and whether each notification group may notify this poll (at least one
/// of its sources has seeded). `legacy` — an upgraded config, primed or with seen ids already
/// stored — counts every source as seeded, so it notifies right away like the old whole-app flag.
/// A source that keeps failing just waits for its first success instead of holding the others back.
/// A config from before per-source priming counts as legacy (seed everything, notify right away)
/// only via the old `primed` flag, or via seen ids recorded while no per-source seeding had
/// happened yet — ids seeded per source must not flip a fresh install into legacy mode, or a
/// source that keeps failing would be marked seeded and notify on its first success.
fn legacy_priming(primed: bool, seen_free: usize, primed_sources: usize) -> bool {
    primed || (seen_free > 0 && primed_sources == 0)
}

fn priming_plan(legacy: bool, primed_sources: &HashSet<String>, sources: &[(&str, bool)]) -> (Vec<String>, bool, bool) {
    let seeded = |n: &str| legacy || primed_sources.contains(n);
    let to_seed = sources.iter().filter(|(n, ok)| *ok && !seeded(n)).map(|(n, _)| (*n).to_string()).collect();
    let games_notify = sources.iter().any(|(n, _)| *n != "steam-fw" && seeded(n));
    let weekends_notify = sources.iter().any(|(n, _)| *n == "steam-fw" && seeded(n));
    (to_seed, games_notify, weekends_notify)
}

/// What `last_sale_key` stores: the sale's theme key. A sale now always has one (from its banner or the calendar);
/// the generic "steam-sale" is only met in configs saved by older versions.
fn live_sale_key(live: Option<&LiveSale>) -> &str { live.map_or("steam-sale", |l| l.key.as_str()) }

/// The generic key and a themed key are one sale seen two ways (the banner rotates in and out of
/// the spotlight), so only a sale starting from nothing, or a different themed sale, is new.
/// A dated key (`winter@2026-12-17`) is a new sale when the same theme comes back next year.
fn is_new_sale<'a>(last: Option<&'a str>, key: &'a str) -> bool {
    last.is_none_or(|l| {
        let theme = |k: &'a str| k.split('@').next().unwrap_or(k);
        let (lt, kt) = (theme(l), theme(key));
        if lt == kt || lt == "steam-sale" || kt == "steam-sale" {
            match (l.split_once('@'), key.split_once('@')) {
                (Some((_, a)), Some((_, b))) => a != b,
                _ => false,
            }
        } else { true }
    })
}

/// Theme key plus the calendar start, so next year's sale of the same theme still notifies.
fn sale_memory_key(theme: &str, now_ms: u64) -> String {
    calendar_sale_on(now_ms).map(|s| format!("{theme}@{}", s.start)).unwrap_or_else(|| theme.to_string())
}

/// (new `last_sale_key`, new off-poll count) after a sale-detection poll. On "on", the themed
/// key wins and a generic one doesn't overwrite a themed key (the banner coming back isn't a
/// new sale). On "off", the key is cleared only after 2+ consecutive off polls: a single off
/// poll mid-sale (spotlight rotated) must not end the sale and re-send the "sale started" notice
/// when it flips back.
fn sale_key_after_poll(on: bool, key: &str, last_sale_key: Option<String>, off_polls: u64) -> (Option<String>, u64) {
    if on {
        let theme = key.split('@').next().unwrap_or(key);
        // A poll finishing just after the calendar cutoff can lose this sale's date.
        let drops_date = last_sale_key.as_deref().and_then(|k| k.split_once('@')).is_some_and(|(old, _)| old == key);
        let set = !drops_date && (theme != "steam-sale" || last_sale_key.is_none());
        (if set { Some(key.to_string()) } else { last_sale_key }, 0)
    } else {
        let n = off_polls + 1;
        (if n >= 2 { None } else { last_sale_key }, n)
    }
}

/// What the snapshot reports for a detected sale: the themed banner when there is one, else the
/// generic key. The UI keys the sale theme on this, so a sale detected while its banner is rotated
/// out of the spotlight must still read as "sale on", not as "no sale".
fn snapshot_live_sale(on: bool, live: Option<LiveSale>) -> Option<LiveSale> {
    if !on { return None }
    Some(live.unwrap_or_else(|| LiveSale { key: live_sale_key(None).into(), name: "Steam Sale".into(), url: None }))
}

async fn run_poll(app: &AppHandle, st: &AppState, generation: u64) -> Snapshot {
    let (settings, steam_id, gog, epic) = st.read(|d| {
        (d.settings.clone(), d.steam_id.clone(), d.gog.clone(), d.epic.clone())
    });
    if let Some(id) = &steam_id {
        let stale = st.read(|d| d.steam_profile.as_ref().is_some_and(|p| p.name.starts_with("Steam user ")));
        if stale {
            let (name, avatar) = steam_profile(id).await;
            if !name.starts_with("Steam user ") {
                st.edit(|d| if d.steam_id.as_deref() == Some(id.as_str()) {
                    d.steam_profile = Some(SteamProfile { steam_id: id.clone(), name, avatar });
                });
            }
        }
    }
    let prev = st.snapshot.lock().unwrap().as_ref().map(|(_, s)| s.clone()).unwrap_or_default();

    let source_errors = Mutex::new(Vec::<String>::new());

    // 1+2. Everything that needs no account, in parallel.
    // Steam's featuredcategories body is fetched once and shared by the sale detection and the
    // free-weekend list (that used to be two requests, one of them before this join).
    // On failure keep the last good items from that source (matched by id prefix) instead of blanking them.
    // Only a failed free-game source blocks the silent first seed. A sales or sale-detect
    // error is not part of that baseline, so it must not hold off free-game notifications.
    let fdc: tokio::sync::OnceCell<R<Value>> = tokio::sync::OnceCell::new();
    let sale = async {
        match fdc.get_or_init(featured_categories).await {
            // The calendar keeps a major sale "on" even when Steam's spotlight no longer advertises it.
            Ok(v) => Ok(combine_sale(sale_from_featured(v), now_ms())),
            // A failed Steam reply still leaves the calendar: a live sale must not vanish.
            Err(e) => {
                let pair = combine_sale((false, None), now_ms());
                if pair.0 { Ok(pair) } else { Err(e.clone()) }
            }
        }
    };
    let weekends = async {
        match fdc.get_or_init(featured_categories).await {
            Ok(v) => steam_free_weekends_in(v).await,
            Err(e) => Err(e.clone()),
        }
    };
    let free_failed = Mutex::new(false);
    // (rows, answered): a failed source restores its last good rows and counts as not answered,
    // so its first-run seed waits for a success (see priming_plan) and pruning is skipped.
    let log = |name: &str, r: R<Vec<Free>>, old: &[Free], prefix: &str| match r {
        Ok(v) => (v, true),
        Err(e) => {
            eprintln!("[{name}] {e}"); source_errors.lock().unwrap().push(failure(name, &e));
            *free_failed.lock().unwrap() = true;
            (restore_by_prefix(old, prefix), false)
        }
    };
    let loot = async { if settings.show_loot { Some(gamerpower_loot().await) } else { None } };
    let (sale_res, ef, sf, sk, sw, gp, lt, ss, gs, es, hot) = tokio::join!(
        sale, epic_free(), steam_free_featured(), steam_free_to_keep(), weekends, gamerpower(), loot,
        steam_sales(), gog_sales(), stores::epic_sales(), hot_deals(),
    );

    // 1b. Steam major sale (always checked: it also drives the sale themes)
    let live_sale = match sale_res {
        Ok((on, live)) => {
            // Keyed on the stable theme key: the banner's display text can change during one sale.
            let key = sale_memory_key(live_sale_key(live.as_ref()), now_ms());
            if on && settings.notify_major_sale && st.read(|d| is_new_sale(d.last_sale_key.as_deref(), &key)) {
                let name = live.as_ref().map_or("Steam Sale", |l| l.name.as_str());
                notify(app, "🎉 Steam sale started!", &format!("{name} is live — go grab some deals."));
            }
            st.edit(|d| {
                let (k, n) = sale_key_after_poll(on, &key, d.last_sale_key.clone(), d.sale_off_polls);
                d.last_sale_key = k;
                d.sale_off_polls = n;
            });
            snapshot_live_sale(on, live)
        }
        // app.js syncSaleTheme matches this "Steam sale detection" name to keep the theme as is
        Err(e) => { eprintln!("[sale-detect] {e}"); source_errors.lock().unwrap().push(failure("Steam sale detection", &e)); prev.live_sale.clone() }
    };

    // 1c. Heads-up the day before a major sale (from the SALES calendar, once per sale).
    // ponytail: UTC date, not the user's local one (std has no time zones), so it can fire a few hours early/late.
    if settings.notify_sale_soon {
        if let Some(sale) = sale_starting_tomorrow((now_ms() / 86_400_000) as i64) {
            if st.read(|d| d.last_sale_soon_key.as_deref() != Some(sale.start)) {
                let (title, body) = sale_soon_notice(sale);
                notify(app, &title, &body);
                st.edit(|d| d.last_sale_soon_key = Some(sale.start.into()));
            }
        }
    }

    // Not part of the first-poll seed (never notified), so a failure doesn't set free_failed.
    let free_loot = match lt {
        None => vec![],
        Some(Ok(v)) => v,
        Some(Err(e)) => {
            eprintln!("[GamerPower loot] {e}"); source_errors.lock().unwrap().push(failure("GamerPower loot", &e));
            restore_by_prefix(&prev.free_loot, "gp-loot-")
        }
    };
    // One Epic response feeds both lists; a failure keeps the last good upcoming list too.
    let (ef, free_upcoming) = match ef { Ok((now, next)) => (Ok(now), next), Err(e) => (Err(e), prev.free_upcoming.clone()) };
    let (ef, ef_ok) = log("Epic free games", ef, &prev.free_games, "epic-");
    let (sf, sf_ok) = log("Steam free games", sf, &prev.free_games, "steam-");
    let (sk, sk_ok) = log("Steam free to keep", sk, &prev.free_games, "steam-ftk-");
    let (sw, sw_ok) = log("Steam free weekends", sw, &prev.free_weekends, "steam-fw-");
    let (gp, gp_ok) = log("GamerPower giveaways", gp, &prev.free_games, "gp-");
    // Restored rows (the source failed this poll) can be giveaways that ended since they were
    // last observed: don't keep showing them as free now.
    let now_days = (now_ms() / 86_400_000) as i64;
    let ef: Vec<Free> = ef.into_iter().filter(|g| g.end_date.as_deref().is_none_or(|e| !iso8601_past(e, now_ms()))).collect();
    let gp: Vec<Free> = open_on(gp, now_days);
    // The five free-game sources with their rows and whether each answered this poll, for the
    // per-source first-run seed below. Order: giveaways, then weekends. (Owned, not borrowed:
    // this lives across the awaits below.)
    let src: [(&str, bool, Vec<Free>); 5] = [
        ("epic", ef_ok, ef), ("steam", sf_ok, sf), ("steam-ftk", sk_ok, sk), ("gamerpower", gp_ok, gp), ("steam-fw", sw_ok, sw),
    ];
    let raw_free_games: Vec<Free> = src[..4].iter().flat_map(|(_, _, l)| l.clone()).collect();
    let raw_free_weekends: Vec<Free> = src[4].2.clone();
    let free_games = dedupe_free(raw_free_games.clone());
    let free_weekends = dedupe_free(raw_free_weekends.clone());
    let free_loot = drop_listed_loot(open_on(free_loot, now_days), &free_games);
    let free_upcoming: Vec<Free> = free_upcoming.into_iter()
        .filter(|g| g.starts.as_deref().is_none_or(|s| !iso8601_past(s, now_ms())))
        .filter(|g| g.end_date.as_deref().is_none_or(|e| !iso8601_past(e, now_ms())))
        .collect();
    let deals_of = |name: &str, r: R<Vec<Deal>>, old: &Vec<Deal>| r.unwrap_or_else(|e| { eprintln!("[{name}] {e}"); source_errors.lock().unwrap().push(failure(name, &e)); old.clone() });
    let sales = Sales {
        steam: deals_of("Steam sales", ss, &prev.sales.steam),
        gog: deals_of("GOG sales", gs, &prev.sales.gog),
        epic: deals_of("Epic sales", es, &prev.sales.epic),
    };
    let (mut deals, deals_source, deals_error, cs_stores) = hot;
    if deals_error.is_some() { deals = prev.deals.clone(); } else { carry_deal_lowest(&mut deals, &prev.deals); } // keep the last good hot deals

    // 3. Wishlists. The three stores are independent, each a chain of requests: fetch them in
    // parallel. Drop a store's rows when that sign-in changed during this poll:
    // Ok(empty) so a failure cannot restore the previous account's wishlist.
    let steam_fut = async {
        let mut private = false;
        let mut res = Ok(vec![]);
        if let Some(id) = &steam_id {
            res = steam_wishlist(id).await;
            if st.read(|d| d.steam_id.as_deref() == Some(id.as_str())) && matches!(&res, Ok(v) if v.is_empty()) {
                let p = steam_profile_private(id).await;
                if st.read(|d| d.steam_id.as_deref() == Some(id.as_str())) { private = p; }
            }
            let still = st.read(|d| d.steam_id.as_deref() == Some(id.as_str()));
            if !still { private = false; }
            if !still { res = Ok(vec![]); }
        }
        (res, private)
    };
    let gog_fut = async {
        let Some(t) = gog else { return Ok(vec![]) };
        let started = t.refresh_token.clone();
        match fresh_tokens(app, st, t, true).await {
            Ok(t) if same_refresh(st, true, &t.refresh_token) => {
                if t.avatar.is_none() || t.name == "GOG user" {
                    let (name, _, _, avatar) = stores::gog_user(&t.access_token).await;
                    st.edit(|d| if let Some(g) = d.gog.as_mut() {
                        if g.refresh_token == t.refresh_token {
                            if name != "GOG user" { g.name = name; }
                            if let Some(a) = avatar { g.avatar = Some(a); }
                        }
                    });
                }
                let res = if same_refresh(st, true, &t.refresh_token) { stores::gog_wishlist(&t.access_token).await } else { Ok(vec![]) };
                if same_refresh(st, true, &t.refresh_token) { res } else { Ok(vec![]) }
            }
            Ok(_) => Ok(vec![]),
            Err(e) if same_refresh(st, true, &started) => Err(e),
            Err(_) => Ok(vec![]),
        }
    };
    let epic_fut = async {
        let Some(t) = epic else { return Ok(vec![]) };
        let started = t.refresh_token.clone();
        match fresh_tokens(app, st, t, false).await {
            Ok(t) if same_refresh(st, false, &t.refresh_token) => {
                let res = stores::epic_wishlist(&t.access_token).await;
                if same_refresh(st, false, &t.refresh_token) { res } else { Ok(vec![]) }
            }
            Ok(_) => Ok(vec![]),
            Err(e) if same_refresh(st, false, &started) => Err(e),
            Err(_) => Ok(vec![]),
        }
    };
    let ((sres, spriv), gres, eres) = tokio::join!(steam_fut, gog_fut, epic_fut);
    let mut wishlist_errors = HashMap::new();
    let mut wishlist = vec![];
    let wishlist_private = spriv;
    wishlist.extend(keep_or_fail(sres, "steam", &prev, &mut wishlist_errors));
    wishlist.extend(keep_or_fail(gres, "gog", &prev, &mut wishlist_errors));
    wishlist.extend(keep_or_fail(eres, "epic", &prev, &mut wishlist_errors));

    // 4. The wishlist price pass and the ProtonDB tiers / Steam title matches for everything listed
    // are independent of each other, so they run together. The CheapShark stores map from the hot
    // deals fetch is reused instead of fetching the same list again. Games listed without a Steam
    // appid (Epic, GOG, other stores) are matched by title first.
    let frees = || free_games.iter().chain(&free_weekends).chain(&free_upcoming);
    let deals_all = || sales.steam.iter().chain(&sales.gog).chain(&sales.epic).chain(&deals);
    let fd_titles: Vec<String> = frees().filter(|g| g.app_id.is_none()).map(|g| g.title.clone())
        .chain(deals_all().filter(|d| d.app_id.is_none()).map(|d| d.title.clone())).collect();
    let fd_ids: Vec<String> = frees().filter_map(|g| g.app_id.clone()).chain(deals_all().filter_map(|d| d.app_id.clone())).collect();
    let w_titles: Vec<String> = wishlist.iter().filter(|w| w.app_id.is_none()).map(|w| w.name.clone()).collect();
    let w_ids: Vec<String> = wishlist.iter().filter_map(|w| w.app_id.clone()).collect();
    // One lookup pass over both lists, dispatched together: a title or appid present in the
    // free/deal lists AND the wishlist is asked about once (two concurrent passes would both
    // miss the cache and send the same request; two sequential ones are what made the poll
    // slow). Each list keeps its OWN share of the lookup caps, so a long free/deal list can't
    // starve the wishlist of matches (the caps are per group, like the old per-pass caps).
    // appid → gameID and title → gameID first, one request per key (CheapShark's
    // `games?steamAppID=` answers a list only for its first appid), cached in Db for a
    // week, at most CS_LOOKUP_PER_POLL new keys per group per poll, 4 at a time. The
    // batched `games?ids=` lookup in attach_cheapest_in then answers every resolved game.
    // These run with the ProtonDB/title pass, which is independent of them.
    let (cs_apps, cs_titles) = cs_lookup_keys(&wishlist);
    let (cs_res, proton_res) = tokio::join!(
        async {
            let app_games = cs_appid_games(st, &cs_apps).await;
            let title_games = cs_title_games(st, &cs_titles).await;
            (app_games, title_games)
        },
        async {
            let ids = steam_matches(st, &[&fd_titles, &w_titles]).await;
            // `ids` is keyed by the ORIGINAL title (that's what steamIds / Proton::tier read),
            // so look the titles up as they are, not normalized.
            let fd_all: Vec<String> = fd_ids.iter().cloned()
                .chain(fd_titles.iter().filter_map(|t| ids.get(t).cloned())).collect();
            let w_all: Vec<String> = w_ids.iter().cloned()
                .chain(w_titles.iter().filter_map(|t| ids.get(t).cloned())).collect();
            let tiers = proton_tiers(st, &[&fd_all, &w_all]).await;
            (ids, tiers)
        },
    );
    let (app_games, title_games) = cs_res;
    let (ids, tiers) = proton_res;
    let proton = Proton { tiers, ids };
    let (cs_err, unanswered) = attach_cheapest_in(&mut wishlist, cs_stores, &app_games, &title_games).await;

    // Sale keys of the items CheapShark gave no answer for this poll: a price target on them must
    // not re-arm — the poll right after a restart or sign-in has no last-good offer to carry, and
    // re-arming would notify again once CheapShark answers. Batches that DID answer keep their
    // fresh offers even when a sibling batch hit the 429 cooldown (reported once via cs_err).
    if let Some(e) = &cs_err {
        eprintln!("[wishlist prices] {e}");
        source_errors.lock().unwrap().extend(price_failure(e, deals_error.as_deref()));
    }
    let cs_unanswered: HashSet<String> = {
        let keys = unanswered.iter().map(|&i| sale_key(&wishlist[i])).collect();
        carry_cheapest(&mut wishlist, &prev.wishlist, &unanswered);
        keys
    };

    // First-run seeding is per source: on a fresh install each source's ids are recorded silently
    // on its first success, and only sources that have seeded notify — so one source that keeps
    // failing no longer stops the app from ever priming (and from sending free-game alerts).
    // An upgraded config (primed, or seen ids already stored) counts every source as seeded and
    // notifies right away, as the old whole-app flag did. (After the tier lookups above, so the
    // free-game alerts can name the tier.)
    let had_errors = *free_failed.lock().unwrap();
    let legacy = st.read(|d| legacy_priming(d.primed, d.seen_free_ids.len(), d.primed_sources.len()));
    let primed_before = st.read(|d| d.primed_sources.clone());
    let plan_src: Vec<(&str, bool)> = src.iter().map(|(n, ok, _)| (*n, *ok)).collect();
    let (to_seed, games_notify, weekends_notify) = priming_plan(legacy, &primed_before, &plan_src);
    // Fresh candidates are computed against the seen ids as they were BEFORE this poll's seeding,
    // and only from sources seeded before this poll: a source's first success seeds silently and
    // must not suppress a giveaway an already-seeded source also lists (its raw id would land in
    // seen_free_ids and hide the row from fresh_free).
    // Decided by FETCHER, not by `Free.source` (the store platform: a GamerPower row says "gog"/"other").
    let seeded_keys = seeded_free_keys(legacy, &primed_before, &src);
    let seeded_before = |g: &Free| seeded_keys.contains(&free_key(g));
    let (fresh_games, unseen_games) = st.read(|d| (
        fresh_free(&free_games, &raw_free_games, &d.seen_free_ids, &d.settings.hidden).into_iter().filter(|g| seeded_before(g)).collect::<Vec<_>>(),
        raw_free_games.iter().any(|r| !d.seen_free_ids.contains(&r.id)),
    ));
    let (fresh_weekends, unseen_weekends) = st.read(|d| (
        fresh_free(&free_weekends, &raw_free_weekends, &d.seen_free_ids, &d.settings.hidden).into_iter().filter(|g| seeded_before(g)).collect::<Vec<_>>(),
        raw_free_weekends.iter().any(|r| !d.seen_free_ids.contains(&r.id)),
    ));
    if legacy && st.read(|d| !d.primed || d.primed_sources.len() < src.len()) {
        st.edit(|d| { d.primed = true; for (n, _, _) in &src { d.primed_sources.insert(n.to_string()); } });
    } else if !to_seed.is_empty() {
        let now = now_ms();
        st.edit(|d| {
            for (n, _, list) in &src {
                if to_seed.iter().any(|s| s == n) {
                    d.primed_sources.insert(n.to_string());
                    remember_free(&mut d.seen_free_ids, list, now);
                }
            }
        });
    }
    if games_notify && settings.notify_free_game { notify_new_free(app, st, &fresh_games, unseen_games, &raw_free_games, false, &proton); }
    if weekends_notify && settings.notify_free_weekend { notify_new_free(app, st, &fresh_weekends, unseen_weekends, &raw_free_weekends, true, &proton); }

    // Refresh the last-seen timestamps of every OBSERVED (successful source) id on EVERY poll —
    // even when another source failed (its rows are restored, not observed) and even when no new
    // ids arrive (notify_new_free returns early then). Only the deletion pass needs all sources.
    {
        let now = now_ms();
        st.edit(|d| {
            for (_, ok, list) in &src {
                if *ok { for g in list { d.seen_free_ids.listed_now(g.id.clone(), now); } }
            }
        });
    }
    // Prune the seen-id history once per poll, against both free lists together (see prune_seen_free).
    // Skipped when a free-game source failed this poll: with an empty previous snapshot its rows are
    // not restored, and pruning then could drop history the source would re-notify once it recovers.
    if !had_errors {
        let now = now_ms();
        st.edit(|d| {
            let live: HashSet<String> = raw_free_games.iter().chain(raw_free_weekends.iter()).map(|g| g.id.clone()).collect();
            prune_seen_free(&mut d.seen_free_ids, &live, now);
        });
    }

    // Restored rows carry last poll's prices: a failed store keeps its sale and target state instead of firing on them.
    let fresh = answered_rows(&wishlist, &wishlist_errors);
    let notify_now = st.read(|d| d.settings.clone());
    if notify_now.notify_wishlist_sale { notify_wishlist(app, st, generation, &fresh, &wishlist, &wishlist_errors, &proton); }
    else {
        // Prune stale keys, but do not record new qualifying sales: docs say those are kept only while alerts are on.
        st.edit_at(Some(generation), |d| prune_sale_keys(&mut d.seen_sale_ids, &wishlist, &wishlist_errors));
    }
    notify_targets(app, st, generation, &fresh, &cs_unanswered); // setting a target is the opt-in, so no extra toggle
    if notify_now.notify_big_deal { notify_big_deals(app, st, &deals, deals_error.is_none(), &proton); }
    else if deals_error.is_none() {
        st.edit(|s| prune_deal_ids(&mut s.seen_deal_ids, &deals));
    }

    Snapshot {
        // Report the outcome after this poll's writes, including successful retries.
        save_error: st.save_error.lock().unwrap().as_deref().map(|why| failure("Settings aren't being saved", why)),
        free_games, free_weekends, free_upcoming, free_loot, sales, live_sale, deals, deals_source, deals_error,
        wishlist, wishlist_private, wishlist_errors, source_errors: {
            let mut errs = source_errors.into_inner().unwrap();
            if let Some(note) = st.config_reset.lock().unwrap().clone() { errs.insert(0, note); }
            errs
        }, last_checked: now_ms(),
        proton: proton.tiers, steam_ids: proton.ids,
    }
}

const PROTON_TTL_MS: u64 = 7 * 86_400_000;
/// A game not listed for this long is dropped from the cache.
const PROTON_FORGET_MS: u64 = 30 * 86_400_000;
/// ProtonDB lookups per group per poll (4 at a time): the free/deal and wishlist lists are
/// separate groups, so a big one can't eat the other's share. A big wishlist still fills in
/// over a few polls instead of hammering ProtonDB.
const PROTON_PER_POLL: usize = 60;
/// Steam store searches per group per poll, same reason; they share Steam's rate limit with
/// the sales and wishlist fetches, so a big GOG/Epic wishlist is matched over a few polls instead.
const STEAM_MATCH_PER_POLL: usize = 20;
/// CheapShark gameID lookups per group per poll (4 at a time, cached in Db for a week): the
/// appid → gameID map is one request per appid (a `steamAppID=` list answers only the first),
/// so a big wishlist's gameIDs fill in over a few polls instead of one burst.
const CS_LOOKUP_PER_POLL: usize = 20;

/// Keys that need a lookup: missing from the cache or older than a week, at most `cap`.
fn proton_stale(cache: &HashMap<String, ProtonEntry>, ids: &[String], now: u64, cap: usize) -> Vec<String> {
    let mut uniq = HashSet::new();
    ids.iter().filter(|id| uniq.insert(*id))
        .filter(|id| cache.get(*id).is_none_or(|e| now.saturating_sub(e.at) > PROTON_TTL_MS))
        .take(cap).cloned().collect()
}

/// Store this round's answers (`Err` keeps the old entry, so it is retried) and drop
/// entries for games that have not been listed for 30 days.
fn proton_apply(cache: &mut HashMap<String, ProtonEntry>, got: Vec<(String, R<Option<String>>)>, now: u64) {
    for (id, tier) in got {
        match tier {
            Ok(tier) => { cache.insert(id, ProtonEntry { tier, at: now }); }
            Err(e) => eprintln!("[protondb] {id}: {e}"),
        }
    }
    cache.retain(|_, e| now.saturating_sub(e.at) < PROTON_FORGET_MS);
}

/// (key → answer) for the listed keys, from the cache as it is now. A cached `None` is a confident
/// "no" only while it is fresh (stored only for a healthy `Ok(None)`): an expired one survives only
/// because its refresh failed, so it is left out and its item stays unanswered (a fired price target
/// on it is not re-armed by a stale "no offer"). Positive answers are always projected.
fn proton_known_full(cache: &HashMap<String, ProtonEntry>, ids: &[String], now: u64) -> HashMap<String, Option<String>> {
    ids.iter()
        .filter_map(|id| cache.get(id).filter(|e| e.tier.is_some() || now.saturating_sub(e.at) <= PROTON_TTL_MS).map(|e| (id.clone(), e.tier.clone())))
        .collect()
}

/// Keys that need a lookup across several groups: missing from the cache or older than a week,
/// at most `cap` PER GROUP (so a long first group can't eat another group's share), duplicates
/// across groups dispatched once.
fn proton_stale_groups(cache: &HashMap<String, ProtonEntry>, groups: &[&[String]], now: u64, cap: usize) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for g in groups { out.extend(proton_stale(cache, g, now, cap)); }
    let mut seen = HashSet::new();
    out.retain(|k| seen.insert(k.clone()));
    out
}

/// Cached answers for the keys of several `groups` (`Db.proton` or `Db.steam_ids`, picked by
/// `cache`/`cache_mut`), first asking `ask` about the missing and week-old ones (per-group cap),
/// 4 at a time.
async fn proton_cached_groups<F: std::future::Future<Output = R<Option<String>>>>(
    st: &AppState, groups: &[&[String]], cap: usize,
    cache: fn(&Db) -> &HashMap<String, ProtonEntry>, cache_mut: fn(&mut Db) -> &mut HashMap<String, ProtonEntry>,
    ask: impl Fn(String) -> F,
) -> HashMap<String, Option<String>> {
    let now = now_ms();
    let stale: Vec<String> = st.read(|d| proton_stale_groups(cache(d), groups, now, cap));
    use futures::StreamExt;
    let got: Vec<(String, R<Option<String>>)> = futures::stream::iter(stale)
        .map(|k| { let a = ask(k.clone()); async move { (k, a.await) } })
        .buffer_unordered(4).collect().await;
    let all: Vec<String> = groups.iter().flat_map(|g| g.iter().cloned()).collect();
    if got.is_empty() { return st.read(|d| proton_known_full(cache(d), &all, now)); }
    st.edit(|d| { proton_apply(cache_mut(d), got, now); proton_known_full(cache(d), &all, now) })
}

/// Steam appid → ProtonDB tier for the `id_groups` from the cache, first looking up the missing
/// and week-old ones (per-group cap). Linux only: the tier says how a game runs through Proton,
/// which means nothing on Windows/macOS. A failed lookup keeps the old entry and is retried
/// next poll; it's not worth an error box.
async fn proton_tiers(st: &AppState, id_groups: &[&[String]]) -> HashMap<String, String> {
    if !cfg!(target_os = "linux") { return HashMap::new(); }
    proton_cached_groups(st, id_groups, PROTON_PER_POLL, |d| &d.proton, |d| &mut d.proton, |id| async move { protondb_tier(&id).await }).await
        .into_iter().filter_map(|(k, v)| v.map(|v| (k, v))).collect()
}

/// Steam appid → CheapShark gameID for the wishlist (`games?steamAppID=` takes a single appid —
/// a list answers only the first), from the `cs_appids` cache, first looking up the missing and
/// week-old ones: at most CS_LOOKUP_PER_POLL per poll, 4 at a time, one request per appid.
async fn cs_appid_games(st: &AppState, apps: &[String]) -> HashMap<String, Option<String>> {
    let group = [apps];
    proton_cached_groups(st, &group, CS_LOOKUP_PER_POLL, |d| &d.cs_appids, |d| &mut d.cs_appids,
        |a| async move { cheapshark_game_for_appid(&a).await }).await
}

/// Store title → CheapShark gameID for wishlist items without a Steam appid, from the
/// `cs_titles` cache, same per-poll cap and concurrency (one exact-title request per title).
async fn cs_title_games(st: &AppState, titles: &[String]) -> HashMap<String, Option<String>> {
    let group = [titles];
    proton_cached_groups(st, &group, CS_LOOKUP_PER_POLL, |d| &d.cs_titles, |d| &mut d.cs_titles,
        |t| async move { cheapshark_game_for_title(&t).await }).await
}

/// The `steam_matches` result: keyed by the ORIGINAL title (that is what `Db.steam_ids`, the
/// snapshot's `steamIds` and `Proton::tier` all read), with the appid found under the
/// normalised key. Looking the result up by `norm_title(t)` instead would miss any title whose
/// normalisation changes it ("Hades™").
fn title_match_map(titles: &[&String], ids_by_key: &HashMap<String, Option<String>>) -> HashMap<String, String> {
    titles.iter().filter_map(|t| Some(((*t).clone(), ids_by_key.get(&norm_title(t)).and_then(|o| o.clone())?))).collect()
}

/// Listed title → Steam appid for the `title_groups` (games listed without one: Epic, GOG, other
/// stores), matched by title (`steam_appid_for_title`, only a confident match) and cached by
/// `norm_title` in `Db.steam_ids` like the tiers. Linux only, like the tiers it feeds.
async fn steam_matches(st: &AppState, title_groups: &[&[String]]) -> HashMap<String, String> {
    if !cfg!(target_os = "linux") { return HashMap::new(); }
    let mut uniq = HashSet::new();
    let titles: Vec<&String> = title_groups.iter().flat_map(|g| g.iter()).filter(|t| uniq.insert(*t)).collect();
    let key_groups: Vec<Vec<String>> = title_groups.iter()
        .map(|g| g.iter().map(|t| norm_title(t)).filter(|k| !k.is_empty()).collect()).collect();
    let key_refs: Vec<&[String]> = key_groups.iter().map(|g| g.as_slice()).collect();
    let ids = proton_cached_groups(st, &key_refs, STEAM_MATCH_PER_POLL, |d| &d.steam_ids, |d| &mut d.steam_ids, |k| async move { steam_appid_for_title(&k).await }).await;
    title_match_map(&titles, &ids)
}

/// What the 🐧 tags need: Steam appid → tier, and listed title → matched appid for games without one.
#[derive(Default)]
struct Proton { tiers: HashMap<String, String>, ids: HashMap<String, String> }

impl Proton {
    /// The game's own appid wins; a title match only stands in when it has none.
    fn tier(&self, app_id: &Option<String>, title: &str) -> Option<&String> {
        self.tiers.get(app_id.as_ref().or_else(|| self.ids.get(title))?)
    }
}

/// " · ProtonDB: Gold" for a game with a known tier, else "".
fn proton_suffix(app_id: &Option<String>, title: &str, proton: &Proton) -> String {
    let Some(tier) = proton.tier(app_id, title) else { return String::new() };
    let mut c = tier.chars();
    c.next().map_or(String::new(), |f| format!(" · ProtonDB: {}{}", f.to_uppercase(), c.as_str()))
}

/// True when this store's slot still holds `refresh` (the token this poll is acting for).
fn same_refresh(st: &AppState, gog: bool, refresh: &str) -> bool {
    st.read(|d| {
        let slot = if gog { &d.gog } else { &d.epic };
        slot.as_ref().is_some_and(|s| s.refresh_token == refresh)
    })
}

/// Refresh GOG/Epic tokens when they're about to expire and persist the result.
/// Writes only if the slot still holds the refresh token this call started with, so a logout
/// or a newer sign-in is not overwritten by the in-flight refresh.
async fn fresh_tokens(_app: &AppHandle, st: &AppState, t: Tokens, gog: bool) -> R<Tokens> {
    if !t.stale() { return Ok(t); }
    let n = if gog { stores::gog_refresh(&t).await } else { stores::epic_refresh(&t).await }
        .map_err(|e| format!("{e} — sign in again"))?;
    let saved = n.clone();
    st.edit(|d| {
        let slot = if gog { &mut d.gog } else { &mut d.epic };
        let same = slot.as_ref().is_some_and(|s| s.refresh_token == t.refresh_token);
        if same { *slot = Some(saved); }
    });
    Ok(n)
}

/// The stores map the wishlist price pass should use: the one shared with the hot-deals fetch,
/// or a fresh request when that one failed (it comes back empty) — a transient store-list
/// failure must not also block "cheaper elsewhere" store naming for this poll.
async fn stores_for_prices(shared: HashMap<String, String>) -> HashMap<String, String> {
    if shared.is_empty() { cheapshark_stores_cached().await } else { shared }
}

/// Hot deals, plus the CheapShark stores map they were named with (the wishlist price pass
/// reuses it instead of fetching the store list again). On a failed deals list the stores are
/// still fetched, so "cheaper elsewhere" can keep naming stores.
async fn hot_deals() -> (Vec<Deal>, String, Option<String>, HashMap<String, String>) {
    match cheapshark_deals_with_stores().await {
        Ok((d, stores)) => (d, "CheapShark".into(), None, stores_for_prices(stores).await),
        Err(e) => (vec![], String::new(), Some(e), cheapshark_stores_cached().await),
    }
}

struct Notice { title: String, body: String }

/// Hidden games match by title, ignoring case and spacing, so they match across stores.
fn normalize_title(title: &str) -> String {
    title.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

fn is_hidden(hidden: &[String], title: &str) -> bool {
    let key = normalize_title(title);
    hidden.iter().any(|h| normalize_title(h) == key)
}

/// Titles as shown (spacing tidied), without duplicates; only the newest 500 are kept.
fn normalize_hidden(hidden: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for title in hidden {
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        if !title.is_empty() && !is_hidden(&out, &title) { out.push(title); }
    }
    if out.len() > 500 { out.drain(..out.len() - 500); }
    out
}

/// Already notified when `seen` has the id of any raw (pre-dedupe) row for the same game, from any source.
/// `free_key`s of the rows listed by fetchers that had seeded before this poll (every fetcher on a
/// legacy config): only those may notify. A deduped row matches by key, so it counts when ANY
/// seeded fetcher lists the same game.
fn seeded_free_keys(legacy: bool, primed_before: &HashSet<String>, src: &[(&str, bool, Vec<Free>)]) -> HashSet<String> {
    src.iter().filter(|(n, _, _)| legacy || primed_before.contains(*n)).flat_map(|(_, _, l)| l.iter().map(free_key)).collect()
}

fn fresh_free<'a>(items: &'a [Free], raw: &[Free], seen: &SeenFreeIds, hidden: &[String]) -> Vec<&'a Free> {
    items.iter().filter(|g| !raw.iter().any(|r| free_key(r) == free_key(g) && seen.contains(&r.id)) && !is_hidden(hidden, &g.title)).collect()
}

/// One game gets its own notice. Several share one, listing every title.
fn free_notice(fresh: &[&Free], weekend: bool, proton: &Proton) -> Option<Notice> {
    match fresh {
        [] => None,
        [g] => Some(Notice {
            title: if weekend { format!("Free weekend: {}", g.title) } else { format!("Free: {}", g.title) },
            body: format!("{} is free on {}!{}", g.title, store_label(&g.source), proton_suffix(&g.app_id, &g.title, proton)),
        }),
        many => {
            // Cap the body like the wishlist/target notices: a long giveaway list would otherwise
            // build a notification body the OS truncates mid-title or rejects outright.
            let names: Vec<&str> = many.iter().take(4).map(|g| g.title.as_str()).collect();
            Some(Notice {
                title: format!("{} free {} available", many.len(), if weekend { "weekend games" } else { "games" }),
                body: names.join(", ") + if many.len() > 4 { "…" } else { "" },
            })
        }
    }
}

/// Record every listed game, hidden ones too, so unhiding one later does not announce it as new.
fn remember_free(seen: &mut SeenFreeIds, games: &[Free], now: u64) {
    for g in games { seen.listed_now(g.id.clone(), now); }
}

/// Pruning threshold for the seen-id history, applied once per poll in `run_poll` against the
/// combined giveaway + weekend ids (pruning inside each `notify_new_free` call would drop the
/// other list's still-listed ids and re-notify them). It is a threshold, not a hard cap: a current
/// feed larger than this keeps all of its own ids. Past it only still-listed ids are kept — and a
/// game that delists and much later relists may notify again. Pruning is skipped while any
/// free-game source fails, so during an outage the history can grow past the cap until a fully
/// successful poll prunes it back.
const SEEN_FREE_CAP: usize = 20_000;
/// A seen free id not listed for this long is forgotten, so a giveaway that repeats under the
/// same id months later (Epic re-runs, `steam-ftk-<appid>`, GamerPower ids) notifies again.
const SEEN_FREE_FORGET_MS: u64 = 30 * 86_400_000;
/// Prune once per poll against the combined live ids. Live ids are refreshed first (a continuously
/// listed game never ages out). For an absent id the forget clock starts at its FIRST observed
/// absence (`absent_since`), not at its last-seen time — so a polling gap with no successful poll
/// in between never counts as confirmed absence, and a one-poll omission cannot prune an id.
fn prune_seen_free(seen: &mut SeenFreeIds, live: &HashSet<String>, now: u64) {
    for id in live { seen.listed_now(id.clone(), now); }
    for (id, at) in seen.0.iter_mut() {
        if !live.contains(id) && at.absent_since == 0 { at.absent_since = now; }
    }
    seen.0.retain(|id, at| live.contains(id) || now.saturating_sub(at.absent_since) < SEEN_FREE_FORGET_MS);
    if seen.len() > SEEN_FREE_CAP { seen.0.retain(|id, _| live.contains(id)); }
}

/// Record this poll's raw ids (hidden ones too) and notify about the fresh rows the caller
/// computed against the pre-seed seen set (see run_poll).
fn notify_new_free(app: &AppHandle, st: &AppState, fresh: &[&Free], unseen: bool, raw: &[Free], weekend: bool, proton: &Proton) {
    if !unseen { return; }
    st.edit(|d| remember_free(&mut d.seen_free_ids, raw, now_ms()));
    if let Some(n) = free_notice(fresh, weekend, proton) { notify(app, &n.title, &n.body); }
}

fn discount(w: &WishItem) -> u32 { w.price_info.as_ref().map_or(0, |p| p.discount) }

/// The cuts Settings offers (`cuts` in app.js).
const WISHLIST_CUTS: [u32; 5] = [10, 20, 30, 50, 75];
const BIG_DEAL_CUTS: [u32; 5] = [50, 60, 75, 85, 90];

fn clamp_cut(value: u32, allowed: &[u32]) -> u32 {
    *allowed.iter().min_by_key(|&&cut| (cut.abs_diff(value), cut)).unwrap()
}

/// Notification cuts snap to the choices Settings offers; a hand-edited 0 would list every wishlist row as on sale.
/// The poll interval is held to 5 minutes..a day, so a hand-edited huge value can't overflow the sleep.
fn snap_cuts(settings: &mut Settings) {
    settings.check_interval = settings.check_interval.clamp(5, 1440);
    settings.wishlist_min_cut = clamp_cut(settings.wishlist_min_cut, &WISHLIST_CUTS);
    settings.big_deal_min_cut = clamp_cut(settings.big_deal_min_cut, &BIG_DEAL_CUTS);
    for launcher in [&mut settings.launcher_gog, &mut settings.launcher_epic] {
        if !matches!(launcher.as_str(), "auto" | "native" | "browser") { *launcher = "auto".into(); }
    }
}

fn sale_key(w: &WishItem) -> String { format!("{}:{}", w.store, w.id) }

/// At the configured cut or more, and not already notified for this sale.
fn fresh_wishlist<'a>(items: &'a [WishItem], seen: &HashSet<String>, hidden: &[String], min_cut: u32) -> Vec<&'a WishItem> {
    items.iter().filter(|w| discount(w) >= min_cut && !seen.contains(&sale_key(w)) && !is_hidden(hidden, &w.name)).collect()
}

/// One game names its price. Several share one notice, the first four names, then an ellipsis.
fn wishlist_notice(fresh: &[&WishItem], proton: &Proton) -> Option<Notice> {
    match fresh {
        [] => None,
        [w] => {
            let p = w.price_info.as_ref().unwrap();
            Some(Notice {
                title: format!("🏷️ {} is on sale!", w.name),
                // No formatted price (Epic may not send one): name the store, never an empty "now  on" (no $ either: not every price is USD)
                body: match &p.formatted {
                    Some(formatted) => format!("{}% off — now {formatted} on {}{}", p.discount, store_label(&w.store), proton_suffix(&w.app_id, &w.name, proton)),
                    None => format!("{}% off on {}{}", p.discount, store_label(&w.store), proton_suffix(&w.app_id, &w.name, proton)),
                },
            })
        }
        many => {
            let names: Vec<&str> = many.iter().take(4).map(|w| w.name.as_str()).collect();
            Some(Notice {
                title: format!("{} wishlist games on sale", many.len()),
                body: names.join(", ") + if many.len() > 4 { "…" } else { "" },
            })
        }
    }
}

/// Record every sale at the cut (what we just notified, plus hidden games so unhiding one does not
/// announce an old sale). Forget a game once its discount falls under 5% so the next
/// sale notifies again. A deeper cut while it stays at 5% or more does not.
fn remember_wishlist(seen: &mut HashSet<String>, items: &[WishItem], min_cut: u32) {
    seen.extend(items.iter().filter(|w| discount(w) >= min_cut).map(sale_key));
    // A row with no price (e.g. missing Steam item details) cannot confirm the sale ended.
    for w in items { if w.price_info.as_ref().is_some_and(|p| p.discount < 5) { seen.remove(&sale_key(w)); } }
}

fn notify_wishlist(app: &AppHandle, st: &AppState, at: u64, items: &[WishItem], listed: &[WishItem], errors: &HashMap<String, String>, proton: &Proton) {
    // Check, notify and write under one lock: a poll from before an account change must neither notify nor record,
    // and a logout cannot slip in between the check and the notice.
    st.edit_at(Some(at), |d| {
        let min_cut = d.settings.wishlist_min_cut;
        let n = wishlist_notice(&fresh_wishlist(items, &d.seen_sale_ids, &d.settings.hidden, min_cut), proton);
        if let Some(n) = n { notify(app, &n.title, &n.body); }
        remember_wishlist(&mut d.seen_sale_ids, items, min_cut);
        prune_sale_keys(&mut d.seen_sale_ids, listed, errors);
    });
}

/// Price compared with a target: the cheaper offer elsewhere if any (the link the UI opens), else the store's own.
/// USD only: targets are entered in dollars and CheapShark prices are USD.
fn target_price(w: &WishItem) -> Option<f64> {
    let p = w.price_info.as_ref().filter(|p| p.currency.as_deref() == Some("USD") && p.fin.is_finite() && p.fin >= 0.0)?;
    Some(w.cheapest.as_ref().map_or(p.fin, |c| c.price.min(p.fin)))
}

/// A wishlist item with its price and the target it reached.
type TargetHit<'a> = (&'a WishItem, f64, f64);

/// Items at or under their target that have not fired for that target yet (with price and target),
/// and the new fired map: a target re-arms once the price goes back above it or the target changes —
/// unless CheapShark gave no answer for the item this poll (`unanswered`), in which case the fired
/// state is kept: a poll with no CheapShark answer (right after a restart or sign-in) must not
/// re-arm the target and notify again once CheapShark answers.
/// Hidden games never notify, but they still record the fired state, so unhiding one does not notify
/// a hit that happened while it was hidden. An item missing from this poll (or without a USD price)
/// keeps its state.
fn target_hits<'a>(items: &'a [WishItem], targets: &HashMap<String, f64>, fired: &HashMap<String, f64>, hidden: &[String], unanswered: &HashSet<String>)
    -> (Vec<TargetHit<'a>>, HashMap<String, f64>) {
    let mut next: HashMap<String, f64> = fired.iter().filter(|(k, v)| targets.get(*k) == Some(v)).map(|(k, v)| (k.clone(), *v)).collect();
    let mut hits = vec![];
    for w in items {
        let key = sale_key(w);
        let (Some(&target), Some(price)) = (targets.get(&key), target_price(w)) else { continue };
        if price > target + 0.005 {
            if !unanswered.contains(&key) { next.remove(&key); }
        } else if !next.contains_key(&key) {
            next.insert(key, target);
            if !is_hidden(hidden, &w.name) { hits.push((w, price, target)); }
        }
    }
    (hits, next)
}

fn target_notice(hits: &[TargetHit]) -> Option<Notice> {
    match hits {
        [] => None,
        [(w, price, target)] => {
            let store = w.cheapest.as_ref().map_or(store_label(&w.store), |c| c.store.as_str()); // set only when cheaper
            Some(Notice { title: format!("Under your target: {}", w.name), body: format!("{} is ${price:.2} on {store} (target ${target:.2})", w.name) })
        }
        many => {
            let names: Vec<&str> = many.iter().take(4).map(|h| h.0.name.as_str()).collect();
            Some(Notice { title: format!("{} wishlist games under your target", many.len()), body: names.join(", ") + if many.len() > 4 { "…" } else { "" } })
        }
    }
}

fn notify_targets(app: &AppHandle, st: &AppState, generation: u64, items: &[WishItem], unanswered: &HashSet<String>) {
    // Check, notify and write under one lock (see notify_wishlist).
    st.edit_at(Some(generation), |d| if let Some(n) = record_targets(d, items, unanswered) { notify(app, &n.title, &n.body); });
}

/// Record which targets fired and return the notice for the new hits.
fn record_targets(d: &mut Db, items: &[WishItem], unanswered: &HashSet<String>) -> Option<Notice> {
    let (hits, fired) = target_hits(items, &d.settings.price_targets, &d.fired_targets, &d.settings.hidden, unanswered);
    d.fired_targets = fired;
    target_notice(&hits)
}

/// Keep targets from $0.01 to $10,000 (rounded to cents) on "store:id" keys, at most 500.
fn normalize_targets(targets: HashMap<String, f64>) -> HashMap<String, f64> {
    let mut ok: Vec<(String, f64)> = targets.into_iter()
        .map(|(k, v)| (k, (v * 100.0).round() / 100.0))
        .filter(|(k, v)| v.is_finite() && *v >= 0.01 && *v <= 10_000.0 && k.len() <= 200 && k.contains(':'))
        .collect();
    ok.sort_by(|a, b| a.0.cmp(&b.0)); // ponytail: the cap drops by key order, not age; nobody sets 500 targets
    ok.truncate(500);
    ok.into_iter().collect()
}

fn fresh_big_deals<'a>(items: &'a [Deal], seen: &HashSet<String>, hidden: &[String], min_cut: u32) -> Vec<&'a Deal> {
    items.iter().filter(|x| x.cut >= min_cut && !seen.contains(&x.id) && !is_hidden(hidden, &x.title)).collect()
}

fn notify_big_deals(app: &AppHandle, st: &AppState, deals: &[Deal], deals_ok: bool, proton: &Proton) {
    let (fresh, min_cut): (Vec<&Deal>, u32) = st.read(|d| (fresh_big_deals(deals, &d.seen_deal_ids, &d.settings.hidden, d.settings.big_deal_min_cut), d.settings.big_deal_min_cut));
    if let [d] = fresh[..] {
        notify(app, &format!("🔥 {}% off: {}", d.cut, d.title), &format!("{} — ${:.2}{}", d.shop, d.price, proton_suffix(&d.app_id, &d.title, proton)));
    } else if !fresh.is_empty() {
        let names: Vec<&str> = fresh.iter().take(4).map(|d| d.title.as_str()).collect();
        notify(app, &format!("{} deals at {}%+ off", fresh.len(), min_cut), &(names.join(", ") + if fresh.len() > 4 { "…" } else { "" }));
    }
    // Hysteresis stays 15 points below the selected notification threshold.
    st.edit(|s| {
        remember_big_deals(&mut s.seen_deal_ids, deals, min_cut);
        // Only when the fetch worked: on a failure the list is the last good one (empty on a
        // fresh start), which must not drop the history.
        if deals_ok { prune_deal_ids(&mut s.seen_deal_ids, deals); }
    });
}

/// Every deal at the cut is recorded, hidden ones too, so unhiding one does not announce it as new.
fn remember_big_deals(seen: &mut HashSet<String>, deals: &[Deal], min_cut: u32) {
    // CheapShark can list the same dealID twice with different cuts: keep the deeper one,
    // or the shallower copy would drop the id and the next poll would notify again.
    let mut best: HashMap<&str, u32> = HashMap::new();
    for d in deals { best.entry(d.id.as_str()).and_modify(|c| *c = (*c).max(d.cut)).or_insert(d.cut); }
    for (id, cut) in &best {
        if *cut >= min_cut { seen.insert((*id).to_string()); }
        else if *cut < min_cut.saturating_sub(15) { seen.remove(*id); }
    }
}

/// Bound the seen-sale history to the currently listed rows (a removed/bought wishlist game's
/// sale key goes, so a relisted sale can notify again). Keys of stores that failed this poll are
/// kept: their restored rows are listed, but on a fresh start there are none, and their history
/// must survive the poll. Keys of stores that listed no rows at all are kept too: an empty OK
/// answer (a private Steam wishlist, private game details, a flaky empty reply) is not an empty
/// wishlist, and dropping the keys would re-notify unchanged sales once the rows come back.
fn prune_sale_keys(seen: &mut HashSet<String>, listed: &[WishItem], errors: &HashMap<String, String>) {
    let live: HashSet<String> = listed.iter().map(sale_key).collect();
    seen.retain(|k| live.contains(k)
        || errors.keys().any(|s| k.starts_with(&format!("{s}:")))
        || !listed.iter().any(|w| k.starts_with(&format!("{}:", w.store))));
}

/// Bound the seen-deal history to the current top list (called only when the deals fetch
/// worked): a deal that left the top 60 while still discounted is forgotten, so it can notify
/// again if it comes back. An empty OK answer is not an empty top list: pruning to it would
/// forget every seen deal, and the next real list would notify them all again.
fn prune_deal_ids(seen: &mut HashSet<String>, deals: &[Deal]) {
    if deals.is_empty() { return; }
    let live: HashSet<&str> = deals.iter().map(|d| d.id.as_str()).collect();
    seen.retain(|id| live.contains(id.as_str()));
}

// ─── Commands ─────────────────────────────────────────────────────────────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Acct { name: String, avatar: Option<String>, profile_url: Option<String> }

#[derive(Serialize)]
struct Accounts { steam: Option<Acct>, gog: Option<Acct>, epic: Option<Acct> }

fn accounts(st: &AppState) -> Accounts {
    st.read(|d| Accounts {
        steam: d.steam_profile.as_ref().map(|p| Acct { name: p.name.clone(), avatar: p.avatar.clone(),
            profile_url: Some(format!("https://steamcommunity.com/profiles/{}", p.steam_id)) }),
        gog: d.gog.as_ref().map(|t| Acct { name: t.name.clone(), avatar: t.avatar.clone(),
            // One escaped path segment: `join` would follow a name like "//evil.example" off GOG.
            profile_url: url::Url::parse("https://www.gog.com/u").ok().map(|mut u| { u.path_segments_mut().map(|mut p| { p.push(&t.name); }).ok(); u.into() }) }),
        // Epic has no public profile page; its account page is the closest thing.
        epic: d.epic.as_ref().map(|t| Acct { name: t.name.clone(), avatar: t.avatar.clone(),
            profile_url: Some("https://www.epicgames.com/account/personal".into()) }),
    })
}

#[tauri::command]
fn get_settings(st: State<AppState>) -> Settings { st.read(|d| d.settings.clone()) }

#[tauri::command]
fn save_settings(app: AppHandle, st: State<AppState>, settings: Settings) -> Result<(), String> {
    let result = apply_settings(&st, settings);
    // hiding a game changes the tray counts now, not at the next poll
    refresh_tray(&app);
    result
}

fn apply_settings(st: &AppState, mut settings: Settings) -> Result<(), String> {
    settings.hidden = normalize_hidden(settings.hidden);
    settings.price_targets = normalize_targets(settings.price_targets);
    snap_cuts(&mut settings);
    // A new interval, or loot just switched on (fetch it now rather than at the next poll)
    let mut db = st.db.lock().unwrap();
    let changed = db.settings.check_interval != settings.check_interval || (settings.show_loot && !db.settings.show_loot);
    let onboarded = db.settings.onboarded;
    // A background save queued before Finish must not undo a successful completion.
    settings.onboarded |= onboarded;
    db.settings = settings;
    st.save(&db);
    if changed { st.wake.notify_one(); }
    // Keep choices active in memory, but a failed Finish must not mark the guide complete
    // on a later background save. Read the result before another writer can replace it.
    if let Some(why) = st.save_error.lock().unwrap().clone() {
        db.settings.onboarded = onboarded;
        return Err(why);
    }
    Ok(())
}

#[tauri::command]
async fn fetch_data(app: AppHandle) -> Snapshot {
    let st = app.state::<AppState>();
    // Serve the stored snapshot only when it is from the current account generation (loadData
    // right after a sign-in must not get the previous account's snapshot, nor one with the
    // signed-in store's rows already cleared); otherwise poll. The generation is read under
    // the snapshot lock: a sign-in bumps it before clearing the rows, so the tag check cannot
    // pass on a cleared snapshot.
    let current = {
        let stored = st.snapshot.lock().unwrap();
        let generation = st.account_generation.load(Ordering::SeqCst);
        stored.as_ref().filter(|(sgen, _)| snapshot_is_current(Some(*sgen), generation)).map(|(_, s)| s.clone())
    };
    if let Some(s) = current { return s; }
    poll(&app).await
}

#[tauri::command]
async fn check_now(app: AppHandle) -> Snapshot { poll(&app).await }

#[tauri::command]
fn get_accounts(st: State<AppState>) -> Accounts { accounts(&st) }

/// A new Steam account starts with a clean slate of Steam sales; GOG and Epic keep theirs.
fn steam_signed_in(d: &mut Db, id: String, name: String, avatar: Option<String>) {
    d.steam_id = Some(id.clone());
    d.steam_profile = Some(SteamProfile { steam_id: id, name, avatar });
    forget_sales(&mut d.seen_sale_ids, "steam");
}

fn forget_sales(seen: &mut HashSet<String>, store: &str) { seen.retain(|k| !k.starts_with(&format!("{store}:"))); }

/// After a sign-in/sign-out, keep the last good snapshot (free games, deals, sales, the other
/// stores' wishlists) — only the changed store's wishlist rows go. A failed poll right after the
/// change then still has last-good data to fall back to, and price targets keep their fired
/// state instead of re-arming on an empty previous snapshot. A fresh poll fills the new rows.
/// The account-generation bump and the row removal happen in ONE step under the snapshot lock
/// (lock order: snapshot → db; no code path takes them in the opposite order), so a poll that
/// reads the new generation can never clone a previous snapshot that still holds the old
/// account's rows for that store.
fn account_changed_snapshot(st: &AppState, store: &str, edit: impl FnOnce(&mut Db)) {
    let mut snap = st.snapshot.lock().unwrap();
    st.edit(|d| { edit(d); st.account_generation.fetch_add(1, Ordering::SeqCst); });
    if let Some((_, s)) = snap.as_mut() {
        s.wishlist.retain(|w| w.store != store);
        s.wishlist_private = false;
    }
}

#[tauri::command]
async fn steam_login(app: AppHandle) -> Result<Accounts, String> {
    let st = app.state::<AppState>();
    let id = stores::steam_login(&app).await?;
    let (name, avatar) = steam_profile(&id).await;
    account_changed_snapshot(&st, "steam", |d| steam_signed_in(d, id, name, avatar));
    let a = app.clone();
    tauri::async_runtime::spawn(async move { poll(&a).await; });
    Ok(accounts(&st))
}

#[tauri::command]
async fn gog_login(app: AppHandle) -> Result<Accounts, String> {
    let st = app.state::<AppState>();
    let t = stores::gog_login(&app).await?;
    account_changed_snapshot(&st, "gog", |d| d.gog = Some(t));
    let a = app.clone();
    tauri::async_runtime::spawn(async move { poll(&a).await; });
    Ok(accounts(&st))
}

#[tauri::command]
async fn epic_login(app: AppHandle) -> Result<Accounts, String> {
    let st = app.state::<AppState>();
    let t = stores::epic_login(&app).await?;
    account_changed_snapshot(&st, "epic", |d| d.epic = Some(t));
    let a = app.clone();
    tauri::async_runtime::spawn(async move { poll(&a).await; });
    Ok(accounts(&st))
}

/// Sign out of one store; an unknown store name is ignored.
fn signed_out(d: &mut Db, store: &str) {
    match store {
        "steam" => { d.steam_id = None; d.steam_profile = None; }
        "gog" => d.gog = None,
        "epic" => d.epic = None,
        _ => return,
    }
    forget_sales(&mut d.seen_sale_ids, store);
}

#[tauri::command]
fn logout(app: AppHandle, st: State<AppState>, store: String) -> Accounts {
    account_changed_snapshot(&st, &store, |d| signed_out(d, &store));
    // the store's sale count leaves the tray now, not at the next poll
    refresh_tray(&app);
    accounts(&st)
}

/// Inside the Flatpak a deep link (any non-web scheme, e.g. `com.epicgames.launcher://…`) must be
/// opened by the HOST's `xdg-open`: the sandbox's own `xdg-open`/`gio` cannot resolve the scheme's
/// handler (the sandbox's mime caches know nothing about the host's launchers), so the link only
/// reaches the launcher through the OpenURI portal — which may show a chooser or fail silently.
/// `flatpak-spawn --host` needs the `org.freedesktop.Flatpak` talk permission the manifest already
/// grants for launcher detection (`has_scheme`). `None` = open through the opener plugin as before
/// (plain web links, or not a Flatpak).
/// The `timeout` bounds the wait (`open_raw` runs on a runtime worker, and a launcher can keep the
/// host's xdg-open alive for its whole lifetime): exit 124 means the hand-off is still in progress,
/// not that it failed.
#[cfg(any(target_os = "linux", test))]
fn host_deep_link_cmd(url: &str, in_flatpak: bool) -> Option<std::process::Command> {
    if !in_flatpak { return None; }
    let scheme = url.split_once(':')?.0;
    if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") { return None; }
    let mut cmd = std::process::Command::new("timeout");
    cmd.args(["-k", "1", "5", "flatpak-spawn", "--host", "xdg-open", url]);
    Some(cmd)
}

fn open_raw(app: &AppHandle, url: &str) -> bool {
    // A deep link in the Flatpak goes to the host's xdg-open, and its exit status is checked: a
    // failed hand-off is logged and reported as a failure so the caller can fall back to the
    // browser instead of silently doing nothing. A timeout (124) still means the launcher got the
    // link and is starting, so it counts as opened.
    #[cfg(target_os = "linux")]
    if let Some(mut cmd) = host_deep_link_cmd(url, crate::update::in_flatpak()) {
        // `status()` with null stdio, not `output()`: a launcher started by xdg-open inherits the
        // forwarded pipes and would hold them open (blocking us) long after `timeout` exits.
        use std::process::Stdio;
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        return match cmd.status() {
            Ok(s) if s.success() || s.code() == Some(124) => true,
            Ok(s) => { eprintln!("[open] host xdg-open failed for {url}: {s}"); false }
            Err(e) => { eprintln!("[open] could not run the host xdg-open for {url}: {e}"); false }
        };
    }
    app.opener().open_url(url, None::<&str>).is_ok()
}

/// Only plain `https` links to a real hostname: no other schemes (file:, javascript:, custom),
/// no embedded credentials (`https://steampowered.com@evil.example`), no IP literals or localhost.
fn safe_https(raw: &str) -> Option<url::Url> {
    let u = url::Url::parse(raw).ok()?;
    // A trailing dot ("localhost.") is the same host, so look at the name without it.
    let host_ok = matches!(u.host(), Some(url::Host::Domain(d)) if {
        let d = d.trim_end_matches('.');
        d != "localhost" && !d.ends_with(".localhost") && d.contains('.')
    });
    (u.scheme() == "https" && host_ok && u.username().is_empty() && u.password().is_none()).then_some(u)
}

/// Opens in the user's default browser (never an in-app webview).
#[tauri::command]
fn open_url(app: AppHandle, url: String) -> bool {
    safe_https(&url).is_some_and(|u| open_raw(&app, u.as_str()))
}

#[tauri::command]
async fn launchers(app: AppHandle) -> HashMap<&'static str, launchers::StoreLaunchers> {
    let (gog, epic) = app.state::<AppState>().read(|d| (d.settings.launcher_gog.clone(), d.settings.launcher_epic.clone()));
    // This command is the session refresh of the scheme cache; each probe spawns a subprocess
    // (in the Flatpak via `flatpak-spawn --host`), so run off the main thread and the three
    // stores in parallel, waiting once instead of three times.
    launchers::refresh_schemes();
    tauri::async_runtime::spawn_blocking(move || {
        let (steam, epic_r, gog_r) = std::thread::scope(|s| {
            let a = s.spawn(|| launchers::resolve("steam", "auto"));
            let b = s.spawn(|| launchers::resolve("epic", &epic));
            let c = s.spawn(|| launchers::resolve("gog", &gog));
            (a.join().unwrap(), b.join().unwrap(), c.join().unwrap())
        });
        HashMap::from([("steam", steam), ("epic", epic_r), ("gog", gog_r)])
    }).await.unwrap_or_default()
}

/// Open a store page in the preferred installed launcher, falling back to the browser.
#[tauri::command]
async fn open_in_app(app: AppHandle, store: String, url: String, id: Option<String>) -> bool {
    let Some(parsed) = safe_https(&url) else { return false };
    let pref = app.state::<AppState>().read(|d| match store.as_str() {
        "gog" => d.settings.launcher_gog.clone(),
        "epic" => d.settings.launcher_epic.clone(),
        _ => "auto".into(),
    });
    // The scheme answers are cached per session, so a click no longer spawns a subprocess on
    // the UI thread; a cold cache still probes, but on a blocking thread.
    let store2 = store.clone();
    let chosen = tauri::async_runtime::spawn_blocking(move || launchers::resolve(&store2, &pref).chosen)
        .await.ok().flatten();
    let had_launcher = chosen.is_some();
    let link = chosen.and_then(|c| launchers::link(&store, c.key, &parsed, id.as_deref()));
    if had_launcher && link.is_none() {
        eprintln!("[open] {store} launcher is installed but {url} has no deep link, opening the browser");
    }
    link.is_some_and(|l| open_raw(&app, &l))
        || open_raw(&app, parsed.as_str())
}

#[tauri::command]
async fn open_deal_in_app(app: AppHandle, store: String, title: String, fallback_url: String) -> bool {
    let pref = app.state::<AppState>().read(|d| match store.as_str() {
        "gog" => d.settings.launcher_gog.clone(),
        "epic" => d.settings.launcher_epic.clone(),
        _ => "browser".into(),
    });
    let store2 = store.clone();
    let chosen = tauri::async_runtime::spawn_blocking(move || launchers::resolve(&store2, &pref).chosen)
        .await.ok().flatten();
    if let Some(chosen) = chosen {
        let target = match store.as_str() {
            // A failed lookup must not be silent: the deal then opens in the browser instead of
            // the launcher, and the log says why.
            "gog" => match sources::gog_product_for_title(&title).await {
                Ok(v) => v.map(|id| ("https://www.gog.com/".into(), Some(id))),
                Err(e) => { eprintln!("[open deal] GOG lookup for {title:?} failed, opening the browser link: {e}"); None }
            },
            "epic" => match stores::epic_product_for_title(&title).await {
                Ok(v) => v.map(|slug| (format!("https://store.epicgames.com/en-US/p/{slug}"), None)),
                Err(e) => { eprintln!("[open deal] Epic lookup for {title:?} failed, opening the browser link: {e}"); None }
            },
            _ => None,
        };
        if let Some((url, id)) = target {
            if let Some(parsed) = safe_https(&url) {
                if let Some(link) = launchers::link(&store, chosen.key, &parsed, id.as_deref()) {
                    if open_raw(&app, &link) { return true; }
                }
            }
        }
    }
    safe_https(&fallback_url).is_some_and(|u| open_raw(&app, u.as_str()))
}

#[tauri::command]
fn window_minimize(app: AppHandle) { if let Some(w) = app.get_webview_window("main") { let _ = w.minimize(); } }

#[tauri::command]
fn window_close(app: AppHandle) { if let Some(w) = app.get_webview_window("main") { let _ = w.close(); } }

#[tauri::command]
fn get_autostart() -> bool { autostart::get() }

#[tauri::command]
fn set_autostart(on: bool) -> Result<(), String> { autostart::set(on) }

/// `Ok(None)` means this platform is up to date. An error stays an error: the UI reads `None`
/// as "You're on the latest version", so a GitHub failure must not look like that.
fn offered_update(found: Result<Option<Update>, String>, in_flatpak: bool, from_repo: bool) -> Result<Option<Update>, String> {
    found.map(|up| up.map(|u| Update { can_install: u.bundle.is_some() && in_flatpak && !from_repo, via_repo: from_repo, ..u }))
}

async fn from_repo() -> bool { tauri::async_runtime::spawn_blocking(update::from_repo).await.unwrap_or(false) }

/// A newer release for this platform, if any (the UI asks at start and every 6 hours).
/// Errors reject the command so Settings → About can say GitHub couldn't be reached.
#[tauri::command]
async fn check_update() -> Result<Option<Update>, String> {
    let found = match latest_release().await {
        Ok(up) => Ok(up),
        Err(e) => { eprintln!("[update check] {e}"); Err(e) }
    };
    let repo = matches!(found, Ok(Some(_))) && from_repo().await;
    offered_update(found, update::in_flatpak(), repo)
}

static INSTALLING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Held while an update installs; a second `install_update` meanwhile is refused instead of running two installs.
struct Installing;
impl Installing {
    fn start() -> Result<Self, String> {
        if INSTALLING.swap(true, std::sync::atomic::Ordering::SeqCst) { Err("An update is already being installed".into()) } else { Ok(Installing) }
    }
}
impl Drop for Installing {
    fn drop(&mut self) { INSTALLING.store(false, std::sync::atomic::Ordering::SeqCst); }
}

/// Flatpak only: downloads the newest release's bundle, installs it and restarts into it.
#[tauri::command]
async fn install_update(app: AppHandle) -> Result<(), String> {
    let _busy = Installing::start()?;
    if from_repo().await { return Err("This copy updates through flatpak update or your software center".into()); }
    let url = latest_release().await?.and_then(|u| u.bundle).ok_or("There's no newer Flatpak release to install")?;
    let bundle = download(&url).await?;
    tauri::async_runtime::spawn_blocking(move || update::install(&bundle)).await.map_err(|e| e.to_string())??;
    app.exit(0);
    Ok(())
}

#[tauri::command]
async fn wishlist_game_deals(app_id: String, name: String) -> Result<Value, String> {
    let ids = [app_id.clone()];
    let (steam, cheapest) = tokio::join!(steam_items(&ids), cheapest_for_steam_app(&app_id));
    let steam_error = steam.as_ref().err().cloned();
    let steam = steam.ok().and_then(|m| m.get(&app_id).and_then(|x| x.price.clone())).map(|p| json!({
        "onSale": p.discount > 0, "discount": p.discount, "final": p.fin, "initial": p.initial, "formatted": p.formatted,
        "currency": p.currency,
    }));
    let cheapest_error = cheapest.as_ref().err().cloned();
    let cheapest = cheapest.ok().flatten();
    Ok(json!({
        "appId": app_id, "gameName": name, "steam": steam, "steamError": steam_error,
        "cheapest": cheapest, "cheapestError": cheapest_error, "checkedAt": now_ms()
    }))
}

// ─── Boot ─────────────────────────────────────────────────────────────────────

fn load_db(path: &std::path::Path) -> Result<Db, String> {
    let why = match std::fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Db::default()),
        Err(e) => return Err(format!("{} couldn't be read ({e}). Check access, then restart DealDrop.", path.display())),
        Ok(bytes) => match serde_json::from_slice::<Db>(&bytes) {
            Ok(mut db) => { snap_cuts(&mut db.settings); return Ok(db) }
            Err(e) => e.to_string(),
        },
    };
    // Keep the malformed file (sign-in tokens, settings) instead of overwriting it on the next save,
    // and never replace an earlier one: config.bad.json, config.bad2.json, …
    let bad = (1..).map(|n| path.with_extension(if n == 1 { "bad.json".into() } else { format!("bad{n}.json") }))
        .find(|p| !p.exists()).unwrap();
    std::fs::rename(path, &bad).map_err(|e| format!(
        "{} couldn't be parsed ({why}) or moved aside ({e}). Fix or remove it, then restart DealDrop.", path.display()
    ))?;
    eprintln!("config.json is unreadable ({why}); moved it to {}", bad.display());
    Ok(Db::default())
}

fn main_window(app: &tauri::App, label: impl Into<String>, url: WebviewUrl) -> WebviewWindowBuilder<'_, tauri::Wry, tauri::App> {
    let window = WebviewWindowBuilder::new(app, label, url)
        .title("DealDrop")
        .inner_size(980.0, 660.0)
        .min_inner_size(570.0, 420.0)
        .decorations(false)
        .transparent(true); // the page paints the background so the window corners can be rounded
    // On Windows an undecorated shadow adds native borders around our CSS corners.
    #[cfg(windows)]
    let window = window.shadow(false);
    window
}

fn main() {
    if std::env::args().any(|arg| arg == "--tui") {
        if let Err(error) = tui::run() {
            eprintln!("DealDrop TUI: {error}");
            std::process::exit(1);
        }
        return;
    }

    update::use_host_dirs();
    tauri::Builder::default()
        // A second launch shows the window, unless it is the login autostart (`--hidden`)
        .plugin(tauri_plugin_single_instance::init(|app, argv, _| {
            if !argv.iter().any(|a| a == autostart::HIDDEN) { show_main(app) }
        }))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let path = app.path().config_dir()?.join("dealdrop").join("config.json");
            let loaded = load_db(&path);
            let reset = loaded.is_ok() && !path.exists()
                && (path.with_extension("bad.json").exists() || path.with_extension("bad2.json").exists());
            app.manage(AppState::from_config(path, loaded));
            if reset {
                *app.state::<AppState>().config_reset.lock().unwrap() = Some(
                    "config.json was unreadable and moved aside. Settings and sign-ins were reset.".into(),
                );
            }
            std::thread::spawn(autostart::refresh); // off the startup path: reads the autostart file

            // The main webview may only ever show the bundled UI. Anything else (a stray link,
            // a redirect) is blocked; real links go through `open_url` to the default browser.
            main_window(app, "main", WebviewUrl::App("index.html".into()))
                .visible(!std::env::args().any(|a| a == autostart::HIDDEN)) // login autostart: tray only
                // `cargo tauri dev` serves the UI from http://127.0.0.1:1430; release builds never do.
                .on_navigation(|u| matches!(u.scheme(), "tauri" | "about") || u.host_str() == Some("tauri.localhost")
                    || (cfg!(debug_assertions) && u.scheme() == "http" && matches!(u.host_str(), Some("127.0.0.1" | "localhost"))))
                .build()?;

            let items = TrayItems {
                free: MenuItem::with_id(app, "free", "Free now", true, None::<&str>)?,
                wishlist: MenuItem::with_id(app, "wishlist", "Wishlist", true, None::<&str>)?,
            };
            let menu = Menu::with_items(app, &[
                &MenuItem::with_id(app, "open", "Open DealDrop", true, None::<&str>)?,
                &items.free,
                &items.wishlist,
                &MenuItem::with_id(app, "check", "Refresh all", true, None::<&str>)?,
                &PredefinedMenuItem::separator(app)?,
                &MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?,
            ])?;
            app.manage(items);
            let mut tray = TrayIconBuilder::with_id("main");
            // The tray host reads the icon file by the path the item reports (IconThemePath); in a
            // Flatpak that must be a host-visible one (see tray_icon_temp_dir).
            if let Some(dir) = tray_icon_temp_dir(update::in_flatpak(), |k| std::env::var_os(k)) {
                tray = tray.temp_dir_path(dir);
            }
            let tray_build = tray.icon(app.default_window_icon().cloned().ok_or("no icon")?)
                .tooltip("DealDrop")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, ev| match ev.id.as_ref() {
                    "open" => show_main(app),
                    // Page names the UI accepts from `navigate` (see `onNavigate` in app.js)
                    page @ ("free" | "wishlist") => { show_main(app); let _ = app.emit("navigate", page); }
                    "check" => { let a = app.clone(); tauri::async_runtime::spawn(async move { poll(&a).await; }); }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, ev| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                        let app = tray.app_handle();
                        match app.get_webview_window("main") {
                            Some(w) if w.is_visible().unwrap_or(false) => { let _ = w.hide(); }
                            _ => show_main(app),
                        }
                    }
                })
                .build(app);
            // A tray that cannot be created (e.g. its icon dir is not writable) must not stop
            // startup; a --hidden login start would be unreachable without it, so show the window.
            if let Err(e) = tray_build {
                eprintln!("[tray] {e}; starting without a tray icon");
                if std::env::args().any(|a| a == autostart::HIDDEN) { show_main(app.handle()); }
            }

            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    poll(&handle).await;
                    let st = handle.state::<AppState>();
                    let mins = st.read(|d| d.settings.check_interval).max(5);
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(mins.saturating_mul(60))) => {}
                        _ = st.wake.notified() => {}
                    }
                }
            });
            Ok(())
        })
        .on_window_event(|w, ev| {
            // Close button hides to tray; Quit lives in the tray menu
            if let (WindowEvent::CloseRequested { api, .. }, "main") = (ev, w.label()) {
                // Hide only when the tray can bring the window back; otherwise closing quits.
                if w.app_handle().tray_by_id("main").is_some() {
                    api.prevent_close();
                    let _ = w.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_settings, save_settings, fetch_data, check_now, get_accounts,
            steam_login, gog_login, epic_login, logout, open_url, open_in_app, open_deal_in_app, launchers,
            window_minimize, window_close, wishlist_game_deals, get_autostart, set_autostart, check_update, install_update,
        ])
        .build(tauri::generate_context!())
        .expect("error while running DealDrop")
        .run(|app, event| {
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = event { show_main(app); }
            #[cfg(not(target_os = "macos"))]
            let _ = (app, event);
        });
}

#[cfg(windows)]
#[test]
#[ignore = "needs a Windows desktop and WebView2"]
fn windows_smoke_main_window_has_no_native_frame() -> tauri::Result<()> {
    // Close both windows even on assertion failure. WebView2 can hold files
    // briefly while its browser processes shut down.
    struct TestApp { app: Option<tauri::App>, profile: PathBuf }
    impl Drop for TestApp {
        fn drop(&mut self) {
            if let Some(app) = self.app.as_mut() {
                for window in app.webview_windows().values() {
                    let _ = window.destroy();
                }
                // Give WebView2 a few turns to start shutting down. Never busy-loop.
                for _ in 0..10 {
                    #[allow(deprecated)]
                    app.run_iteration(|_, _| {});
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            // Browser processes can outlive the Tauri runtime and keep the profile locked.
            drop(self.app.take());
            wait_for_webview2_profile(&self.profile);
            for _ in 0..25 {
                match std::fs::remove_dir_all(&self.profile) {
                    Ok(()) => return,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
                    Err(_) => std::thread::sleep(Duration::from_millis(200)),
                }
            }
            if let Err(e) = std::fs::remove_dir_all(&self.profile) {
                let message = format!("Couldn't remove test profile {}: {e}", self.profile.display());
                if std::thread::panicking() { eprintln!("{message}"); } else { panic!("{message}"); }
            }
        }
    }
    fn wait_for_webview2_profile(profile: &std::path::Path) {
        let Some(marker) = profile.file_name().and_then(|n| n.to_str()) else { return };
        // Pass the folder name in the environment so this PowerShell process does not
        // match its own command line and wait out the whole 15 s.
        let script = "$marker = $env:DEALDROP_WEBVIEW_PROFILE; $deadline = (Get-Date).AddSeconds(15); do { $busy = @(Get-CimInstance Win32_Process | Where-Object { $_.ProcessId -ne $PID -and $_.CommandLine -and $_.CommandLine.Contains($marker) }).Count; if ($busy -eq 0) { exit 0 }; Start-Sleep -Milliseconds 250 } while ((Get-Date) -lt $deadline); exit 1";
        let _ = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .env("DEALDROP_WEBVIEW_PROFILE", marker)
            .status();
    }
    // No DealDrop setup, plugins, tray, accounts or store requests.
    let app = tauri::Builder::default().any_thread().build(tauri::generate_context!())?;
    let path = std::env::temp_dir().join(format!("dealdrop-webview-{}-{}", std::process::id(), now_ms()));
    std::fs::create_dir(&path)?;
    let test = TestApp { app: Some(app), profile: path };
    let hidden = |label| main_window(test.app.as_ref().expect("test app"), label, WebviewUrl::External("about:blank".parse().unwrap()))
        .visible(false).data_directory(test.profile.clone());
    let control = hidden("control").shadow(true).build()?;
    let main = hidden("main").build()?;
    for window in [&control, &main] {
        assert!(!window.is_visible()? && !window.is_decorated()?);
        eprintln!("{}: inner {:?}, outer {:?}", window.label(), window.inner_size()?, window.outer_size()?);
    }
    assert_ne!(control.inner_size()?, control.outer_size()?, "shadow control had no native insets");
    assert_eq!(main.inner_size()?, main.outer_size()?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{LiveSale, answered_rows, days_from_civil, ymd, calendar_sale_on, sale_theme_key, combine_sale, sale_soon_notice, sale_starting_tomorrow, SALES, clamp_cut, dedupe_free, failure, free_notice, fresh_big_deals, fresh_free, fresh_wishlist, is_hidden, keep_or_fail, carry_cheapest, carry_deal_lowest, normalize_hidden, normalize_targets, target_hits, target_notice, price_failure, prune_seen_free, prune_sale_keys, prune_deal_ids, CS_BLOCKED, normalize_title, priming_plan, remember_big_deals, remember_free, remember_wishlist, restore_by_prefix, safe_https, sale_key, snapshot_live_sale, store_label, tray_counts, tray_icon_temp_dir, tray_tooltip, with_count, wishlist_notice, load_db, proton_suffix, Acct, Db, Deal, Free, Price, Settings, SteamProfile, Tokens, Update, WishItem, accounts, offered_update, same_refresh, BIG_DEAL_CUTS, WISHLIST_CUTS};
    use std::collections::{HashMap, HashSet};
    use std::sync::atomic::Ordering;

    #[test]
    fn a_cached_time_in_the_future_is_neither_stale_nor_forgotten() {
        // the clock moved back: an entry stamped ahead of now keeps until time catches up
        let mut cache = HashMap::from([("x".to_string(), super::ProtonEntry { tier: Some("gold".into()), at: 10_000 })]);
        assert!(super::proton_stale(&cache, &["x".into()], 5_000, 10).is_empty());
        super::proton_apply(&mut cache, vec![], 5_000);
        assert!(cache.contains_key("x"));
        assert_eq!(super::proton_known_full(&cache, &["x".into()], 5_000), HashMap::from([("x".to_string(), Some("gold".to_string()))]));
    }

    #[test]
    fn notices_for_nothing_are_none() {
        let proton = super::Proton::default();
        assert!(free_notice(&[], false, &proton).is_none());
        assert!(free_notice(&[], true, &proton).is_none());
        assert!(wishlist_notice(&[], &proton).is_none());
        assert!(target_notice(&[]).is_none());
    }

    #[test]
    fn tray_icon_temp_dir_is_a_host_shared_path_only_in_a_flatpak() {
        use std::ffi::OsString;
        use std::path::PathBuf;
        let env = |k: &str| match k {
            "XDG_DATA_HOME" => Some(OsString::from("/home/u/.local/share")),
            "HOME" => Some(OsString::from("/home/u")),
            _ => None,
        };
        // in the Flatpak the icon goes under the xdg-data dir the manifest shares with the host at
        // the same path (tray-icon canonicalizes it, and $XDG_RUNTIME_DIR resolves to the
        // sandbox-only /run/flatpak there), never under /run/...
        assert_eq!(tray_icon_temp_dir(true, env), Some(PathBuf::from("/home/u/.local/share/com.dealdrop.desktop/tray-icon")));
        // outside a Flatpak tray-icon's default $XDG_RUNTIME_DIR/tray-icon is host-visible already
        assert_eq!(tray_icon_temp_dir(false, env), None);
        // no XDG_DATA_HOME: fall back to $HOME/.local/share; an empty one is ignored too
        let home_only = |k: &str| match k { "HOME" => Some(OsString::from("/home/u")), _ => None };
        assert_eq!(tray_icon_temp_dir(true, home_only), Some(PathBuf::from("/home/u/.local/share/com.dealdrop.desktop/tray-icon")));
        let empty_data = |k: &str| match k { "XDG_DATA_HOME" => Some(OsString::from("")), "HOME" => Some(OsString::from("/home/u")), _ => None };
        assert_eq!(tray_icon_temp_dir(true, empty_data), Some(PathBuf::from("/home/u/.local/share/com.dealdrop.desktop/tray-icon")));
        // no HOME at all either: no override, tray-icon picks its default
        assert_eq!(tray_icon_temp_dir(true, |_| None), None);
    }

    #[test]
    fn free_keys_drop_symbols_but_hidden_titles_keep_them() {
        // free_key dedupes on letters and digits only (™®© and punctuation dropped), and a
        // symbol-only title falls back to the spacing-normalised title
        let game = |title: &str| Free { title: title.into(), kind: "free".into(), ..Default::default() };
        assert_eq!(super::free_key(&game("Hades™")), "free:hades");
        assert_eq!(super::free_key(&game("Hades®")), "free:hades");
        assert_eq!(super::free_key(&game("★★★")), "free:★★★");
        // hiding matches case and spacing only: the symbols stay part of the name
        assert_eq!(normalize_title("Hades™"), "hades™");
        assert_eq!(normalize_title(""), "");
        assert!(is_hidden(&["Hades™".to_string()], "hades™"));
        assert!(!is_hidden(&["Hades™".to_string()], "hades"));
    }

    #[test]
    fn a_negative_price_never_hits_a_target() {
        let item = WishItem { store: "steam".into(), id: "a".into(), name: "A".into(),
            price_info: Some(Price { fin: -3.0, currency: Some("USD".into()), ..Default::default() }), ..Default::default() };
        let targets = HashMap::from([("steam:a".to_string(), 10.0)]);
        let (hits, fired) = target_hits(std::slice::from_ref(&item), &targets, &HashMap::new(), &[], &HashSet::new());
        assert!(hits.is_empty() && fired.is_empty());
    }

    #[test]
    fn a_second_update_install_is_refused_while_one_runs() {
        let first = super::Installing::start().unwrap();
        assert!(super::Installing::start().is_err());
        drop(first); // a failed or finished install frees it again
        assert!(super::Installing::start().is_ok());
    }

    #[test]
    fn a_failed_update_check_is_not_the_same_as_being_up_to_date() {
        let bundle = Some("https://github.com/SusieeTheLinuxUser/dealdrop/releases/download/v0.10.0/DealDrop_0.10.0_x86_64.flatpak".into());
        let up = Update {
            version: "0.10.0".into(),
            page: "https://github.com/SusieeTheLinuxUser/dealdrop/releases/tag/v0.10.0".into(),
            bundle: bundle.clone(),
            can_install: false,
            via_repo: false,
        };
        let flatpak = offered_update(Ok(Some(up.clone())), true, false).unwrap().unwrap();
        assert!(flatpak.can_install); // only the Flatpak installs the bundle itself
        assert_eq!(flatpak.bundle, bundle);
        assert!(!flatpak.via_repo);
        let repo = offered_update(Ok(Some(up.clone())), true, true).unwrap().unwrap();
        assert!(repo.via_repo && !repo.can_install); // a repo install is told about it, but gets no button
        let other = offered_update(Ok(Some(up)), false, false).unwrap().unwrap();
        assert!(!other.can_install); // Windows, macOS, and a non-Flatpak Linux build open the release page
        assert!(!offered_update(Ok(Some(Update { bundle: None, ..other })), true, false).unwrap().unwrap().can_install);
        assert_eq!(offered_update(Ok(None), true, false).unwrap(), None); // a real "nothing newer"
        // the About button reads a rejected command as "Couldn't reach GitHub", not as up to date
        assert_eq!(offered_update(Err("HTTP 503".into()), true, false), Err("HTTP 503".into()));
    }

    #[cfg(unix)]
    #[test]
    fn a_config_that_cant_be_moved_aside_stops_saving() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("dealdrop-stuck-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        std::fs::write(&path, "{ not json").unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let writable = std::fs::write(dir.join("probe"), "").is_ok(); // root ignores the mode: nothing to test
        if !writable {
            assert!(load_db(&path).is_err_and(|m| m.contains("restart DealDrop")));
            assert!(path.exists());
        }
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_read_error_is_not_evidence_of_corrupt_json() {
        let path = std::env::temp_dir().join(format!("dealdrop-read-{}", std::process::id())).join("config.json");
        // A directory gives a read error even as root, while its parent allows renaming.
        std::fs::create_dir_all(&path).unwrap();
        let st = super::AppState::from_config(path.clone(), load_db(&path));
        assert!(path.is_dir(), "leave the original in place on an I/O error");
        std::fs::remove_dir(&path).unwrap();
        std::fs::write(&path, "original").unwrap(); // access returns after startup
        st.edit(|db| db.primed = true);
        assert!(super::apply_settings(&st, Settings::default()).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "original");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn unreadable_config_is_kept_aside() {
        let dir = std::env::temp_dir().join(format!("dealdrop-load-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        std::fs::write(&path, "{ not json").unwrap();
        let db = load_db(&path).unwrap();
        assert!(db.steam_id.is_none() && !db.primed);
        assert!(!path.exists());
        assert_eq!(std::fs::read_to_string(dir.join("config.bad.json")).unwrap(), "{ not json");
        assert!(load_db(&path).unwrap().steam_id.is_none()); // missing file: defaults, nothing moved
        std::fs::write(&path, b"{\"steamId\":\"\xff\"}").unwrap(); // not UTF-8: also kept, next to the first
        load_db(&path).unwrap();
        assert!(!path.exists() && dir.join("config.bad2.json").exists());
        assert_eq!(std::fs::read_to_string(dir.join("config.bad.json")).unwrap(), "{ not json");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn failure_text_is_capped_without_splitting_characters() {
        // 4000 bytes of emoji: a byte-wise cap would cut a glyph in half (the cap counts chars)
        let msg = failure("Epic sales", &"🎮".repeat(1000));
        assert_eq!(msg.chars().count(), "Epic sales: ".len() + 400);
        assert!(msg.ends_with('🎮'));
        assert!(msg.is_char_boundary(msg.len()));
    }

    #[tokio::test]
    async fn a_nonempty_shared_store_list_is_reused_without_a_request() {
        // CodeRabbit on #45: only an EMPTY shared map (the store-list request failed while the
        // deals request succeeded) triggers a refetch for the wishlist price pass.
        let m = HashMap::from([("1".to_string(), "Steam".to_string())]);
        assert_eq!(super::stores_for_prices(m.clone()).await, m);
    }

    #[test]
    fn title_matches_are_keyed_by_the_original_title() {
        // Macroscope on #45: steam_matches' result is keyed by the original title (the UI's
        // steamIds and Proton::tier read it that way); the cache/lookup keys are normalized.
        // A caller looking the result up by norm_title(t) would lose "Hades™"'s match.
        let ids_by_key = HashMap::from([("hades".to_string(), Some("1145360".to_string()))]);
        let titles = vec!["Hades™".to_string(), "Hades".to_string()];
        let refs: Vec<&String> = titles.iter().collect();
        let m = super::title_match_map(&refs, &ids_by_key);
        assert_eq!(m, HashMap::from([("Hades™".to_string(), "1145360".to_string()), ("Hades".to_string(), "1145360".to_string())]));
        assert!(m.get(&super::norm_title("Hades™")).is_none() || super::norm_title("Hades™") == "Hades™");
    }

    #[test]
    fn lookup_budget_is_per_group_so_a_long_first_list_cannot_starve_the_second() {
        // CodeRabbit on #45: with one merged cap over fd++w, 41 stale free/deal titles would
        // consume the whole budget and a wishlist title (T41) would never be looked up. Each
        // group keeps its own cap, like the two sequential passes did.
        let week = super::PROTON_TTL_MS;
        let cache: HashMap<String, super::ProtonEntry> = HashMap::new();
        let fd: Vec<String> = (1..=41).map(|i| format!("T{i}")).collect();
        let w: Vec<String> = vec!["T41".into(), "W1".into()];
        let stale = super::proton_stale_groups(&cache, &[&fd, &w], week + 1, super::STEAM_MATCH_PER_POLL);
        assert_eq!(stale.len(), 20 + 2, "{stale:?}");
        assert_eq!(stale[..20], (1..=20).map(|i| format!("T{i}")).collect::<Vec<_>>());
        assert!(stale.contains(&"T41".to_string()) && stale.contains(&"W1".to_string()));
        // a key dispatched by the first group is not dispatched again for the second
        let both: Vec<String> = vec!["T1".into()];
        let stale = super::proton_stale_groups(&cache, &[&fd, &both], week + 1, super::STEAM_MATCH_PER_POLL);
        assert_eq!(stale.iter().filter(|k| *k == "T1").count(), 1);
    }

    #[test]
    fn proton_cache_refreshes_week_old_entries_under_a_per_poll_cap() {
        let week = super::PROTON_TTL_MS;
        let fresh = |at| super::ProtonEntry { tier: Some("gold".into()), at };
        let mut db = Db {
            proton: HashMap::from([("1".into(), fresh(0)), ("2".into(), fresh(1))]),
            ..Default::default()
        };
        // exactly a week old is still fresh; a tick past it is looked up again
        assert!(super::proton_stale(&db.proton, &["1".into()], week, super::PROTON_PER_POLL).is_empty());
        assert_eq!(super::proton_stale(&db.proton, &["1".into()], week + 1, super::PROTON_PER_POLL), ["1"]);
        // "no rating yet" entries go stale the same way, so pending games are re-asked later
        db.proton.insert("3".into(), super::ProtonEntry { tier: None, at: 0 });
        assert_eq!(super::proton_stale(&db.proton, &["1".into(), "2".into(), "3".into(), "4".into(), "2".into()], week + 1, super::PROTON_PER_POLL),
            ["1", "3", "4"]); // "1" is a tick past its week, "2" is not yet; duplicates collapse
        // at most PROTON_PER_POLL per poll, the first ones in list order
        let many: Vec<String> = (0..(super::PROTON_PER_POLL as u64 + 10)).map(|i| (1000 + i).to_string()).collect();
        let stale = super::proton_stale(&db.proton, &many, week + 1, super::PROTON_PER_POLL);
        assert_eq!(stale.len(), super::PROTON_PER_POLL);
        assert_eq!(stale[0], "1000");
        // the Steam title searches use a smaller cap
        assert_eq!(super::proton_stale(&db.steam_ids, &many, week + 1, super::STEAM_MATCH_PER_POLL).len(), super::STEAM_MATCH_PER_POLL);
    }

    #[test]
    fn proton_answers_are_cached_and_forgotten_after_a_month_unlisted() {
        let now = 60 * 86_400_000;
        let mut db = Db {
            proton: HashMap::from([
                // listed 30+ days ago: dropped; stale but not forgotten: kept on a failed lookup
                ("gone".into(), super::ProtonEntry { tier: Some("gold".into()), at: 5 }),
                ("retry".into(), super::ProtonEntry { tier: Some("bronze".into()), at: now - 10 * 86_400_000 }),
            ]),
            ..Default::default()
        };
        let got = vec![
            ("new".to_string(), Ok(Some("platinum".into()))),
            ("pending".to_string(), Ok(None)),          // asked, no settled rating: cached so it isn't re-asked all week
            ("retry".to_string(), Err("HTTP 503".into())), // a failed lookup keeps the old entry
        ];
        super::proton_apply(&mut db.proton, got, now);
        assert!(!db.proton.contains_key("gone"));
        let retry = db.proton.get("retry").unwrap();
        assert_eq!(retry.tier.as_deref(), Some("bronze"));
        assert_eq!(retry.at, now - 10 * 86_400_000); // still stale: retried on the next poll
        assert_eq!(db.proton.get("pending").unwrap().tier, None);
        assert_eq!(db.proton.get("new").unwrap().at, now);
        // what the snapshot gets: tiers that exist, nothing for unknown ids or "no rating yet"
        // the full map keeps the confident "no rating" (pending); the tier view drops it
        let known = super::proton_known_full(&db.proton, &["new".into(), "pending".into(), "retry".into(), "gone".into()], now);
        assert_eq!(known, HashMap::from([
            ("new".to_string(), Some("platinum".to_string())),
            ("pending".to_string(), None),
            ("retry".to_string(), Some("bronze".to_string())),
        ]));
        let tiers = known.into_iter().filter_map(|(k, v)| v.map(|v| (k, v))).collect::<HashMap<_, _>>();
        assert_eq!(tiers, HashMap::from([("new".to_string(), "platinum".to_string()), ("retry".to_string(), "bronze".to_string())]));
    }

    #[test]
    fn an_expired_cached_negative_is_not_projected_as_a_confident_answer() {
        // A cached "no such game" is confident only while fresh (≤ PROTON_TTL_MS). Once stale it is
        // retried; if that refresh FAILS the old entry survives — but it must not be projected as
        // an answer anymore, or its item would count as answered and a fired price target on it
        // could re-arm (and re-notify) on a later successful lookup.
        let now = 60 * 86_400_000;
        let week = super::PROTON_TTL_MS;
        let cache = HashMap::from([
            ("fresh-neg".to_string(), super::ProtonEntry { tier: None, at: now - week + 1 }),
            ("stale-neg".to_string(), super::ProtonEntry { tier: None, at: now - week - 1 }), // survived a failed refresh
            ("stale-pos".to_string(), super::ProtonEntry { tier: Some("36".into()), at: now - week - 1 }),
        ]);
        let known = super::proton_known_full(&cache, &["fresh-neg".into(), "stale-neg".into(), "stale-pos".into()], now);
        assert_eq!(known, HashMap::from([
            ("fresh-neg".to_string(), None),                    // fresh negative: still confident
            ("stale-pos".to_string(), Some("36".to_string())),   // positive answers always project
        ]));
        assert!(!known.contains_key("stale-neg"), "an expired negative must stay unanswered");
    }

    /// The cuts Settings offers (JS `cuts:` arrays) must be exactly what `snap_cuts` clamps to,
    /// or a saved choice would silently change to a nearby Rust value.
    #[test]
    fn notification_cut_choices_match_the_rust_clamps() {
        let js = include_str!("../../renderer/app.js");
        let cuts = |threshold: &str| -> Vec<u32> {
            let at = js.find(&format!("threshold: '{threshold}'")).unwrap_or_else(|| panic!("{threshold} not in app.js"));
            let line_end = js[at..].find('\n').unwrap() + at;
            let line = &js[at..line_end];
            let list = line.split("cuts: [").nth(1).and_then(|r| r.split(']').next()).unwrap_or_else(|| panic!("no cuts list next to {threshold}"));
            list.split(',').map(|n| n.trim().parse().unwrap_or_else(|_| panic!("non-numeric cut {n:?}"))).collect()
        };
        assert_eq!(cuts("wishlistMinCut"), WISHLIST_CUTS.to_vec());
        assert_eq!(cuts("bigDealMinCut"), BIG_DEAL_CUTS.to_vec());
    }

    #[test]
    fn sale_calendar_matches_the_ui() {
        let js = include_str!("../../renderer/app.js");
        let block = &js[js.find("const SALES = [").unwrap()..];
        let block = &block[..block.find("\n]").unwrap()];
        for s in SALES {
            let row = format!("{{ name: '{}', start: '{}', end: '{}'", s.name, s.start, s.end);
            let line = block.lines().find(|l| l.contains(&row)).unwrap_or_else(|| panic!("{row} missing from app.js SALES"));
            assert_eq!(line.contains("est: true"), s.est, "{row}: est differs");
        }
        assert_eq!(block.matches("{ name:").count(), SALES.len(), "app.js SALES has rows the Rust table lacks");
    }

    #[test]
    fn sale_heads_up_only_the_day_before() {
        let on = |ymd| sale_starting_tomorrow(days_from_civil(ymd));
        assert_eq!(on((2026, 12, 16)).map(|s| s.start), Some("2026-12-17"));
        assert!(on((2026, 12, 17)).is_none()); // already started
        assert!(on((2026, 12, 15)).is_none());
        assert!(on((2026, 10, 18)).is_none());
        assert_eq!(on((2026, 9, 30)).map(|s| s.name), Some("Autumn Sale")); // month boundary
        assert_eq!(days_from_civil((2026, 12, 31)) + 1, days_from_civil((2027, 1, 1))); // year boundary
        let winter = on((2026, 12, 16)).unwrap();
        assert_eq!(sale_soon_notice(winter), ("Steam Winter Sale starts tomorrow".into(), "Dec 17 – Jan 4. Time to check your wishlist.".into()));
        let estimate = super::Sale {
            name: "Autumn Sale",
            start: "2027-10-07",
            end: "2027-10-14",
            est: true,
        };
        let (title, body) = sale_soon_notice(&estimate);
        assert_eq!(title, "Steam Autumn Sale may start tomorrow");
        assert!(body.starts_with("Expected to start tomorrow (Oct 7 – Oct 14"));
    }

    #[test]
    fn calendar_sale_window_opens_and_closes_at_10_pacific_and_skips_estimates() {
        // Steam's major sales open and close at 10:00 Pacific, not at UTC midnight.
        let ms = |day: &str, hour_utc: u64| days_from_civil(ymd(day)) as u64 * 86_400_000 + hour_utc * 3_600_000;
        let at = |day: &str, h: u64| calendar_sale_on(ms(day, h)).map(|s| s.name);
        // Winter Sale 2026 (2026-12-17 … 2027-01-04): 10:00 Pacific is 18:00 UTC in winter
        assert_eq!(at("2026-12-16", 23), None);
        assert_eq!(at("2026-12-17", 17), None); // still closed
        assert_eq!(at("2026-12-17", 18), Some("Winter Sale")); // open
        assert_eq!(at("2026-12-20", 12), Some("Winter Sale")); // mid-sale
        assert_eq!(at("2027-01-04", 17), Some("Winter Sale")); // the last hour
        assert_eq!(at("2027-01-04", 18), None); // closed
        assert_eq!(at("2027-01-05", 12), None);
        // Summer Sale 2026: 17:00 UTC in daylight saving time
        assert_eq!(at("2026-06-25", 16), None);
        assert_eq!(at("2026-06-25", 17), Some("Summer Sale"));
        assert_eq!(at("2026-07-09", 16), Some("Summer Sale"));
        assert_eq!(at("2026-07-09", 17), None);
        // the estimated 2027 Autumn Sale never counts as live
        assert_eq!(at("2027-10-07", 18), None);
        assert_eq!(at("2027-10-14", 12), None);
    }

    #[test]
    fn a_calendar_sale_ends_together_with_steams_own_discounts() {
        // The specials of Steam's real featuredcategories reply on 23 Dec 2026, mid Winter Sale. The reply
        // names no sale, so the calendar has to: until the second the discounts themselves run out.
        let reply = serde_json::from_str(r#"{"specials":{"id":"cat_specials","name":"Specials","items":[
            {"id":1086940,"discount_percent":35,"discount_expiration":1799085600},{"id":1245620,"discount_percent":35,"discount_expiration":1799085600},
            {"id":2406770,"discount_percent":25,"discount_expiration":1799085600},{"id":1091500,"discount_percent":70,"discount_expiration":1799085600},
            {"id":1174180,"discount_percent":75,"discount_expiration":1799085600},{"id":3764200,"discount_percent":43,"discount_expiration":1799085600},
            {"id":1799840,"discount_percent":20,"discount_expiration":1799085600},{"id":3156770,"discount_percent":30,"discount_expiration":1799085600},
            {"id":5335510,"discount_percent":20,"discount_expiration":1799085600},{"id":1203620,"discount_percent":20,"discount_expiration":1799085600}
        ]}}"#).unwrap();
        let sale = |now_ms| combine_sale(super::sale_from_featured(&reply), now_ms).1.map(|l| l.key);
        assert_eq!(sale(1_799_085_600_000 - 1).as_deref(), Some("winter"));
        assert_eq!(sale(1_799_085_600_000), None);
        // the same field in the archived reply of 30 June 2024: the Summer Sale ended at 17:00 UTC
        assert_eq!(super::sale_moment_ms("2024-07-11"), 1_720_717_200_000);
    }

    #[test]
    fn sale_theme_key_matches_the_ui_salekey_list() {
        assert_eq!(sale_theme_key("Winter Sale"), "winter");
        assert_eq!(sale_theme_key("Steam Autumn Sale 2026"), "autumn");
        assert_eq!(sale_theme_key("Lunar New Year Sale"), "lunar");
        assert_eq!(sale_theme_key("Halloween Sale"), "halloween");
        assert_eq!(sale_theme_key("Summer Sale"), "summer");
        assert_eq!(sale_theme_key("Spring Sale"), "spring");
        assert_eq!(sale_theme_key("Steam Sale"), "steam-sale"); // no keyword: the generic key
    }

    #[test]
    fn combine_sale_keeps_a_calendar_sale_on_without_an_api_spotlight() {
        // Mid Winter Sale 2026: featuredcategories carries no cat_spotlight anymore, so the API alone
        // answers (false, None) — the calendar must still report the sale as on, with the theme key
        // the UI maps to the winter theme.
        let mid_sale = days_from_civil(ymd("2026-12-20")) as u64 * 86_400_000 + 12 * 3_600_000;
        let (on, live) = combine_sale((false, None), mid_sale);
        assert!(on);
        let live = live.unwrap();
        assert_eq!(live.key, "winter");
        assert_eq!(live.name, "Winter Sale");
        assert_eq!(live.url, None);
        // the API's themed banner still wins when present (it carries the sale page URL)
        let banner = (true, Some(LiveSale { key: "winter".into(), name: "Steam Winter Sale".into(), url: Some("https://store.steampowered.com/sale/winter2026".into()) }));
        let (on, live) = combine_sale(banner, mid_sale);
        assert!(on);
        assert_eq!(live.unwrap().url.as_deref(), Some("https://store.steampowered.com/sale/winter2026"));
        // outside any calendar window the API answer stands alone
        let off = days_from_civil(ymd("2026-08-15")) as u64 * 86_400_000 + 12 * 3_600_000;
        let (on, live) = combine_sale((false, None), off);
        assert!(!on && live.is_none());
        assert!(combine_sale((true, None), off).0);
        // UTC midnight on a calendar start day is NOT the sale opening (10:00 Pacific is)
        let start_eve = days_from_civil(ymd("2026-12-17")) as u64 * 86_400_000 + 1_000;
        assert!(!combine_sale((false, None), start_eve).0);
    }

    #[test]
    fn tray_text_counts_unhidden_free_games_and_wishlist_sales() {
        assert_eq!(tray_tooltip(0, 0), "DealDrop");
        assert_eq!(tray_tooltip(3, 5), "DealDrop: 3 free games · 5 wishlist games on sale");
        assert_eq!(tray_tooltip(1, 0), "DealDrop: 1 free game");
        assert_eq!(tray_tooltip(0, 1), "DealDrop: 1 wishlist game on sale");
        assert_eq!(with_count("Free now", 3), "Free now (3)");
        assert_eq!(with_count("Wishlist", 0), "Wishlist");
        let wish = |discount| WishItem { price_info: Some(Price { discount, ..Default::default() }), ..Default::default() };
        let snap = super::Snapshot {
            free_games: vec![Free::default(), Free::default(), Free { title: "Hades  II".into(), ..Default::default() }],
            free_weekends: vec![Free::default(), Free { title: "hades ii".into(), ..Default::default() }],
            wishlist: vec![wish(20), wish(19), WishItem::default(), WishItem { name: "Hades II".into(), ..wish(75) }],
            ..Default::default()
        };
        assert_eq!(tray_counts(&snap, &[]), (5, 2));
        // hidden free games drop out; the Wishlist page still lists hidden games, so they still count there
        assert_eq!(tray_counts(&snap, &["Hades II".into()]), (3, 2));
    }

    #[test]
    fn hidden_settings_default_empty_and_serialize_camel_case() {
        let settings: Settings = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(settings.hidden.is_empty());
        assert!(serde_json::to_value(settings).unwrap().get("hidden").is_some());
    }

    #[test]
    fn account_json_is_camel_case() {
        let v = serde_json::to_value(Acct { name: "n".into(), avatar: None, profile_url: Some("https://x.y".into()) }).unwrap();
        assert_eq!(v["profileUrl"], "https://x.y"); // the UI reads profileUrl
    }

    #[test]
    fn store_names_for_notifications() {
        assert_eq!(store_label("steam"), "Steam");
        assert_eq!(store_label("epic"), "Epic Games");
        assert_eq!(store_label("gog"), "GOG");
        assert_eq!(store_label("other"), "another store");
        assert_eq!(store_label("itch"), "itch");
    }

    #[test]
    fn loot_that_steam_lists_as_free_dlc_is_shown_once() {
        let free = vec![game("steam-ftk-1", "Squad Weapon Skins - Recon Team Pack (DLC)", "steam", "free"), game("epic-2", "Alan Wake", "epic", "free")];
        let loot = vec![game("gp-loot-1", "Squad Weapon Skins - Recon Team Pack", "steam", "loot"), game("gp-loot-2", "Alan Wake: Skin Pack", "epic", "loot"),
            game("gp-loot-3", "★★★", "steam", "loot")];
        let kept: Vec<_> = super::drop_listed_loot(loot, &free).into_iter().map(|g| g.id).collect();
        assert_eq!(kept, ["gp-loot-2", "gp-loot-3"]); // a different item of the same game, and a symbol-only title, stay
    }

    #[test]
    fn dedupe_ignores_case_and_punctuation_but_not_kind() {
        let free = |id: &str, title: &str, kind: &str| Free { id: id.into(), title: title.into(), kind: kind.into(), ..Default::default() };
        let out = dedupe_free(vec![
            free("epic-1", "Foo!", "free"), free("gp-2", "foo", "free"), free("steam-fw-3", "Foo", "weekend"),
        ]);
        assert_eq!(out.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["epic-1", "steam-fw-3"]);
    }

    #[test]
    fn failure_text_is_capped() {
        let msg = failure("Epic sales", &"x".repeat(1000));
        assert_eq!(msg.chars().count(), "Epic sales: ".len() + 400);
    }

    #[test]
    fn cheapshark_cooldown_is_reported_once() {
        let cd = |m| format!("{CS_BLOCKED}; trying again in {m} min (14:01 UTC)");
        assert_eq!(price_failure(&cd(14), Some(&cd(15))), None);
        assert_eq!(price_failure(&cd(14), None).unwrap(), format!("Wishlist prices: {}", cd(14)));
        assert!(price_failure(&cd(14), Some("HTTP 500")).is_some());
        assert!(price_failure("HTTP 500", Some(&cd(14))).is_some());
    }

    #[test]
    fn only_plain_https_hostnames() {
        assert!(safe_https("https://store.steampowered.com/app/60").is_some());
        for bad in ["http://store.steampowered.com", "file:///etc/passwd", "javascript:alert(1)", "steam://run/1",
                    "https://store.steampowered.com@evil.example/", "https://127.0.0.1/", "https://localhost/", "https://[::1]/", "https://intranet/"] {
            assert!(safe_https(bad).is_none(), "{bad} should be rejected");
        }
    }

    #[test]
    fn safe_https_allows_a_real_hostname_only() {
        // A port, a query or a fragment don't make a URL unsafe
        assert!(safe_https("https://store.steampowered.com:443/app/60?x=1#y").is_some());
        assert!(safe_https("HTTPS://store.steampowered.com/app/60").is_some()); // the scheme is case-insensitive
        assert!(safe_https("https://xn--r8jz45g.jp/").is_some()); // an IDN host becomes punycode
        for bad in ["https://user@example.com/", "https://user:pass@example.com/", "https://192.168.0.1/",
                    "https://[2001:db8::1]/", "https://exa mple.com/", "not a url", ""] {
            assert!(safe_https(bad).is_none(), "{bad} should be rejected");
        }
    }

    #[test]
    fn safe_https_rejects_localhost_with_a_trailing_dot() {
        for bad in ["https://localhost./", "https://app.localhost/", "https://app.localhost./"] {
            assert!(safe_https(bad).is_none(), "{bad} should be rejected");
        }
        assert!(safe_https("https://store.steampowered.com./app/60").is_some());
    }

    #[test]
    fn safe_https_rejects_disguised_ip_and_local_hosts() {
        // The URL parser turns these into IP literals or "localhost" before the host check sees them
        for bad in ["https://2130706433/", "https://0x7f.1/", "https://0177.0.0.1/", "https://127.1/", "https://[::ffff:127.0.0.1]/",
                    "https://local%68ost/", "https:\\\\localhost\\x", "https://LOCALHOST/"] {
            assert!(safe_https(bad).is_none(), "{bad} should be rejected");
        }
    }

    #[test]
    fn flatpak_deep_links_go_to_the_host_xdg_open_not_the_sandbox() {
        // In the Flatpak a custom-scheme link must be handed to the HOST's xdg-open, which resolves
        // the launcher's desktop entry; the sandbox's own xdg-open/gio cannot (and the portal is
        // unreliable), so the opener plugin is only used for plain web links. The wait is bounded
        // by `timeout` because a launcher can keep the host's xdg-open alive for its lifetime.
        let args = |url: &str, in_flatpak: bool| -> Option<Vec<String>> {
            super::host_deep_link_cmd(url, in_flatpak).map(|mut c| {
                assert_eq!(c.get_program(), "timeout");
                c.get_args().map(|a| a.to_string_lossy().into_owned()).collect()
            })
        };
        assert_eq!(args("com.epicgames.launcher://store/p/slug", true).unwrap(),
            ["-k", "1", "5", "flatpak-spawn", "--host", "xdg-open", "com.epicgames.launcher://store/p/slug"]);
        assert_eq!(args("steam://store/60", true).unwrap(),
            ["-k", "1", "5", "flatpak-spawn", "--host", "xdg-open", "steam://store/60"]);
        // web links keep going through the opener plugin (portal -> default browser)
        assert_eq!(args("https://store.epicgames.com/en-US/p/slug", true), None);
        assert_eq!(args("http://example.com/", true), None);
        assert_eq!(args("HTTPS://EXAMPLE.COM/", true), None);
        // outside the Flatpak nothing changes, and a scheme-less string is not a deep link
        assert_eq!(args("com.epicgames.launcher://store/p/slug", false), None);
        assert_eq!(args("steam://store/60", false), None);
        assert_eq!(args("no-scheme-here", true), None);
    }

    #[test]
    fn restore_by_prefix_splits_steam_ftk() {
        let free = |id: &str| Free { id: id.into(), ..Default::default() };
        let old = vec![free("steam-10"), free("steam-ftk-10"), free("steam-fw-10"), free("gp-400"), free("epic-1")];
        let ids = |v: Vec<Free>| v.into_iter().map(|g| g.id).collect::<Vec<_>>();
        assert_eq!(ids(restore_by_prefix(&old, "steam-")), ["steam-10", "steam-fw-10"]);
        assert_eq!(ids(restore_by_prefix(&old, "steam-ftk-")), ["steam-ftk-10"]);
        assert_eq!(ids(restore_by_prefix(&old, "gp-")), ["gp-400"]);
    }

    #[test]
    fn first_run_seeding_is_per_source() {
        let all_ok = [("epic", true), ("steam", true), ("steam-ftk", true), ("gamerpower", true), ("steam-fw", true)];
        // fresh install, every source answered: all seed silently, nothing notifies
        let (seed, games, weekends) = priming_plan(false, &HashSet::new(), &all_ok);
        assert_eq!(seed.len(), 5);
        assert!(!games && !weekends);
        // one source keeps failing: the others still seed, and notify from the next poll —
        // the failing one no longer holds the whole first-run seed back
        let gp_down = [("epic", true), ("steam", true), ("steam-ftk", true), ("gamerpower", false), ("steam-fw", true)];
        let (seed, games, weekends) = priming_plan(false, &HashSet::new(), &gp_down);
        assert_eq!(seed, vec!["epic", "steam", "steam-ftk", "steam-fw"]);
        assert!(!games && !weekends);
        let primed = HashSet::from(["epic".to_string(), "steam".to_string(), "steam-ftk".to_string(), "steam-fw".to_string()]);
        let (seed, games, weekends) = priming_plan(false, &primed, &gp_down);
        assert!(seed.is_empty()); // gamerpower still down: nothing new to seed
        assert!(games && weekends); // the seeded sources notify
        // when gamerpower finally answers, it seeds silently (no burst), the others keep notifying
        let (seed, games, weekends) = priming_plan(false, &primed, &all_ok);
        assert_eq!(seed, vec!["gamerpower"]);
        assert!(games && weekends);
        // an upgraded config (primed, or seen ids already stored) counts every source as seeded
        // and notifies right away, errors or not
        for legacy in [true] {
            let (seed, games, weekends) = priming_plan(legacy, &HashSet::new(), &gp_down);
            assert!(seed.is_empty() && games && weekends);
        }
        // a weekend-only failure seeds the giveaway group but not the weekend one
        let fw_down = [("epic", true), ("steam", true), ("steam-ftk", true), ("gamerpower", true), ("steam-fw", false)];
        let (seed, games, weekends) = priming_plan(false, &HashSet::new(), &fw_down);
        assert_eq!(seed, vec!["epic", "steam", "steam-ftk", "gamerpower"]);
        assert!(!games && !weekends);
        let primed = HashSet::from(["epic".to_string(), "steam".to_string(), "steam-ftk".to_string(), "gamerpower".to_string()]);
        let (_, games, weekends) = priming_plan(false, &primed, &fw_down);
        assert!(games && !weekends);
    }

    #[test]
    fn a_newly_seeded_source_does_not_suppress_a_seeded_sources_giveaway() {
        // epic seeded in an earlier poll; gamerpower succeeds for the first time now and lists a
        // giveaway epic also lists. The seed records gamerpower's raw id, but the notification
        // candidates were computed against the PRE-seed seen set and only from sources seeded
        // before this poll — so epic's row is still fresh and notifies.
        // `Free.source` is the store platform the parsers set ("epic"/"gog"/"other" for GamerPower
        // rows), not the fetcher name, so seeding is decided by fetcher (`seeded_free_keys`).
        let epic_row = game("epic-1", "Hades", "epic", "free");
        let gp_row = game("gp-1", "Hades", "epic", "free");
        let src = |gp: Vec<super::Free>| [("epic", true, vec![epic_row.clone()]), ("gamerpower", true, gp)];
        let raw = vec![epic_row.clone(), gp_row.clone()];
        let deduped = super::dedupe_free(raw.clone()); // keeps epic's row
        let seen = seen_free(&["epic-0"], 0); // epic seeded before; gp-1 unseen
        let fresh_of = |primed: &[&str], legacy: bool, list: &[super::Free], gp: Vec<super::Free>| {
            let primed: HashSet<String> = primed.iter().map(|s| s.to_string()).collect();
            let keys = super::seeded_free_keys(legacy, &primed, &src(gp));
            super::fresh_free(list, list, &seen, &[]).into_iter().filter(|g| keys.contains(&super::free_key(g))).map(|g| g.id.clone()).collect::<Vec<_>>()
        };
        let keys = super::seeded_free_keys(false, &["epic".into()].into(), &src(vec![gp_row.clone()]));
        let fresh = super::fresh_free(&deduped, &raw, &seen, &[]).into_iter().filter(|g| keys.contains(&super::free_key(g))).collect::<Vec<_>>();
        assert_eq!(fresh.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["epic-1"]);
        // a giveaway ONLY on the newly-seeded source stays silent (but its id gets recorded)
        let only_gp = vec![game("gp-2", "Control", "gog", "free")];
        assert!(fresh_of(&["epic"], false, &only_gp, only_gp.clone()).is_empty());
        // once GamerPower has seeded, its GOG / other-store giveaways notify (they never did:
        // their source "gog"/"other" was compared with the fetcher names)
        let other = vec![game("gp-3", "Itch Game", "other", "free")];
        assert_eq!(fresh_of(&["epic", "gamerpower"], false, &only_gp, only_gp.clone()), ["gp-2"]);
        assert_eq!(fresh_of(&["epic", "gamerpower"], false, &other, other.clone()), ["gp-3"]);
        assert_eq!(fresh_of(&[], true, &other, other.clone()), ["gp-3"]); // legacy config: every fetcher counts
    }

    #[test]
    fn partial_per_source_seeding_does_not_count_as_legacy() {
        // multi-poll regression: on a fresh install epic seeds on poll 1 while gamerpower is down;
        // the seen ids that leaves behind must NOT flip the next poll into legacy mode — otherwise
        // gamerpower would be marked seeded without ever succeeding and notify on its first success
        assert!(!super::legacy_priming(false, 5, 1)); // per-source seeding happened: not legacy
        assert!(super::legacy_priming(true, 0, 0)); // genuine legacy config: old primed flag
        assert!(super::legacy_priming(false, 5, 0)); // seen ids from before per-source seeding
        assert!(!super::legacy_priming(false, 0, 0)); // fresh install, nothing seen yet
        // and gamerpower still seeds silently when it first succeeds
        let primed = HashSet::from(["epic".to_string()]);
        let all_ok = [("epic", true), ("gamerpower", true)];
        let (seed, games, _) = super::priming_plan(false, &primed, &all_ok);
        assert_eq!(seed, vec!["gamerpower".to_string()]);
        assert!(games); // epic (already seeded) notifies, gamerpower seeds silently
    }

    #[test]
    fn only_a_current_generation_snapshot_is_handed_over() {
        // a waiting poll caller / loadData may take the stored snapshot only when it was polled
        // at the current account generation; an older one (sign-in during an in-flight poll)
        // is last-good data and forces a fresh poll
        assert!(super::snapshot_is_current(Some(3), 3));
        assert!(!super::snapshot_is_current(Some(2), 3));
        assert!(!super::snapshot_is_current(None, 3));
    }

    fn game(id: &str, title: &str, source: &str, kind: &str) -> Free {
        Free { id: id.into(), title: title.into(), source: source.into(), kind: kind.into(), ..Default::default() }
    }

    /// Seen free ids for tests: `at` = when each was last listed (ms).
    fn seen_free(ids: &[&str], at: u64) -> super::SeenFreeIds {
        let mut s = super::SeenFreeIds::default();
        for id in ids { s.insert(id.to_string(), super::SeenAt { last: at, absent_since: 0 }); }
        s
    }

    fn wish(id: &str, name: &str, off: Option<u32>) -> WishItem {
        WishItem {
            store: "steam".into(), id: id.into(), name: name.into(),
            price_info: off.map(|discount| Price { discount, formatted: Some("$4.99".into()), ..Default::default() }),
            ..Default::default()
        }
    }

    #[test]
    fn a_wishlist_notice_without_a_formatted_price_names_the_store() {
        // Epic may send no formatted price: no doubled-space "now  on", and no invented $ amount (not every price is USD)
        let bare = WishItem {
            store: "epic".into(), id: "e1".into(), name: "Hades".into(),
            price_info: Some(Price { discount: 50, formatted: None, ..Default::default() }),
            ..Default::default()
        };
        assert_eq!(wishlist_notice(&[&bare], &super::Proton::default()).unwrap().body, "50% off on Epic Games");
        let priced = WishItem { price_info: Some(Price { discount: 50, formatted: Some("$4.99".into()), ..Default::default() }), ..bare };
        assert_eq!(wishlist_notice(&[&priced], &super::Proton::default()).unwrap().body, "50% off — now $4.99 on Epic Games");
    }

    #[test]
    fn hidden_titles_normalize_and_keep_only_the_newest_500() {
        assert_eq!(normalize_title("  The\t  LONG\nWay Home "), "the long way home");
        assert_eq!(normalize_hidden(vec![" HADES ".into(), "hades".into(), "Control".into()]), ["HADES", "Control"]);
        assert!(is_hidden(&["Hades  II".into()], "hades ii") && !is_hidden(&["Hades".into()], "Hades II"));
        let hidden = normalize_hidden((0..501).map(|i| format!(" Game {i} ")).collect());
        assert_eq!(hidden.len(), 500);
        assert_eq!(hidden.first().unwrap(), "Game 1");
        assert_eq!(hidden.last().unwrap(), "Game 500");
    }

    #[test]
    fn hidden_titles_suppress_all_notification_types() {
        let hidden = vec!["HADES".to_string()];
        let free = vec![game("steam-1", " Hades ", "steam", "free"), game("steam-2", "Control", "steam", "free")];
        assert_eq!(fresh_free(&free, &free, &seen_free(&[], 0), &hidden).iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["steam-2"]);
        let wishlist = vec![wish("1", "Hades", Some(40)), wish("2", "Control", Some(40))];
        assert_eq!(fresh_wishlist(&wishlist, &HashSet::new(), &hidden, 20).iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), ["2"]);
        let deals = vec![Deal { id: "1".into(), title: "Hades".into(), cut: 90, ..Default::default() }, Deal { id: "2".into(), title: "Control".into(), cut: 90, ..Default::default() }];
        assert_eq!(fresh_big_deals(&deals, &HashSet::new(), &hidden, 75).iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["2"]);
    }

    #[test]
    fn hidden_matches_are_recorded_so_unhiding_does_not_notify() {
        let hidden = vec!["Hades".to_string()];
        let free = vec![game("steam-1", "Hades", "steam", "free")];
        let mut seen = seen_free(&[], 0);
        assert!(fresh_free(&free, &free, &seen, &hidden).is_empty());
        remember_free(&mut seen, &free, 100);
        assert!(fresh_free(&free, &free, &seen, &[]).is_empty());

        let wishlist = vec![wish("1", "Hades", Some(40)), wish("2", "Control", Some(10))];
        let mut seen = HashSet::new();
        assert!(fresh_wishlist(&wishlist, &seen, &hidden, 20).is_empty());
        remember_wishlist(&mut seen, &wishlist, 20);
        assert!(fresh_wishlist(&wishlist, &seen, &[], 20).is_empty());
        assert!(!seen.contains("steam:2")); // under the cut: a later deeper sale still notifies

        let deals = vec![Deal { id: "1".into(), title: "Hades".into(), cut: 90, ..Default::default() }];
        let mut seen = HashSet::new();
        assert!(fresh_big_deals(&deals, &seen, &hidden, 75).is_empty());
        remember_big_deals(&mut seen, &deals, 75);
        assert!(fresh_big_deals(&deals, &seen, &[], 75).is_empty());
    }

    #[test]
    fn new_free_id_notifies_once_then_is_recorded() {
        let games = vec![game("steam-ftk-1", "Hades", "steam", "free")];
        let mut seen = seen_free(&[], 0);
        let fresh = fresh_free(&games, &games, &seen, &[]);
        let n = free_notice(&fresh, false, &super::Proton::default()).unwrap();
        assert_eq!(n.title, "Free: Hades");
        assert_eq!(n.body, "Hades is free on Steam!");
        remember_free(&mut seen, &games, 100);
        assert!(fresh_free(&games, &games, &seen, &[]).is_empty());
        assert!(free_notice(&fresh_free(&games, &games, &seen, &[]), false, &super::Proton::default()).is_none());
    }

    #[test]
    fn already_seen_free_ids_do_not_notify() {
        let games = vec![
            game("steam-10", "Old", "steam", "free"),
            game("epic-2", "New", "epic", "free"),
        ];
        let seen = seen_free(&["steam-10"], 100);
        let fresh = fresh_free(&games, &games, &seen, &[]);
        assert_eq!(fresh.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["epic-2"]);
        let seen = seen_free(&["steam-10", "epic-2"], 100);
        assert!(fresh_free(&games, &games, &seen, &[]).is_empty());
    }

    #[test]
    fn cross_source_free_ids_prevent_duplicate_notice_after_epic_ends() {
        let raw = vec![game("epic-x", "Control", "epic", "free"), game("gp-1", "Control", "epic", "free")];
        let deduped = dedupe_free(raw.clone());
        let seen = seen_free(&["gp-1"], 100);
        assert!(fresh_free(&deduped, &raw, &seen, &[]).is_empty());
    }

    #[test]
    fn cross_source_free_ids_prevent_duplicate_notice_after_gamerpower_first() {
        let raw = vec![game("gp-1", "Control", "epic", "free"), game("epic-x", "Control", "epic", "free")];
        let deduped = dedupe_free(raw.clone());
        let seen = seen_free(&["epic-x"], 100);
        assert!(fresh_free(&deduped, &raw, &seen, &[]).is_empty());
    }

    #[test]
    fn ftk_ids_group_on_the_upgrade_poll() {
        // an upgraded config has seen ids but primed=false: every source counts as seeded (legacy),
        // so the poll notifies for genuinely new ids, as before
        let (_, games, _) = priming_plan(true, &HashSet::new(), &[("epic", true), ("steam-ftk", true), ("steam-fw", true)]);
        assert!(games);
        let games = vec![
            game("steam-10", "Old", "steam", "free"),
            game("steam-ftk-1", "Hades", "steam", "free"),
            game("steam-ftk-2", "Control", "steam", "free"),
        ];
        let mut seen = seen_free(&["steam-10", "epic-1"], 0);
        let fresh = fresh_free(&games, &games, &seen, &[]);
        assert_eq!(fresh.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["steam-ftk-1", "steam-ftk-2"]);
        let n = free_notice(&fresh, false, &super::Proton::default()).unwrap();
        assert_eq!(n.title, "2 free games available");
        assert_eq!(n.body, "Hades, Control");
        for g in &fresh { seen.insert(g.id.clone(), super::SeenAt { last: 1, absent_since: 0 }); }
        assert!(fresh_free(&games, &games, &seen, &[]).is_empty());
    }

    #[test]
    fn a_grouped_free_notice_caps_its_body_like_the_other_notices() {
        // A long fresh list (e.g. after the seen history aged out) must not build a notification
        // body the OS truncates mid-title or rejects: first four names, then an ellipsis.
        let games: Vec<_> = (1..=6).map(|i| game(&format!("gp-{i}"), &format!("Game {i}"), "steam", "free")).collect();
        let seen = seen_free(&[], 0);
        let fresh = fresh_free(&games, &games, &seen, &[]);
        let n = free_notice(&fresh, false, &super::Proton::default()).unwrap();
        assert_eq!(n.title, "6 free games available");
        assert_eq!(n.body, "Game 1, Game 2, Game 3, Game 4…");
    }

    #[test]
    fn weekend_and_free_notices_use_different_wording() {
        let seen = seen_free(&[], 0);
        let hades = [game("steam-1", "Hades", "steam", "free")];
        let free = free_notice(&fresh_free(&hades, &hades, &seen, &[]), false, &super::Proton::default()).unwrap();
        assert_eq!(free.title, "Free: Hades");
        assert_eq!(free.body, "Hades is free on Steam!");
        let weekends = vec![
            game("steam-fw-1", "Hades", "steam", "weekend"),
            game("steam-fw-2", "Control", "steam", "weekend"),
        ];
        let grouped = free_notice(&fresh_free(&weekends, &weekends, &seen, &[]), true, &super::Proton::default()).unwrap();
        assert_eq!(grouped.title, "2 free weekend games available");
        assert_eq!(grouped.body, "Hades, Control");
        let one = free_notice(&fresh_free(&weekends[..1], &weekends[..1], &seen, &[]), true, &super::Proton::default()).unwrap();
        assert_eq!(one.title, "Free weekend: Hades");
        assert_eq!(one.body, "Hades is free on Steam!");
    }

    #[test]
    fn single_game_notices_name_the_protondb_tier() {
        let proton = super::Proton { tiers: HashMap::from([("1145360".to_string(), "platinum".to_string())]),
            ids: HashMap::from([("Hades™".to_string(), "1145360".to_string()), ("Control".to_string(), "1145360".to_string())]) };
        let hades = Free { app_id: Some("1145360".into()), ..game("steam-1145360", "Hades", "steam", "free") };
        let n = free_notice(&[&hades], false, &proton).unwrap();
        assert_eq!(n.body, "Hades is free on Steam! · ProtonDB: Platinum");
        let unrated = Free { app_id: Some("2".into()), ..game("steam-2", "Control", "steam", "free") };
        assert_eq!(free_notice(&[&unrated], false, &proton).unwrap().body, "Control is free on Steam!");
        assert_eq!(free_notice(&[&hades, &unrated], false, &proton).unwrap().body, "Hades, Control"); // grouped: names only
        assert_eq!(proton_suffix(&None, "Celeste", &proton), "");
        let hand_edited = super::Proton { tiers: HashMap::from([("1".to_string(), String::new())]), ..Default::default() };
        assert_eq!(proton_suffix(&Some("1".into()), "", &hand_edited), ""); // hand-edited config
        // an Epic game without an appid gets the tier through its title match
        let epic = game("epic-hades", "Hades™", "epic", "free");
        assert_eq!(free_notice(&[&epic], false, &proton).unwrap().body, "Hades™ is free on Epic Games! · ProtonDB: Platinum");
        // its own appid always wins over a title match ("Control" above is matched to Hades on purpose)
        assert_eq!(proton_suffix(&Some("2".into()), "Control", &proton), "");
        // a GOG wishlist game without an appid too
        let gog = WishItem { store: "gog".into(), app_id: None, ..wish("g1", "Hades™", Some(50)) };
        assert_eq!(wishlist_notice(&[&gog], &proton).unwrap().body, "50% off — now $4.99 on GOG · ProtonDB: Platinum");
    }

    #[test]
    fn configs_from_before_protondb_still_load() {
        let db: Db = serde_json::from_str(r#"{"primed":true}"#).unwrap();
        assert!(db.primed && db.proton.is_empty() && db.steam_ids.is_empty());
        // configs from before the per-source priming and the CheapShark gameID caches load too
        assert!(db.primed_sources.is_empty() && db.cs_appids.is_empty() && db.cs_titles.is_empty());
    }

    #[test]
    fn wishlist_threshold_and_grouping() {
        let items = vec![
            wish("1", "Nope", Some(19)),
            wish("2", "Barely", None),
            wish("3", "Hades", Some(20)),
        ];
        let fresh = fresh_wishlist(&items, &HashSet::new(), &[], 20);
        assert_eq!(fresh.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), ["3"]);
        let n = wishlist_notice(&fresh, &super::Proton::default()).unwrap();
        assert_eq!(n.title, "🏷️ Hades is on sale!");
        assert_eq!(n.body, "20% off — now $4.99 on Steam");
        assert!(fresh_wishlist(&items, &HashSet::<String>::from(["steam:3".into()]), &[], 20).is_empty());

        let pair = vec![wish("3", "Hades", Some(20)), wish("4", "Control", Some(50))];
        let n = wishlist_notice(&fresh_wishlist(&pair, &HashSet::new(), &[], 20), &super::Proton::default()).unwrap();
        assert_eq!(n.title, "2 wishlist games on sale");
        assert_eq!(n.body, "Hades, Control");

        let many: Vec<_> = (0..5).map(|i| wish(&i.to_string(), &format!("G{i}"), Some(40))).collect();
        let n = wishlist_notice(&fresh_wishlist(&many, &HashSet::new(), &[], 20), &super::Proton::default()).unwrap();
        assert_eq!(n.title, "5 wishlist games on sale");
        assert_eq!(n.body, "G0, G1, G2, G3…");
    }

    #[test]
    fn deeper_wishlist_cut_does_not_renotify() {
        let mut seen = HashSet::new();
        let mut items = vec![wish("10", "Hades", Some(25))];
        let fresh = fresh_wishlist(&items, &seen, &[], 20);
        assert_eq!(fresh.len(), 1);
        remember_wishlist(&mut seen, &items, 20);
        items[0].price_info.as_mut().unwrap().discount = 60;
        assert!(fresh_wishlist(&items, &seen, &[], 20).is_empty());
        // Under 5% the id is forgotten, so a later sale notifies again.
        items[0].price_info.as_mut().unwrap().discount = 4;
        remember_wishlist(&mut seen, &items, 20);
        assert!(!seen.contains("steam:10"));
        items[0].price_info.as_mut().unwrap().discount = 30;
        assert_eq!(fresh_wishlist(&items, &seen, &[], 20).len(), 1);
    }

    #[test]
    fn configurable_notification_cuts_and_hysteresis() {
        assert_eq!(clamp_cut(40, &[10, 20, 30, 50, 75]), 30);
        assert_eq!(clamp_cut(42, &[10, 20, 30, 50, 75]), 50);
        assert_eq!(clamp_cut(50, &[50, 60, 75, 85, 90]), 50);
        let items = vec![wish("1", "A", Some(29)), wish("2", "B", Some(30))];
        assert_eq!(fresh_wishlist(&items, &HashSet::new(), &[], 30).len(), 1);
        let deals = vec![Deal { id: "a".into(), cut: 60, ..Default::default() }, Deal { id: "b".into(), cut: 59, ..Default::default() }];
        assert_eq!(fresh_big_deals(&deals, &HashSet::new(), &[], 75).len(), 0);
        let mut seen = HashSet::from(["a".into(), "b".into()]);
        remember_big_deals(&mut seen, &deals, 75);
        assert!(seen.contains("a"));
        assert!(!seen.contains("b"));
        assert_eq!(fresh_big_deals(&deals, &HashSet::new(), &[], 60).len(), 1);
    }

    #[test]
    fn notification_cut_defaults_are_serialized_in_camel_case() {
        let settings = serde_json::to_value(Settings::default()).unwrap();
        assert_eq!(settings["wishlistMinCut"], 20);
        assert_eq!(settings["bigDealMinCut"], 75);
    }

    #[test]
    fn same_title_under_two_ids_notifies_once() {
        let rows = dedupe_free(vec![
            game("steam-ftk-1091500", "Hades", "steam", "free"),
            game("gp-3100", "Hades!", "gamerpower", "free"),
        ]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "steam-ftk-1091500");
        let n = free_notice(&fresh_free(&rows, &rows, &seen_free(&[], 0), &[]), false, &super::Proton::default()).unwrap();
        assert_eq!(n.title, "Free: Hades");
        assert_eq!(n.body, "Hades is free on Steam!");
    }

    #[test]
    fn price_targets_fire_once_and_re_arm() {
        use super::Cheapest;
        let item = |id: &str, fin: f64, cur: &str| WishItem { store: "steam".into(), id: id.into(), name: format!("Game {id}"),
            price_info: Some(Price { fin, currency: Some(cur.into()), ..Default::default() }), ..Default::default() };
        let targets = HashMap::from([("steam:a".to_string(), 10.0)]);
        let none = HashMap::new();
        // ids notified and the new fired map
        let run = |items: Vec<WishItem>, targets: &HashMap<String, f64>, fired: &HashMap<String, f64>, hidden: &[String]| {
            let (hits, next) = target_hits(&items, targets, fired, hidden, &HashSet::new());
            (hits.iter().map(|h| h.0.id.clone()).collect::<Vec<_>>(), next)
        };

        // hit (at the target counts), then already fired
        let (hits, fired) = run(vec![item("a", 10.0, "USD")], &targets, &none, &[]);
        assert_eq!(hits, ["a"]);
        assert_eq!(fired, HashMap::from([("steam:a".to_string(), 10.0)]));
        let (hits, still) = run(vec![item("a", 8.0, "USD")], &targets, &fired, &[]);
        assert!(hits.is_empty() && still == fired);
        // no hit above the target, which also re-arms it
        let (hits, rearmed) = run(vec![item("a", 12.0, "USD")], &targets, &fired, &[]);
        assert!(hits.is_empty() && rearmed.is_empty());
        assert_eq!(run(vec![item("a", 9.0, "USD")], &targets, &rearmed, &[]).0, ["a"]);
        // a missing item keeps its fired state
        assert_eq!(run(vec![], &targets, &fired, &[]).1, fired);
        // a changed target fires again; a cleared one is forgotten
        let lower = HashMap::from([("steam:a".to_string(), 9.0)]);
        assert_eq!(run(vec![item("a", 8.0, "USD")], &lower, &fired, &[]).0, ["a"]);
        assert!(run(vec![item("a", 8.0, "USD")], &none, &fired, &[]).1.is_empty());
        // non-USD and hidden games never notify (hidden ones still record the fired state, see below)
        assert!(run(vec![item("a", 5.0, "EUR")], &targets, &none, &[]).0.is_empty());
        let (hits, fired) = run(vec![item("a", 5.0, "USD")], &targets, &none, &["game A".into()]);
        assert!(hits.is_empty() && fired.contains_key("steam:a"));
        // the cheaper offer elsewhere counts, and the notice names that store
        let mut w = item("a", 15.0, "USD");
        w.cheapest = Some(Cheapest { store: "Fanatical".into(), price: 9.5, url: String::new() });
        let (hits, _) = target_hits(std::slice::from_ref(&w), &targets, &none, &[], &HashSet::new());
        let n = target_notice(&hits).unwrap();
        assert_eq!((n.title.as_str(), n.body.as_str()), ("Under your target: Game a", "Game a is $9.50 on Fanatical (target $10.00)"));
    }

    #[test]
    fn a_target_that_fired_while_hidden_does_not_fire_again_after_unhiding() {
        let item = |fin: f64| WishItem { store: "steam".into(), id: "a".into(), name: "Game a".into(),
            price_info: Some(Price { fin, currency: Some("USD".into()), ..Default::default() }), ..Default::default() };
        let targets = HashMap::from([("steam:a".to_string(), 10.0)]);
        let none = HashMap::new();
        let hidden = ["game a".to_string()];
        // hidden and under the target: no notice, but the fired state is kept
        let low = [item(5.0)];
        let (hits, fired) = target_hits(&low, &targets, &none, &hidden, &HashSet::new());
        assert!(hits.is_empty());
        assert_eq!(fired, HashMap::from([("steam:a".to_string(), 10.0)]));
        // still hidden at the next poll: nothing changes
        let (hits, still) = target_hits(&low, &targets, &fired, &hidden, &HashSet::new());
        assert!(hits.is_empty() && still == fired);
        // unhidden while still under the target: no second notice for the hit from while hidden
        let (hits, _) = target_hits(&low, &targets, &fired, &[], &HashSet::new());
        assert!(hits.is_empty());
        // but it re-arms normally: above the target, then under again, notifies once more
        let high = [item(12.0)];
        let (_, rearmed) = target_hits(&high, &targets, &fired, &[], &HashSet::new());
        assert!(rearmed.is_empty());
        let (hits, _) = target_hits(&low, &targets, &rearmed, &[], &HashSet::new());
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn seen_free_ids_are_pruned_once_per_poll_against_both_free_lists() {
        let game = |id: &str| Free { id: id.into(), title: id.into(), ..Default::default() };
        let day = 86_400_000u64;
        let now = 100 * day;
        // under the threshold everything is kept
        let mut seen = seen_free(&[], 0);
        remember_free(&mut seen, &[game("a"), game("b")], now);
        assert_eq!(seen.len(), 2);
        // past the threshold, pruning once against the combined giveaway + weekend ids keeps both lists
        let mut seen = seen_free(&(0..super::SEEN_FREE_CAP).map(|i| format!("old{i}")).collect::<Vec<_>>().iter().map(|s| s.as_str()).collect::<Vec<_>>(), 0);
        let giveaways = [game("now1")];
        let weekends = [game("now2")];
        remember_free(&mut seen, &giveaways, now);
        remember_free(&mut seen, &weekends, now);
        let live: HashSet<String> = giveaways.iter().chain(weekends.iter()).map(|g| g.id.clone()).collect();
        prune_seen_free(&mut seen, &live, now);
        assert_eq!(seen.0.keys().cloned().collect::<HashSet<_>>(), HashSet::from(["now1".to_string(), "now2".to_string()]));
        // pruning against only the giveaway list would drop the weekend ids and re-notify them
        let mut seen = seen_free(&(0..super::SEEN_FREE_CAP).map(|i| format!("old{i}")).collect::<Vec<_>>().iter().map(|s| s.as_str()).collect::<Vec<_>>(), 0);
        remember_free(&mut seen, &giveaways, now);
        let live: HashSet<String> = giveaways.iter().map(|g| g.id.clone()).collect();
        prune_seen_free(&mut seen, &live, now);
        assert!(!seen.contains("now2"));
        // a current feed larger than the threshold keeps all of its own ids
        let mut seen = seen_free(&[], 0);
        let big: Vec<Free> = (0..super::SEEN_FREE_CAP + 10).map(|i| game(&format!("g{i}"))).collect();
        remember_free(&mut seen, &big, now);
        let live: HashSet<String> = big.iter().map(|g| g.id.clone()).collect();
        prune_seen_free(&mut seen, &live, now);
        assert_eq!(seen.len(), super::SEEN_FREE_CAP + 10);
    }

    #[test]
    fn a_continuously_listed_free_id_never_ages_out() {
        // macroscope on #48: live ids' timestamps must be refreshed before pruning; a game listed
        // every poll kept its first-seen timestamp, so after 30 days one feed omission pruned it
        // and a relist would notify again.
        let day = 86_400_000u64;
        let now = 100 * day;
        let games = [game("epic-7", "Hades", "epic", "free")];
        let mut seen = seen_free(&[], 0);
        remember_free(&mut seen, &games, now - 40 * day); // first seen 40 days ago
        let live: HashSet<String> = games.iter().map(|g| g.id.clone()).collect();
        prune_seen_free(&mut seen, &live, now); // still listed: refreshed, not pruned
        assert!(seen.contains("epic-7"));
        assert_eq!(seen.0.get("epic-7"), Some(&super::SeenAt { last: now, absent_since: 0 }));
        // one omission poll: within the forget window, kept
        prune_seen_free(&mut seen, &HashSet::new(), now + day);
        assert!(seen.contains("epic-7"));
        // unlisted for 30+ days: forgotten, so a much later relist notifies again
        prune_seen_free(&mut seen, &HashSet::new(), now + 31 * day);
        assert!(!seen.contains("epic-7"));
    }

    #[test]
    fn a_free_id_unlisted_for_a_month_is_forgotten_so_a_repeat_giveaway_notifies_again() {
        // L2: Epic re-runs and steam-ftk-<appid> keep their ids across giveaways; seen ids used
        // to live until the 20k cap, so a repeat months later was silently skipped.
        let day = 86_400_000u64;
        let now = 100 * day;
        let games = [game("epic-7", "Hades", "epic", "free")];
        let live: HashSet<String> = HashSet::new();
        // the forget clock runs on CONFIRMED absence: an id last listed 40 days ago but never
        // observed absent before (e.g. the app was closed) starts the clock only now, so a
        // polling gap alone never prunes it
        let mut seen = seen_free(&[], 0);
        remember_free(&mut seen, &games, now - 40 * day);
        prune_seen_free(&mut seen, &live, now); // first observed absence: clock starts at `now`
        assert!(seen.contains("epic-7"), "one omission poll must not forget it");
        prune_seen_free(&mut seen, &live, now + 29 * day); // 29 days of confirmed absence
        assert!(seen.contains("epic-7"));
        prune_seen_free(&mut seen, &live, now + 31 * day); // 31 days of confirmed absence: forgotten
        assert!(seen.is_empty(), "unlisted for 30+ confirmed days: forgotten");
        // relisted after the forget: notifies again (fresh_free sees it as new)
        let mut seen = seen_free(&[], 0);
        remember_free(&mut seen, &games, now - 40 * day);
        prune_seen_free(&mut seen, &live, now);
        prune_seen_free(&mut seen, &live, now + 31 * day);
        let fresh = fresh_free(&games, &games, &seen, &[]);
        assert_eq!(fresh.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["epic-7"]);
        // a currently listed id is refreshed, not forgotten
        let mut seen = seen_free(&[], 0);
        remember_free(&mut seen, &games, now - 40 * day);
        let live: HashSet<String> = games.iter().map(|g| g.id.clone()).collect();
        remember_free(&mut seen, &games, now);
        prune_seen_free(&mut seen, &live, now);
        assert!(seen.contains("epic-7"));
        // old configs (plain array of ids) migrate with the migration time as last-seen: they get
        // the full grace period instead of timestamp 0
        let db: Db = serde_json::from_value(serde_json::json!({"seenFreeIds": ["epic-7"]})).unwrap();
        assert!(db.seen_free_ids.contains("epic-7"));
        let migrated = db.seen_free_ids.0.get("epic-7").copied().unwrap();
        assert!(migrated.last > 0 && migrated.absent_since == 0, "legacy ids migrate with now, not 0: {migrated:?}");
        // the older map form (id → last-seen ms) and the current form (id → {last, absent_since}) load
        let db: Db = serde_json::from_value(serde_json::json!({"seenFreeIds": {"epic-7": 123}})).unwrap();
        assert_eq!(db.seen_free_ids.0.get("epic-7"), Some(&super::SeenAt { last: 123, absent_since: 0 }));
        let db: Db = serde_json::from_value(serde_json::json!({"seenFreeIds": {"epic-7": {"last": 5, "absent_since": 7}}})).unwrap();
        assert_eq!(db.seen_free_ids.0.get("epic-7"), Some(&super::SeenAt { last: 5, absent_since: 7 }));
        // saved as a plain id array (v0.10.5 still reads the config after a downgrade) plus the
        // timestamps under seenFreeAt; they round-trip
        let saved = serde_json::to_value(&db).unwrap();
        assert_eq!(saved["seenFreeIds"], serde_json::json!(["epic-7"]));
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct V0105 { #[allow(dead_code)] seen_free_ids: HashSet<String> }
        assert!(serde_json::from_value::<V0105>(saved.clone()).is_ok());
        let back: Db = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(back.seen_free_ids.0.get("epic-7"), Some(&super::SeenAt { last: 5, absent_since: 7 }));
        // an id v0.10.5 dropped from the array (its timestamp left in seenFreeAt) stays dropped
        let mut downgraded = saved;
        downgraded["seenFreeIds"] = serde_json::json!(["gp-1"]);
        let back: Db = serde_json::from_value(downgraded).unwrap();
        assert!(!back.seen_free_ids.contains("epic-7") && back.seen_free_ids.0["gp-1"].last > 5);
    }

    #[test]
    fn a_sale_without_a_themed_banner_is_still_reported_as_live() {
        let sale = |key: &str| LiveSale { key: key.into(), name: key.into(), url: None };
        // no sale at all: nothing reported
        assert!(snapshot_live_sale(false, None).is_none());
        assert!(snapshot_live_sale(false, Some(sale("summer"))).is_none());
        // themed banner: reported as itself
        let s = snapshot_live_sale(true, Some(sale("summer"))).unwrap();
        assert_eq!((s.key.as_str(), s.url.is_some()), ("summer", false));
        // sale detected without a banner (spotlight rotated): the generic key, so the UI doesn't
        // read it as "the sale ended"
        let s = snapshot_live_sale(true, None).unwrap();
        assert_eq!(s.key, "steam-sale");
        assert_eq!(s.name, "Steam Sale");
        assert!(s.url.is_none());
    }

    #[test]
    fn a_missed_cheapshark_lookup_does_not_rearm_a_price_target() {
        use super::Cheapest;
        let targets = HashMap::from([("steam:a".to_string(), 10.0)]);
        let mut item = wish("a", "Game a", Some(0));
        item.price_info.as_mut().unwrap().fin = 20.0;
        item.price_info.as_mut().unwrap().currency = Some("USD".into());
        let mut offer = item.clone();
        offer.cheapest = Some(Cheapest { store: "Fanatical".into(), price: 9.5, url: String::new() });
        offer.lowest = Some(8.0);
        let (hits, fired) = target_hits(std::slice::from_ref(&offer), &targets, &HashMap::new(), &[], &HashSet::new());
        assert_eq!(hits.len(), 1);
        // next poll CheapShark has no answer for it: the offer carries over and the target stays fired
        let mut now = vec![item.clone()];
        carry_cheapest(&mut now, std::slice::from_ref(&offer), &[0]);
        assert_eq!(now[0].lowest, Some(8.0)); // its "Lowest ever" tag doesn't flicker off either
        let (hits, fired) = target_hits(&now, &targets, &fired, &[], &HashSet::new());
        assert!(hits.is_empty() && fired.contains_key("steam:a"));
        // a changed store price drops the old offer; an answered item is left alone
        let mut now = vec![item.clone(), item];
        now[0].price_info.as_mut().unwrap().fin = 19.0;
        carry_cheapest(&mut now, std::slice::from_ref(&offer), &[0]);
        assert!(now[0].cheapest.is_none() && now[1].cheapest.is_none() && now[0].lowest.is_none());
    }

    #[test]
    fn an_unanswered_item_keeps_its_fired_target_across_a_restart_or_sign_in() {
        // CheapShark is down on the first poll after a restart/sign-in (no previous snapshot to
        // carry an offer from): the item is unanswered, so its fired target must not re-arm —
        // otherwise the next answered poll would notify the same hit again.
        let targets = HashMap::from([("steam:a".to_string(), 10.0)]);
        let item = |fin: f64| {
            let mut w = wish("a", "Game a", Some(0));
            w.price_info.as_mut().unwrap().fin = fin;
            w.price_info.as_mut().unwrap().currency = Some("USD".into());
            w
        };
        // it fired earlier on a cheaper offer (fin 20, offer 9.5)
        let mut offer = item(20.0);
        offer.cheapest = Some(super::Cheapest { store: "Fanatical".into(), price: 9.5, url: String::new() });
        let (hits, fired) = target_hits(std::slice::from_ref(&offer), &targets, &HashMap::new(), &[], &HashSet::new());
        assert_eq!(hits.len(), 1);
        assert_eq!(fired, HashMap::from([("steam:a".to_string(), 10.0)]));
        // the empty-prev poll with CheapShark down: no offer carried, store price above the target
        let unanswered = HashSet::from(["steam:a".to_string()]);
        let high = [item(20.0)];
        let (hits, still) = target_hits(&high, &targets, &fired, &[], &unanswered);
        assert!(hits.is_empty() && still == fired, "unanswered: the fired state is kept, no re-arm");
        // once CheapShark answers again and the price is still above the target, it re-arms then
        let (hits, rearmed) = target_hits(&high, &targets, &still, &[], &HashSet::new());
        assert!(hits.is_empty() && rearmed.is_empty());
        // and an answered item below the target still fires normally
        let low = [item(9.0)];
        let (hits, _) = target_hits(&low, &targets, &rearmed, &[], &HashSet::new());
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn price_targets_are_validated_on_save() {
        let raw = HashMap::from([
            ("steam:a".to_string(), 9.999), ("steam:b".into(), 0.0), ("steam:c".into(), -1.0), ("steam:d".into(), f64::NAN),
            ("steam:e".into(), f64::INFINITY), ("steam:f".into(), 10_000.01), ("nokey".into(), 5.0), ("gog:g".into(), 10_000.0),
        ]);
        assert_eq!(normalize_targets(raw), HashMap::from([("steam:a".to_string(), 10.0), ("gog:g".into(), 10_000.0)]));
        assert_eq!(normalize_targets((0..600).map(|i| (format!("steam:{i}"), 1.0)).collect()).len(), 500);
        let json = serde_json::to_value(Settings::default()).unwrap();
        assert_eq!(json["priceTargets"], serde_json::json!({}));
    }

    #[test]
    fn price_targets_are_kept_at_their_limits() {
        let t = |k: &str, v: f64| (k.to_string(), v);
        // $0.01 and $10,000 are the limits
        let kept = normalize_targets(HashMap::from([t("steam:lo", 0.01), t("steam:hi", 10_000.0)]));
        assert_eq!(kept, HashMap::from([t("steam:lo", 0.01), t("steam:hi", 10_000.0)]));
        // Rounded to cents: $0.014 becomes $0.01, $0.001 falls below the minimum
        let kept = normalize_targets(HashMap::from([t("steam:a", 0.014), t("steam:b", 0.001)]));
        assert_eq!(kept, HashMap::from([t("steam:a", 0.01)]));
        // A key needs a store prefix and stays under 200 characters
        assert!(normalize_targets(HashMap::from([t("nocolon", 1.0)])).is_empty());
        let long = format!("steam:{}", "x".repeat(195));
        assert!(normalize_targets(HashMap::from([t(&long, 1.0)])).is_empty());
        assert!(!normalize_targets(HashMap::from([t(&long[..200], 1.0)])).is_empty());
    }

    #[test]
    fn the_price_target_cap_drops_by_key_order() {
        let kept = normalize_targets((0..600).map(|i| (format!("steam:{i:04}"), 1.0)).collect());
        assert_eq!(kept.len(), 500);
        assert!(kept.contains_key("steam:0000"));
        assert!(!kept.contains_key("steam:0500"));
    }

    #[test]
    fn a_price_target_counts_a_cent_above_the_target() {
        let item = |fin: f64| WishItem { store: "steam".into(), id: "a".into(), name: "Game a".into(),
            price_info: Some(Price { fin, currency: Some("USD".into()), ..Default::default() }), ..Default::default() };
        let targets = HashMap::from([("steam:a".to_string(), 10.0)]);
        // A cent above the target still counts (prices are compared with a cent of slack)
        let at = [item(10.005)];
        let (hits, fired) = target_hits(&at, &targets, &HashMap::new(), &[], &HashSet::new());
        assert_eq!(hits.len(), 1);
        assert!(fired.contains_key("steam:a"));
        // More than that: no hit, and the target re-arms
        let over = [item(10.006)];
        let (hits, fired) = target_hits(&over, &targets, &fired, &[], &HashSet::new());
        assert!(hits.is_empty() && fired.is_empty());
    }

    #[test]
    fn notification_cuts_snap_to_the_nearest_choice() {
        assert_eq!(clamp_cut(0, &[10, 20, 30, 50, 75]), 10);
        assert_eq!(clamp_cut(1000, &[10, 20, 30, 50, 75]), 75);
        assert_eq!(clamp_cut(30, &[10, 20, 30, 50, 75]), 30);
        assert_eq!(clamp_cut(88, &[50, 60, 75, 85, 90]), 90);
        assert_eq!(clamp_cut(87, &[50, 60, 75, 85, 90]), 85);
        assert_eq!(clamp_cut(1000, &[50, 60, 75, 85, 90]), 90);
    }

    #[test]
    fn hidden_titles_match_across_case_and_spacing() {
        assert_eq!(normalize_title("  ÜNÏ\tCödé "), "ünï cödé");
        assert!(is_hidden(&["Hades II".into()], "HADES  ii"));
        assert!(!is_hidden(&["Hades".into()], "Hades II"));
        assert!(!is_hidden(&["".into()], "Hades"));
        // The same title in another spelling is stored once
        assert_eq!(normalize_hidden(vec![" Ünï  Cödé ".into(), "ünï cödé".into()]), ["Ünï Cödé"]);
    }

    #[test]
    fn a_failed_wishlist_store_keeps_its_last_good_rows() {
        let gog = |id: &str| WishItem { store: "gog".into(), id: id.into(), name: id.into(), ..Default::default() };
        let offer = crate::sources::Cheapest { store: "X".into(), price: 1.0, url: String::new() };
        let prev = super::Snapshot { wishlist: vec![WishItem { cheapest: Some(offer), ..gog("1") }, gog("2")], ..Default::default() };
        let mut errors = HashMap::new();
        let rows = keep_or_fail(Err("boom".into()), "gog", &prev, &mut errors);
        assert_eq!(rows.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), ["1", "2"]);
        assert!(rows.iter().all(|w| w.cheapest.is_none()), "a restored row must not keep a stale offer");
        assert_eq!(errors.get("gog").map(String::as_str), Some("boom"));
        // A store that answered replaces its rows
        let mut errors = HashMap::new();
        let rows = keep_or_fail(Ok(vec![gog("3")]), "gog", &prev, &mut errors);
        assert_eq!(rows.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), ["3"]);
        assert!(errors.is_empty());
        // Only stores that answered notify: a failed store's restored rows are left out
        let steam = WishItem { store: "steam".into(), id: "9".into(), ..Default::default() };
        let errors = HashMap::from([("gog".to_string(), "boom".to_string())]);
        let rows = answered_rows(&[gog("1"), steam], &errors);
        assert_eq!(rows.iter().map(|w| w.store.as_str()).collect::<Vec<_>>(), ["steam"]);
    }

    #[test]
    fn a_missing_price_does_not_restart_a_wishlist_sale() {
        let mut seen = HashSet::new();
        let sale = [wish("10", "Hades", Some(30))];
        remember_wishlist(&mut seen, &sale, 20);
        remember_wishlist(&mut seen, &[wish("10", "Hades", None)], 20);
        assert!(fresh_wishlist(&sale, &seen, &[], 20).is_empty());
        remember_wishlist(&mut seen, &[wish("10", "Hades", Some(0))], 20);
        assert_eq!(fresh_wishlist(&sale, &seen, &[], 20).len(), 1);
    }

    #[test]
    fn a_wishlist_sale_is_forgotten_below_five_percent() {
        let mut seen = HashSet::new();
        let items = vec![wish("10", "Hades", Some(30))];
        remember_wishlist(&mut seen, &items, 20);
        assert!(seen.contains("steam:10"));
        // Still at 5%: remembered
        let items = vec![wish("10", "Hades", Some(5))];
        remember_wishlist(&mut seen, &items, 20);
        assert!(seen.contains("steam:10"));
        // Under 5%: forgotten, so a later sale notifies again
        let items = vec![wish("10", "Hades", Some(4))];
        remember_wishlist(&mut seen, &items, 20);
        assert!(!seen.contains("steam:10"));
    }

    #[test]
    fn several_price_target_hits_share_one_notice() {
        let item = |id: &str| WishItem { store: "steam".into(), id: id.into(), name: format!("Game {id}"),
            price_info: Some(Price { fin: 5.0, currency: Some("USD".into()), ..Default::default() }), ..Default::default() };
        let items: Vec<WishItem> = (0..5).map(|i| item(&i.to_string())).collect();
        let targets: HashMap<String, f64> = items.iter().map(|w| (sale_key(w), 10.0)).collect();
        let (hits, _) = target_hits(&items, &targets, &HashMap::new(), &[], &HashSet::new());
        let n = target_notice(&hits).unwrap();
        assert_eq!(n.title, "5 wishlist games under your target");
        assert_eq!(n.body, "Game 0, Game 1, Game 2, Game 3…");
    }

    fn test_state(db: Db) -> super::AppState {
        let path = std::env::temp_dir().join(format!("dealdrop-test-{}-{:?}.json", std::process::id(), std::thread::current().id()));
        super::AppState::from_config(path, Ok(db))
    }

    #[test]
    fn settings_report_a_failed_write_immediately() {
        let mut st = test_state(Db::default());
        let dir = std::env::temp_dir().join(format!("dealdrop-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let blocker = dir.join("blocker");
        std::fs::write(&blocker, "file").unwrap();
        st.path = blocker.join("config.json");
        let settings = Settings { onboarded: true, check_interval: 240, ..Default::default() };
        let result = super::apply_settings(&st, settings.clone());
        assert!(result.is_err());
        assert!(st.read(|d| !d.settings.onboarded && d.settings.check_interval == 240));
        st.path = dir.join("config.json");
        super::apply_settings(&st, settings).unwrap();
        assert!(load_db(&st.path).unwrap().settings.onboarded);
        // A theme save started before Finish succeeded may arrive after it.
        super::apply_settings(&st, Settings::default()).unwrap();
        assert!(load_db(&st.path).unwrap().settings.onboarded);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failed_config_write_is_reported_and_the_next_good_one_clears_it() {
        let dir = std::env::temp_dir().join(format!("dealdrop-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let blocker = dir.join("blocker");
        std::fs::write(&blocker, "a file where the config folder should be").unwrap();
        let mut st = test_state(Db::default());
        st.path = blocker.join("config.json");
        assert!(super::write_config(&st.path, "{}").is_err());
        let db = Db { steam_id: Some("1".into()), ..Default::default() };
        st.save(&db);
        let why = st.save_error.lock().unwrap().clone().unwrap();
        assert!(why.contains("config.json") && why.contains("couldn't be written"), "{why}");
        st.path = dir.join("ok").join("config.json");
        st.save(&db);
        assert!(st.save_error.lock().unwrap().is_none());
        assert!(std::fs::read_to_string(&st.path).unwrap().contains("\"1\""));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn an_unchanged_config_is_not_rewritten() {
        use std::os::unix::fs::PermissionsExt;
        // L5: the several edits per poll must not each fsync the whole config. After the first
        // write, a read-only config dir makes any further write fail — a no-op edit must not
        // even try (no save_error), a changed one must (and fail here).
        let dir = std::env::temp_dir().join(format!("dealdrop-nosave-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut st = test_state(Db::default());
        st.path = dir.join("config.json");
        let db = Db::default();
        st.save(&db); // first write
        assert!(st.save_error.lock().unwrap().is_none());
        assert!(st.path.exists());
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let writable = std::fs::write(dir.join("probe"), "").is_ok(); // root ignores the mode: nothing to test
        if !writable {
            st.save(&db); // nothing changed: no write attempted
            assert!(st.save_error.lock().unwrap().is_none(), "a no-op save must not rewrite the config");
            let changed = Db { primed: true, ..Default::default() }; // changed: the write is attempted (and fails here)
            st.save(&changed);
            assert!(st.save_error.lock().unwrap().is_some());
        }
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn signing_in_to_steam_forgets_only_the_steam_sales() {
        let mut db = Db { seen_sale_ids: ["steam:1", "gog:2", "epic:3"].map(String::from).into(), ..Default::default() };
        super::steam_signed_in(&mut db, "76561198000000000".into(), "Ann".into(), None);
        assert_eq!(db.steam_id.as_deref(), Some("76561198000000000"));
        let mut left: Vec<_> = db.seen_sale_ids.iter().cloned().collect();
        left.sort();
        assert_eq!(left, ["epic:3", "gog:2"]);
    }

    #[test]
    fn logging_out_of_an_unknown_store_changes_nothing() {
        let tokens = || Some(Tokens { name: "Ann".into(), ..Default::default() });
        let mut db = Db { epic: tokens(), gog: tokens(), seen_sale_ids: ["epic:3", "gog:2"].map(String::from).into(), ..Default::default() };
        super::signed_out(&mut db, "origin");
        assert!(db.epic.is_some() && db.gog.is_some() && db.seen_sale_ids.len() == 2);
        super::signed_out(&mut db, "epic");
        assert!(db.epic.is_none() && db.gog.is_some() && db.seen_sale_ids.len() == 1);
    }

    #[test]
    fn a_stale_poll_does_not_re_mark_sales_after_an_account_change() {
        let st = test_state(Db { steam_id: Some("1".into()), seen_sale_ids: ["steam:9".into()].into(), ..Default::default() });
        let generation = st.account_generation.load(Ordering::SeqCst);
        let items = [wish("1", "Hades", Some(50))];
        // The account changes while the poll is still fetching.
        st.edit(|d| { super::signed_out(d, "steam"); st.account_generation.fetch_add(1, Ordering::SeqCst); });
        // Its remember step lands afterwards: the new account must not inherit the old account's sale keys.
        assert!(st.edit_at(Some(generation), |d| remember_wishlist(&mut d.seen_sale_ids, &items, 20)).is_none());
        assert!(st.read(|d| d.seen_sale_ids.is_empty()));
        let _ = std::fs::remove_file(&st.path);
    }

    #[test]
    fn a_stale_poll_does_not_fire_price_targets_after_an_account_change() {
        let st = test_state(Db {
            steam_id: Some("1".into()),
            settings: Settings { price_targets: HashMap::from([("steam:1".to_string(), 10.0)]), ..Default::default() },
            ..Default::default()
        });
        let generation = st.account_generation.load(Ordering::SeqCst);
        let mut item = wish("1", "Hades", Some(50));
        item.price_info.as_mut().unwrap().fin = 5.0;
        item.price_info.as_mut().unwrap().currency = Some("USD".into());
        let items = [item];
        // The account changes while the poll is still fetching.
        st.edit(|d| { super::signed_out(d, "steam"); st.account_generation.fetch_add(1, Ordering::SeqCst); });
        // Its target step lands afterwards (what notify_targets runs): nothing is recorded or notified.
        assert!(st.edit_at(Some(generation), |d| super::record_targets(d, &items, &HashSet::new())).is_none());
        assert!(st.read(|d| d.fired_targets.is_empty()));
        // A current poll still fires and records the same hit, so the setup above really is a hit.
        let now = st.account_generation.load(Ordering::SeqCst);
        assert!(st.edit_at(Some(now), |d| super::record_targets(d, &items, &HashSet::new())).flatten().is_some());
        assert!(st.read(|d| !d.fired_targets.is_empty()));
        let _ = std::fs::remove_file(&st.path);
    }

    #[test]
    fn a_single_off_poll_mid_sale_does_not_end_the_sale() {
        // U-b: one off poll (spotlight rotated) keeps last_sale_key, so the next on poll is not a
        // new sale and doesn't notify again.
        let (k, n) = super::sale_key_after_poll(true, "autumn", None, 0);
        assert_eq!((k.as_deref(), n), (Some("autumn"), 0));
        let (k, n) = super::sale_key_after_poll(false, "steam-sale", k, n);
        assert_eq!((k.as_deref(), n), (Some("autumn"), 1));
        let (k, n) = super::sale_key_after_poll(true, "steam-sale", k, n); // banner back: same sale
        assert_eq!((k.as_deref(), n), (Some("autumn"), 0));
        assert!(!super::is_new_sale(k.as_deref(), "steam-sale"));
        // two consecutive off polls end it: the next sale (even the same key next year) is new
        let (k, n) = super::sale_key_after_poll(false, "steam-sale", k, n);
        let (k, n) = super::sale_key_after_poll(false, "steam-sale", k, n);
        assert_eq!((k.as_deref(), n), (None, 2));
        assert!(super::is_new_sale(k.as_deref(), "autumn"));
        // a themed key always overwrites; a generic one doesn't overwrite a themed one
        let (k, _) = super::sale_key_after_poll(true, "winter", Some("autumn".into()), 0);
        assert_eq!(k.as_deref(), Some("winter"));
        let (k, _) = super::sale_key_after_poll(true, "steam-sale", Some("winter".into()), 0);
        assert_eq!(k.as_deref(), Some("winter"));
        let (k, _) = super::sale_key_after_poll(true, "steam-sale", None, 0);
        assert_eq!(k.as_deref(), Some("steam-sale"));
    }

    #[test]
    fn a_rotated_sale_banner_text_is_still_the_same_sale() {
        let sale = |key: &str, name: &str| LiveSale { key: key.into(), name: name.into(), url: None };
        let key = super::live_sale_key;
        assert_eq!(key(Some(&sale("summer", "Steam Summer Sale"))), key(Some(&sale("summer", "Summer Sale: up to 90% off"))));
        assert_ne!(key(Some(&sale("summer", "Summer Sale"))), key(Some(&sale("winter", "Winter Sale"))));
        assert_eq!(key(None), "steam-sale"); // a sale with no themed banner
        // Generic first, then the themed banner (or back): still one sale, one notification.
        assert!(super::is_new_sale(None, "steam-sale"));
        assert!(!super::is_new_sale(Some("steam-sale"), "autumn"));
        assert!(!super::is_new_sale(Some("autumn"), "steam-sale"));
        assert!(!super::is_new_sale(Some("autumn"), "autumn"));
        assert!(super::is_new_sale(Some("autumn"), "winter"));
        assert!(!super::is_new_sale(Some("winter"), "winter@2026-12-17")); // old config, same sale
        assert!(super::is_new_sale(Some("winter@2025-12-18"), "winter@2026-12-17"));
        let (last, _) = super::sale_key_after_poll(true, "winter", Some("winter@2025-12-18".into()), 0);
        assert_eq!(last.as_deref(), Some("winter@2025-12-18"));
        assert!(super::is_new_sale(last.as_deref(), "winter@2026-12-17"));
        assert!(!super::is_new_sale(Some("winter@2026-12-17"), "winter@2026-12-17"));
    }

    #[test]
    fn account_profile_urls_point_at_the_stores_own_pages() {
        let db = Db {
            steam_profile: Some(SteamProfile { steam_id: "76561197960287930".into(), name: "Bob".into(), avatar: None }),
            gog: Some(Tokens { name: "Geralt".into(), ..Default::default() }),
            epic: Some(Tokens { name: "EpicPerson".into(), ..Default::default() }),
            ..Default::default()
        };
        let acc = accounts(&test_state(db));
        assert_eq!(acc.steam.as_ref().unwrap().profile_url.as_deref(), Some("https://steamcommunity.com/profiles/76561197960287930"));
        assert_eq!(acc.gog.as_ref().unwrap().profile_url.as_deref(), Some("https://www.gog.com/u/Geralt"));
        // Epic has no public profile page
        assert_eq!(acc.epic.as_ref().unwrap().profile_url.as_deref(), Some("https://www.epicgames.com/account/personal"));
        // A name with a space is escaped into the URL
        let db = Db { gog: Some(Tokens { name: "Ann Marie".into(), ..Default::default() }), ..Default::default() };
        assert_eq!(accounts(&test_state(db)).gog.unwrap().profile_url.as_deref(), Some("https://www.gog.com/u/Ann%20Marie"));
        // A name can't move the link off GOG's profile path (it is one path segment)
        for name in ["//evil.example", "https://evil.example/x", "../../account", "a?b#c"] {
            let db = Db { gog: Some(Tokens { name: name.into(), ..Default::default() }), ..Default::default() };
            let url = url::Url::parse(&accounts(&test_state(db)).gog.unwrap().profile_url.unwrap()).unwrap();
            assert_eq!(url.host_str(), Some("www.gog.com"), "{name}");
            assert_eq!(url.path_segments().unwrap().count(), 2, "{name}: {url}");
            assert!(url.path().starts_with("/u/") && url.query().is_none() && url.fragment().is_none(), "{name}: {url}");
        }
        // No accounts: no rows
        let acc = accounts(&test_state(Db::default()));
        assert!(acc.steam.is_none() && acc.gog.is_none() && acc.epic.is_none());
    }

    #[test]
    fn a_refresh_token_belongs_to_the_slot_that_holds_it() {
        let db = Db {
            gog: Some(Tokens { refresh_token: "gog-refresh".into(), ..Default::default() }),
            epic: Some(Tokens { refresh_token: "epic-refresh".into(), ..Default::default() }),
            ..Default::default()
        };
        let st = test_state(db);
        assert!(same_refresh(&st, true, "gog-refresh"));
        assert!(!same_refresh(&st, true, "epic-refresh"));
        assert!(same_refresh(&st, false, "epic-refresh"));
        assert!(!same_refresh(&st, false, "gog-refresh"));
    }

    #[test]
    fn the_config_file_keeps_the_old_key_names() {
        let db: Db = serde_json::from_value(serde_json::json!({
            "steamId": "76561197960287930",
            "seenFreeIds": ["steam-1"],
            "seenSaleIds": ["steam:2"],
            "seenDealIds": ["deal-3"],
            "firedTargets": {"steam:2": 10.0},
            "settings": {"priceTargets": {"steam:2": 12.0}, "hidden": ["Hades"]},
            "primed": true,
            "primedSources": ["epic", "steam-fw"],
            "csAppids": {"620": {"tier": "36", "at": 1000}},
        })).unwrap();
        assert_eq!(db.steam_id.as_deref(), Some("76561197960287930"));
        assert!(db.seen_free_ids.contains("steam-1") && db.seen_sale_ids.contains("steam:2") && db.seen_deal_ids.contains("deal-3"));
        assert_eq!(db.fired_targets.get("steam:2"), Some(&10.0));
        assert_eq!(db.settings.price_targets.get("steam:2"), Some(&12.0));
        assert_eq!(db.settings.hidden, ["Hades"]);
        assert!(db.primed);
        assert_eq!(db.primed_sources, HashSet::from(["epic".to_string(), "steam-fw".to_string()]));
        assert_eq!(db.cs_appids.get("620").map(|e| (e.tier.as_deref(), e.at)), Some((Some("36"), 1000)));
        // An old config without the newer keys still loads
        let db: Db = serde_json::from_value(serde_json::json!({"steamId": "1"})).unwrap();
        assert!(db.seen_free_ids.is_empty() && db.fired_targets.is_empty() && !db.primed
            && db.primed_sources.is_empty() && db.cs_appids.is_empty() && db.cs_titles.is_empty());
    }

    #[test]
    fn calendar_math_is_exact_across_leap_years_and_centuries() {
        let leap = |y: i64| y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
        let len = |y: i64, m: u32| match m { 2 => if leap(y) { 29 } else { 28 }, 4 | 6 | 9 | 11 => 30, _ => 31 };
        // Walk every day from 1895 to 2405 (covers 1900, 2000, 2100, 2200, 2300 and 2400): each step is the next calendar day.
        let (mut y, mut m, mut d) = (1895i64, 1u32, 1u32);
        let mut z = days_from_civil((y, m, d));
        while y < 2405 {
            z += 1;
            if d == len(y, m) { d = 1; if m == 12 { m = 1; y += 1 } else { m += 1 } } else { d += 1 }
            assert_eq!(days_from_civil((y, m, d)), z, "{y}-{m}-{d}");
        }
        assert_eq!(days_from_civil((1970, 1, 1)), 0);
        assert_eq!(days_from_civil((1969, 12, 31)), -1);
        assert_eq!(days_from_civil((2000, 3, 1)) - days_from_civil((2000, 2, 28)), 2); // 2000 has a Feb 29
        assert_eq!(days_from_civil((2100, 3, 1)) - days_from_civil((2100, 2, 28)), 1); // 2100 does not
    }

    #[test]
    fn every_sale_gets_exactly_one_heads_up_day() {
        for s in SALES {
            let start = days_from_civil(super::ymd(s.start));
            assert!(days_from_civil(super::ymd(s.end)) > start, "{} ends before it starts", s.start);
            let tomorrow_of = |offset: i64| sale_starting_tomorrow(start + offset).map(|x| x.start);
            assert_eq!(tomorrow_of(-1), Some(s.start), "the day before {}", s.start);
            assert_eq!([tomorrow_of(-2), tomorrow_of(0), tomorrow_of(1)], [None, None, None], "{}", s.start);
        }
        // dates around a year end and a leap day never match by accident
        assert!(sale_starting_tomorrow(days_from_civil((2026, 12, 31))).is_none() && sale_starting_tomorrow(days_from_civil((2028, 2, 29))).is_none());
        assert_eq!(super::ymd("garbage"), (0, 0, 0));
        assert_eq!(super::sale_soon_notice(&super::Sale { name: "X", start: "bad", end: "bad", est: false }).1, "Jan 0 – Jan 0. Time to check your wishlist.");
    }

    #[test]
    fn notification_cuts_break_ties_downward_and_survive_extremes() {
        assert_eq!(clamp_cut(15, &[10, 20, 30, 50, 75]), 10); // 15 is 5 from both 10 and 20
        assert_eq!(clamp_cut(40, &[10, 20, 30, 50, 75]), 30);
        assert_eq!(clamp_cut(u32::MAX, &[10, 20, 30, 50, 75]), 75);
        assert_eq!(clamp_cut(0, &[50, 60, 75, 85, 90]), 50);
        assert_eq!(clamp_cut(80, &[50, 60, 75, 85, 90]), 75);
    }

    #[test]
    fn price_targets_round_to_cents_at_the_limits() {
        let kept = |v: f64| normalize_targets(HashMap::from([("steam:a".to_string(), v)])).get("steam:a").copied();
        assert_eq!(kept(0.004), None); // rounds to $0.00
        assert_eq!(kept(0.005), Some(0.01));
        assert_eq!(kept(0.01), Some(0.01));
        assert_eq!(kept(10_000.0), Some(10_000.0));
        assert_eq!(kept(10_000.004), Some(10_000.0));
        assert_eq!(kept(10_000.01), None);
        assert_eq!(kept(1e300), None); // v * 100 overflows to inf
        assert_eq!(kept(f64::NEG_INFINITY), None);
        assert_eq!(kept(-0.0), None);
        let k = |key: &str| normalize_targets(HashMap::from([(key.to_string(), 5.0)])).len();
        assert_eq!((k("steam:1"), k(&format!("steam:{}", "9".repeat(194))), k(&format!("steam:{}", "9".repeat(195))), k("")), (1, 1, 0, 0));
    }

    #[test]
    fn a_price_that_is_not_a_number_never_hits_a_target() {
        let item = |fin: f64| WishItem { store: "steam".into(), id: "a".into(), name: "A".into(),
            price_info: Some(Price { fin, currency: Some("USD".into()), ..Default::default() }), ..Default::default() };
        let targets = HashMap::from([("steam:a".to_string(), 10.0)]);
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let items = [item(bad)];
            let (hits, fired) = target_hits(&items, &targets, &HashMap::new(), &[], &HashSet::new());
            assert!(hits.is_empty() && fired.is_empty(), "{bad}");
        }
    }

    #[test]
    fn an_edited_config_cannot_turn_notification_cuts_into_zero() {
        // wishlistMinCut 0 listed every wishlist row (priced or not) as "on sale", and a priceless one panicked the notice
        let dir = std::env::temp_dir().join(format!("dealdrop-cuts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        std::fs::write(&path, r#"{"settings":{"wishlistMinCut":0,"bigDealMinCut":3,"checkInterval":0}}"#).unwrap();
        let s = load_db(&path).unwrap().settings;
        assert_eq!((s.wishlist_min_cut, s.big_deal_min_cut), (10, 50));
        std::fs::write(&path, r#"{"settings":{"wishlistMinCut":30,"bigDealMinCut":85}}"#).unwrap();
        let s = load_db(&path).unwrap().settings;
        assert_eq!((s.wishlist_min_cut, s.big_deal_min_cut), (30, 85));
        assert_eq!(load_db(&dir.join("missing.json")).unwrap().settings.wishlist_min_cut, 20);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn symbol_only_titles_are_not_each_others_duplicates() {
        let free = |id: &str, title: &str| Free { id: id.into(), title: title.into(), kind: "free".into(), ..Default::default() };
        let out = dedupe_free(vec![free("a", "???"), free("b", "★★★"), free("c", "???"), free("d", "Привет!"), free("e", "привет")]);
        assert_eq!(out.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["a", "b", "d"]);
    }

    #[test]
    fn first_poll_priming_covers_every_state() {
        // every legacy state (primed / seen ids) counts as seeded and notifies, whatever the
        // sources did this poll; a fresh install seeds per source (see first_run_seeding_is_per_source)
        let src = [("epic", true), ("steam", false), ("steam-ftk", true), ("gamerpower", false), ("steam-fw", false)];
        for (primed, seen_empty) in [(false, false), (true, true), (true, false)] {
            let legacy = primed || !seen_empty;
            let (seed, games, weekends) = priming_plan(legacy, &HashSet::new(), &src);
            if legacy {
                assert!(seed.is_empty() && games && weekends, "{primed} {seen_empty}");
            } else {
                assert_eq!(seed, vec!["epic", "steam-ftk"]);
                assert!(!games && !weekends, "{primed} {seen_empty}");
            }
        }
    }

    #[test]
    fn a_hand_edited_check_interval_is_clamped_to_five_minutes_through_a_day() {
        let snapped = |m| { let mut s = Settings { check_interval: m, ..Default::default() }; super::snap_cuts(&mut s); s.check_interval };
        assert_eq!([0, 1, 5, 15, 60, 240, 720, 1440].map(snapped), [5, 5, 5, 15, 60, 240, 720, 1440]);
        assert_eq!(snapped(1441), 1440);
        assert_eq!(snapped(u64::MAX), 1440);
    }

    #[test]
    fn seen_sale_and_deal_histories_are_bounded_to_the_current_lists() {
        // L4: a sale key of a wishlist game that was removed (or bought) while on sale is
        // dropped; a failed store's keys survive (fresh start: no restored rows).
        let w = |id: &str| WishItem { store: "steam".into(), id: id.into(), name: id.into(), ..Default::default() };
        let mut seen = HashSet::from(["steam:1".to_string(), "steam:gone".into(), "gog:9".into()]);
        prune_sale_keys(&mut seen, &[w("1")], &HashMap::new());
        assert_eq!(seen, HashSet::from(["steam:1".to_string(), "gog:9".to_string()])); // gog listed no rows: kept
        let mut seen = HashSet::from(["steam:1".to_string(), "gog:9".into()]);
        let errors = HashMap::from([("gog".to_string(), "HTTP 500".to_string())]);
        prune_sale_keys(&mut seen, &[w("1")], &errors);
        assert_eq!(seen, HashSet::from(["steam:1".to_string(), "gog:9".to_string()]));
        // an empty OK answer (private Steam wishlist or game details, flaky empty reply) is not an
        // empty wishlist: the keys of a store that listed no rows survive, a listing store still prunes
        let gog = WishItem { store: "gog".into(), id: "3".into(), name: "3".into(), ..Default::default() };
        let mut seen: HashSet<String> = ["steam:1".into(), "gog:2".into()].into();
        prune_sale_keys(&mut seen, &[gog], &HashMap::new());
        assert_eq!(seen, HashSet::from(["steam:1".to_string()]));
        // a deal that left the top 60 while still discounted is forgotten; a current one stays
        let d = |id: &str, cut| Deal { id: id.into(), title: id.into(), cut, ..Default::default() };
        let mut seen = HashSet::from(["a".to_string(), "gone".into()]);
        prune_deal_ids(&mut seen, &[d("a", 90), d("b", 80)]);
        assert_eq!(seen, HashSet::from(["a".to_string()]));
    }

    #[test]
    fn an_empty_ok_deals_list_does_not_forget_the_seen_deals() {
        // A flaky `[]` with status 200 is not an empty top list: pruning to it would forget every
        // seen deal, and the next real list would notify them all again (a false alert burst).
        let d = |id: &str, cut| Deal { id: id.into(), title: id.into(), cut, ..Default::default() };
        let mut seen: HashSet<String> = ["a".to_string(), "b".into()].into();
        prune_deal_ids(&mut seen, &[]);
        assert_eq!(seen.len(), 2, "an empty OK answer keeps the history: {seen:?}");
        // a non-empty list still prunes (a deal that left the top 60 is forgotten)
        prune_deal_ids(&mut seen, &[d("a", 90)]);
        assert_eq!(seen, HashSet::from(["a".to_string()]));
        // and fresh_big_deals on the next real list does not re-notify the surviving seen deal
        assert_eq!(fresh_big_deals(&[d("a", 90), d("c", 95)], &seen, &[], 50).iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["c"]);
    }

    #[test]
    fn big_deal_hysteresis_boundaries() {
        let deal = |id: &str, cut| Deal { id: id.into(), title: id.into(), cut, ..Default::default() };
        let deals = [deal("at", 75), deal("under", 74), deal("edge", 60), deal("below", 59)];
        assert_eq!(fresh_big_deals(&deals, &HashSet::new(), &[], 75).iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["at"]);
        let mut seen: HashSet<String> = ["at", "under", "edge", "below"].map(String::from).into();
        remember_big_deals(&mut seen, &deals, 75);
        // a deal that fell 15 points under the cut is forgotten; 14 under is not, so it can't flap
        assert!(seen.contains("at") && seen.contains("under") && seen.contains("edge") && !seen.contains("below"));
        let mut seen = HashSet::new();
        remember_big_deals(&mut seen, &[deal("x", 0)], 10); // cut < 15: saturating_sub, no underflow
        assert!(seen.is_empty());
    }

    #[test]
    fn a_wishlist_sale_is_remembered_at_the_cut_and_forgotten_under_five() {
        let mut seen = HashSet::new();
        let list = |off| vec![wish("1", "A", Some(off))];
        remember_wishlist(&mut seen, &list(20), 20);
        assert!(seen.contains("steam:1"));
        remember_wishlist(&mut seen, &list(5), 20);
        assert!(seen.contains("steam:1")); // exactly 5%: still the same sale
        assert!(fresh_wishlist(&list(30), &seen, &[], 20).is_empty());
        remember_wishlist(&mut seen, &list(4), 20);
        assert!(!seen.contains("steam:1"));
        assert_eq!(fresh_wishlist(&list(20), &seen, &[], 20).len(), 1); // at the cut counts
        assert!(fresh_wishlist(&list(19), &seen, &[], 20).is_empty());
        remember_wishlist(&mut seen, &[WishItem { store: "steam".into(), id: "2".into(), ..Default::default() }], 20); // no price: not recorded
        assert!(seen.is_empty());
    }

    #[test]
    fn a_cheaper_offer_is_carried_only_while_the_store_price_and_currency_are_unchanged() {
        use super::Cheapest;
        let item = |fin: f64, cur: &str| WishItem { store: "steam".into(), id: "1".into(),
            price_info: Some(Price { fin, currency: Some(cur.into()), ..Default::default() }), ..Default::default() };
        let mut old = item(20.0, "USD");
        old.cheapest = Some(Cheapest { store: "GMG".into(), price: 9.0, url: "u".into() });
        old.lowest = Some(7.0);
        let carried = |now: WishItem, unanswered: &[usize]| { let mut v = vec![now]; carry_cheapest(&mut v, std::slice::from_ref(&old), unanswered); v.remove(0) };
        assert!(carried(item(20.0, "USD"), &[0]).cheapest.is_some());
        assert!(carried(item(20.0, "EUR"), &[0]).cheapest.is_none());
        assert!(carried(item(20.01, "USD"), &[0]).cheapest.is_none());
        assert!(carried(item(20.0, "USD"), &[]).cheapest.is_none()); // answered by CheapShark this poll: nothing carried
        let mut fresh = item(20.0, "USD");
        fresh.cheapest = Some(Cheapest { price: 12.0, ..Default::default() });
        assert_eq!(carried(fresh.clone(), &[0]).cheapest.unwrap().price, 9.0);
        assert_eq!(carried(fresh.clone(), &[]).cheapest.unwrap().price, 12.0);
        fresh.lowest = Some(5.0);
        assert_eq!(carried(fresh, &[0]).lowest, Some(5.0)); // a new lowest wins over the old one
        let mut other = item(20.0, "USD");
        other.id = "2".into();
        assert!(carried(other, &[0]).cheapest.is_none()); // a different game
    }

    #[test]
    fn lowest_ever_survives_a_failed_games_batch_on_an_answered_item() {
        let item = || WishItem { store: "steam".into(), id: "1".into(),
            price_info: Some(Price { fin: 10.0, discount: 50, currency: Some("USD".into()), ..Default::default() }), ..Default::default() };
        let mut old = item();
        old.lowest = Some(7.0);
        // its steamAppID lookup answered (nobody cheaper), but the `games?ids=` batch failed: no lowest this poll
        let mut now = vec![item()];
        carry_cheapest(&mut now, std::slice::from_ref(&old), &[]);
        assert_eq!(now[0].lowest, Some(7.0));
        assert!(now[0].cheapest.is_none()); // answered: no offer brought back, so its price target is untouched
    }

    #[test]
    fn hot_deal_keeps_lowest_ever_through_a_failed_games_batch_while_its_price_is_unchanged() {
        let deal = |id: &str, price, lowest| Deal { id: id.into(), price, lowest, ..Default::default() };
        let prev = [deal("a", 5.0, Some(4.0)), deal("b", 5.0, Some(4.0)), deal("c", 5.0, Some(4.0))];
        let mut now = [deal("a", 5.0, None), deal("b", 6.0, None), deal("c", 5.0, Some(3.0)), deal("d", 5.0, None)];
        carry_deal_lowest(&mut now, &prev);
        assert_eq!(now.map(|d| d.lowest), [Some(4.0), None, Some(3.0), None]); // carried, price moved, fresh wins, new deal
        // one dealID listed twice at different prices: each price keeps its own carried lowest
        let dup = [deal("a", 5.0, Some(4.0)), deal("a", 7.0, Some(6.0))];
        let mut now = [deal("a", 7.0, None), deal("a", 5.0, None)];
        carry_deal_lowest(&mut now, &dup);
        assert_eq!(now.map(|d| d.lowest), [Some(6.0), Some(4.0)]);
    }

    #[test]
    fn a_carried_offer_needs_an_unanswered_row_and_an_unchanged_own_price() {
        use super::Cheapest;
        let offer = Cheapest { store: "GMG".into(), price: 9.996, url: String::new() };
        let mut old = vec![wish("1", "A", Some(0))];
        old[0].cheapest = Some(offer.clone());
        old[0].price_info.as_mut().unwrap().fin = 10.0;
        let now_at = |fin: f64| { let mut w = vec![wish("1", "A", Some(0))]; w[0].price_info.as_mut().unwrap().fin = fin; w };
        // unanswered this poll, own price unchanged: the last offer is carried
        let mut now = now_at(10.0);
        carry_cheapest(&mut now, &old, &[0]);
        assert_eq!(now[0].cheapest.as_ref().map(|c| c.price), Some(9.996));
        // own price moved: no carry (the store's own price is fresh, an old offer must not outlive it)
        let mut now = now_at(12.0);
        carry_cheapest(&mut now, &old, &[0]);
        assert!(now[0].cheapest.is_none());
        // answered this poll: the fresh (empty) offer wins, nothing is carried
        let mut now = now_at(10.0);
        carry_cheapest(&mut now, &old, &[]);
        assert!(now[0].cheapest.is_none());
    }

    #[test]
    fn price_targets_round_to_cents_on_save() {
        let kept = |v: f64| normalize_targets(HashMap::from([("steam:a".to_string(), v)])).get("steam:a").copied();
        assert_eq!(kept(19.999), Some(20.0));
        assert_eq!(kept(0.125), Some(0.13)); // 12.5¢ rounds away from zero
        assert_eq!(kept(2.674), Some(2.67));
    }
}
