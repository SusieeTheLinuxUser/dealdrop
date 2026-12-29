//! Every outbound API call lives here. Each fetcher returns `Result<_, String>`
//! so the poll loop can show *why* a source is empty instead of failing silently.

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

pub type R<T> = Result<T, String>;

const UA: &str = "DealDrop/0.10.6 (+https://github.com/SusieeTheLinuxUser/dealdrop)";
const UA_BROWSER: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36";

// ─── Shapes sent to the UI (camelCase = what renderer/app.js reads) ───────────

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Free {
    pub id: String,
    pub title: String,
    pub source: String,
    pub url: String,
    pub image: Option<String>,
    pub app_id: Option<String>,
    pub end_date: Option<String>,
    /// When an upcoming giveaway turns free (Epic "Coming next" only).
    pub starts: Option<String>,
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Deal {
    pub id: String,
    pub title: String,
    pub shop: String,
    pub url: String,
    pub image: Option<String>,
    pub cut: u32,
    pub price: f64,
    pub regular: f64,
    pub lowest: Option<f64>,
    pub app_id: Option<String>,
    /// Steam review score in percent and its label ("Very Positive"); CheapShark deals only.
    pub rating: Option<u32>,
    pub rating_text: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Price {
    pub discount: u32,
    #[serde(rename = "final")]
    pub fin: f64,
    pub initial: f64,
    pub formatted: Option<String>,
    /// ISO code when known (Steam/Epic are fetched for the US store)
    pub currency: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct WishItem {
    pub store: String, // steam | gog | epic
    pub id: String,
    pub app_id: Option<String>,
    pub name: String,
    pub image: Option<String>,
    pub url: String,
    pub price_info: Option<Price>,
    /// Cheaper offer elsewhere (only set when strictly cheaper than this store's price)
    pub cheapest: Option<Cheapest>,
    /// CheapShark's all-time low (USD)
    pub lowest: Option<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Cheapest {
    pub store: String,
    pub price: f64,
    pub url: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct LiveSale {
    pub key: String, // lunar | spring | summer | halloween | autumn | winter
    pub name: String,
    pub url: Option<String>,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Sales {
    pub steam: Vec<Deal>,
    pub gog: Vec<Deal>,
    pub epic: Vec<Deal>,
}

// ─── HTTP ─────────────────────────────────────────────────────────────────────

pub fn client() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(UA)
            .timeout(Duration::from_secs(25))
            .build()
            .expect("http client")
    })
}

async fn send(req: reqwest::RequestBuilder) -> R<reqwest::Response> {
    // without_url: the wishlist URL carries ?steamid=<id>, and errors reach "Copy error"
    let res = req.send().await.map_err(|e| e.without_url().to_string())?;
    let status = res.status();
    if status.is_success() {
        Ok(res)
    } else {
        Err(format!("HTTP {}", status.as_u16()))
    }
}

pub async fn get_json(url: &str) -> R<Value> {
    send(client().get(url)).await?.json().await.map_err(|e| e.without_url().to_string())
}

async fn get_text_browser(url: &str) -> R<String> {
    send(client().get(url).header("User-Agent", UA_BROWSER).header("Accept", "application/json"))
        .await?
        .text()
        .await
        .map_err(|e| e.without_url().to_string())
}

pub async fn get_text(url: &str) -> R<String> {
    send(client().get(url)).await?.text().await.map_err(|e| e.without_url().to_string())
}

// ─── App updates ──────────────────────────────────────────────────────────────

const RELEASES: &str = "https://github.com/SusieeTheLinuxUser/dealdrop/releases";

/// A newer GitHub release that has this platform's file. `bundle` is its `.flatpak` (Linux only).
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Update {
    pub version: String,
    pub page: String,
    #[serde(skip)]
    pub bundle: Option<String>,
    /// This copy can install it itself (the Flatpak); otherwise the UI opens `page`.
    pub can_install: bool,
    /// This copy came from the signed repo: `flatpak update` brings it, so the UI offers no button.
    pub via_repo: bool,
}

/// This platform's release file name for `os`/`arch`
/// (names from scripts/release-linux.sh and .github/workflows/release.yml).
fn asset_for(os: &str, arch: &str, version: &str) -> String {
    if os == "windows" { format!("DealDrop_{version}_x64_en-US.msi") }
    else if os == "macos" { format!("DealDrop_{version}_universal.dmg") }
    else { format!("DealDrop_{version}_{arch}.flatpak") }
}

fn asset(version: &str) -> String {
    asset_for(std::env::consts::OS, std::env::consts::ARCH, version)
}

/// The update to offer for `version` when its file for this platform is attached
/// (`present`: the asset HEAD succeeded). `bundle` is the `.flatpak` on Linux only.
fn update_for(version: String, present: bool) -> Option<Update> {
    if !present { return None; }
    let file = format!("{RELEASES}/download/v{version}/{}", asset(&version));
    Some(Update { page: format!("{RELEASES}/tag/v{version}"), version, bundle: cfg!(target_os = "linux").then_some(file), can_install: false, via_repo: false })
}

/// `releases/latest` redirects to `releases/tag/vX.Y.Z`: that version when it's newer than `current`
/// (compared as numbers). Read from the redirect, not the API, whose 60 requests/hour per IP a shared address can use up.
fn newer_version(final_url: &str, current: &str) -> Option<String> {
    let parse = |s: &str| s.split('.').map(|n| n.parse::<u32>().ok()).collect::<Option<Vec<_>>>();
    let tag = parse(final_url.strip_prefix(&format!("{RELEASES}/tag/v"))?)?;
    (tag.len() == 3 && tag > parse(current)?).then(|| tag.iter().map(u32::to_string).collect::<Vec<_>>().join("."))
}

/// Whether the `/releases/latest` request ended at this repository's tag page. GitHub 302s it
/// there (and 404s when there are no releases), so anything else — a 200 portal page at the
/// requested URL, a redirect to a login page after a repo rename — is an error, not "up to date".
fn release_tag_redirect(releases: &str, final_url: &str) -> bool {
    final_url.starts_with(&format!("{releases}/tag/v"))
}

/// The newer release, once this platform's file is attached (Windows/macOS files follow the Linux one).
pub async fn latest_release() -> R<Option<Update>> {
    let res = send(update_client().head(format!("{RELEASES}/latest"))).await?;
    if !release_tag_redirect(RELEASES, res.url().as_str()) {
        return Err("GitHub did not redirect to a release tag".into());
    }
    let Some(version) = newer_version(res.url().as_str(), env!("CARGO_PKG_VERSION")) else { return Ok(None) };
    let file = format!("{RELEASES}/download/v{version}/{}", asset(&version));
    let status = update_client().head(&file).send().await.map_err(|e| e.without_url().to_string())?.status();
    if status.is_success() { return Ok(update_for(version, true)); }
    if status == reqwest::StatusCode::NOT_FOUND { return Ok(None); }
    Err(format!("HTTP {}", status.as_u16()))
}

/// Hosts the update client may be redirected to: github.com and its release download hosts.
const UPDATE_HOSTS: [&str; 3] = ["github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com"];

fn update_host(url: &reqwest::Url) -> bool {
    url.scheme() == "https" && url.host_str().is_some_and(|h| UPDATE_HOSTS.contains(&h))
}

/// The client for release checks and downloads: like `client()`, but it only follows redirects to `UPDATE_HOSTS`.
fn update_client() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(UA)
            .timeout(Duration::from_secs(25))
            .redirect(reqwest::redirect::Policy::custom(|a| {
                if a.previous().len() >= 10 { a.error("too many redirects") }
                else if update_host(a.url()) { a.follow() }
                else { a.error("redirected away from GitHub") }
            }))
            .build()
            .expect("http client")
    })
}

/// The SHA-256 (lowercase hex) for `file` from a `sha256sum` line: `<64 hex>  <file>` (`*<file>` in binary mode).
fn parse_sha256(text: &str, file: &str) -> Option<String> {
    let mut parts = text.split_whitespace();
    let (hash, name) = (parts.next()?, parts.next()?);
    let ok = parts.next().is_none() && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
        && name.strip_prefix('*').unwrap_or(name) == file;
    ok.then(|| hash.to_ascii_lowercase())
}

/// `Ok` when `bundle` matches the checksum file `sums` published for `file`.
fn verify_sha256(bundle: &[u8], sums: &str, file: &str) -> R<()> {
    use sha2::{Digest, Sha256};
    let want = parse_sha256(sums, file).ok_or("The update's checksum file isn't valid, so it wasn't installed")?;
    let got: String = Sha256::digest(bundle).iter().map(|b| format!("{b:02x}")).collect();
    if got == want { Ok(()) }
    else { Err("The downloaded update doesn't match its checksum, so it wasn't installed. Try again later".into()) }
}

/// A release file and its `<url>.sha256` (published with every release from v0.10.4 on), checked
/// against each other. GitHub redirects both to its download host; 10 minutes instead of the usual 25 s.
pub async fn download(url: &str) -> R<Vec<u8>> {
    let fail = |e: reqwest::Error| if e.is_redirect() { "Download failed: GitHub sent it somewhere other than its own download hosts".to_string() }
        else { format!("Download failed: {}", e.without_url()) };
    let file = url.rsplit('/').next().unwrap_or_default();
    let res = update_client().get(format!("{url}.sha256")).send().await.map_err(fail)?;
    if res.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(format!("The update has no checksum file ({file}.sha256), so it wasn't installed"));
    }
    let sums = res.error_for_status().map_err(fail)?.text().await.map_err(fail)?;
    let res = update_client().get(url).timeout(Duration::from_secs(600)).send().await.map_err(fail)?;
    let bundle = res.error_for_status().map_err(fail)?.bytes().await.map_err(fail)?.to_vec();
    verify_sha256(&bundle, &sums, file)?;
    Ok(bundle)
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).filter(|x| x.is_finite())
}

/// A number or numeric string; 0 for anything else (and for "NaN"/"inf", which `parse` accepts).
fn f(v: &Value) -> f64 {
    num(v).unwrap_or(0.0)
}

/// A price: finite and not negative. `None` when missing or garbled, so a bad row is skipped
/// instead of becoming a $0 one (which would look free and trip price targets).
fn money(v: &Value) -> Option<f64> {
    num(v).filter(|x| *x >= 0.0)
}

/// A string that has some text: an id, title, URL or date that is `""` is as good as missing.
pub fn s(v: &Value) -> Option<String> {
    v.as_str().filter(|x| !x.trim().is_empty()).map(str::to_string)
}

fn unescape(t: &str) -> String {
    static ENTITY: OnceLock<Regex> = OnceLock::new();
    // One pass, so "&amp;lt;" becomes the text "&lt;" and not "<". Unknown entities stay as they are.
    re(r"&(#[xX][0-9a-fA-F]{1,6}|#[0-9]{1,7}|[a-zA-Z]{2,6});", &ENTITY).replace_all(t, |c: &regex::Captures| {
        let e = &c[1];
        let ch = match e.strip_prefix('#') {
            Some(n) => match n.strip_prefix(['x', 'X']) { Some(h) => u32::from_str_radix(h, 16), None => n.parse() }.ok()
                .and_then(char::from_u32).filter(|ch| !ch.is_control()),
            None => match e { "lt" => Some('<'), "gt" => Some('>'), "quot" => Some('"'), "amp" => Some('&'), "apos" => Some('\''),
                "nbsp" => Some(' '), "trade" => Some('™'), "reg" => Some('®'), "copy" => Some('©'), _ => None },
        };
        ch.map_or_else(|| c[0].to_string(), String::from)
    }).into_owned()
}

fn re(pat: &'static str, cell: &'static OnceLock<Regex>) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).expect("regex"))
}

pub fn steam_header(app_id: &str) -> String {
    format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{app_id}/header.jpg")
}

// ─── Steam: storefront ────────────────────────────────────────────────────────

#[derive(Debug)]
pub struct SteamItem {
    pub name: String,
    pub price: Option<Price>,
    pub image: String,
}

/// Name, price and artwork for many appids in ONE request (the endpoint the
/// Steam store itself uses; no key needed). Artwork comes from the asset
/// manifest because newer apps no longer have the legacy /apps/{id}/header.jpg.
pub async fn steam_items(ids: &[String]) -> R<HashMap<String, SteamItem>> {
    use futures::StreamExt;
    // Chunks of 100, 4 at a time: a big wishlist fills in over a few request rounds instead of
    // one request per round (each round's latency used to add up serially).
    let urls: Vec<String> = ids.chunks(100).map(|chunk| {
        let input = json!({
            "ids": chunk.iter().filter_map(|i| i.parse::<u64>().ok()).map(|a| json!({"appid": a})).collect::<Vec<_>>(),
            "context": {"language": "english", "country_code": "US"},
            "data_request": {"include_basic_info": true, "include_assets": true},
        });
        format!(
            "https://api.steampowered.com/IStoreBrowseService/GetItems/v1?input_json={}",
            urlenc(&input.to_string())
        )
    }).collect();
    let mut results = futures::stream::iter(urls)
        .map(|url| async move { get_json(&url).await })
        .buffered(4); // chunk order, 4 at a time
    let mut out = HashMap::new();
    // The first failed chunk fails the call at once, dropping the chunks still in flight.
    while let Some(r) = results.next().await { out.extend(steam_items_chunk(&r?)?); }
    Ok(out)
}

/// One GetItems chunk. An answer with no `store_items` (or none for the requested ids) is an
/// error-shaped 200 reply, not "no details": fail the call, so the wishlist keeps its last good
/// rows instead of showing placeholder "App N" rows with no price. Entries that came back
/// without a name (a removed app) are just skipped by the parser and do not fail the chunk.
fn steam_items_chunk(v: &Value) -> R<HashMap<String, SteamItem>> {
    match v["response"]["store_items"].as_array() {
        Some(a) if !a.is_empty() => Ok(parse_steam_items(v)),
        _ => Err("Steam returned no store items for the requested ids".into()),
    }
}

fn parse_steam_items(v: &Value) -> HashMap<String, SteamItem> {
    let mut out = HashMap::new();
    for it in v["response"]["store_items"].as_array().into_iter().flatten() {
        let id = it["appid"].as_u64().or(it["id"].as_u64()).map(|n| n.to_string());
        let (Some(id), Some(name)) = (id, s(&it["name"])) else { continue };
        let bo = &it["best_purchase_option"];
        // No readable final price: no price at all (a $0 here would look free and trip price targets).
        let price = money(&bo["final_price_in_cents"]).map(|cents| {
            let fin = cents / 100.0;
            let discount = bo["discount_pct"].as_u64().unwrap_or(0).min(100) as u32;
            let initial = if discount == 0 { fin } else {
                money(&bo["original_price_in_cents"]).map(|c| c / 100.0).filter(|o| *o >= fin)
                    .unwrap_or(if discount < 100 { fin / (1.0 - discount as f64 / 100.0) } else { fin })
            };
            let formatted = s(&bo["formatted_final_price"]);
            // The request pins the US store, so a "$" means USD; another symbol in the formatted
            // price means the reply came in that currency — label it, so the USD-only checks
            // (price targets, cheaper-elsewhere) skip the row instead of reading cents as dollars.
            let currency = match formatted.as_deref() {
                Some(f) => {
                    // The currency marker, before or after the digits ("$1.99", "1,99 €",
                    // "199 RUB", "A$ 1.99"): only a bare "$" (or none) means the pinned US store
                    let sym: String = f.chars().filter(|c| !c.is_ascii_digit() && !matches!(c, ',' | '.' | ' ' | '-')).collect::<String>().trim().to_string();
                    if sym.is_empty() || sym == "$" { "USD".into() } else { sym }
                }
                None => "USD".into(),
            };
            Price { discount, fin, initial, formatted, currency: Some(currency) }
            // A $0 final price is only a real giveaway at 100% off. Any other $0 row is garbled:
            // no price, so it neither shows "Free" nor fires a price target at $0.
        }).filter(|p| p.fin > 0.0 || p.discount == 100);
        let a = &it["assets"];
        let image = a["asset_url_format"].as_str()
            .zip(a["header"].as_str().or(a["small_capsule"].as_str()))
            .map(|(fmt, file)| format!("https://shared.akamai.steamstatic.com/store_item_assets/{}", fmt.replace("${FILENAME}", file)))
            .unwrap_or_else(|| steam_header(&id));
        out.insert(id, SteamItem { name, price, image });
    }
    out
}

fn urlenc(t: &str) -> String {
    url::form_urlencoded::byte_serialize(t.as_bytes()).collect()
}

pub async fn featured_categories() -> R<Value> {
    get_json("https://store.steampowered.com/api/featuredcategories/?cc=us&l=en").await.and_then(checked_categories)
}

fn checked_categories(v: Value) -> R<Value> {
    // Steam can omit the spotlight. With no category lists at all, neither
    // sale detection nor the free-weekend list has a usable answer.
    if !v.as_object().is_some_and(|o| o.values().any(|c| c["items"].is_array())) {
        return Err("Steam featured categories reply has no item lists".into());
    }
    // Empty lists are valid. A list of only broken rows cannot establish the
    // first free-weekend baseline, even if a sibling category is empty.
    let items = all_featured_items(&v);
    if !items.is_empty() && !items.iter().any(|row| row.is_object()) {
        return Err("Steam featured categories reply has no readable items".into());
    }
    Ok(v)
}

fn spotlights(fdc: &Value) -> Vec<Value> {
    fdc.as_object()
        .into_iter()
        .flat_map(|o| o.values())
        .filter(|c| c["id"] == "cat_spotlight")
        .flat_map(|c| c["items"].as_array().cloned().unwrap_or_default())
        .collect()
}

/// Every item of every category in a featuredcategories body. The live API no longer has a
/// `cat_spotlight` cluster during major sales, so "Free Weekend" banners are matched wherever
/// Steam puts them now, not only in the spotlight.
fn all_featured_items(fdc: &Value) -> Vec<&Value> {
    fdc.as_object()
        .into_iter()
        .flat_map(|o| o.values())
        .flat_map(|c| c["items"].as_array().into_iter().flatten())
        .collect()
}

/// The themed sale advertised by one of Steam's spotlight banners, if any.
fn sale_from_banners(banners: Vec<Value>) -> Option<LiveSale> {
    static MAJOR: OnceLock<Regex> = OnceLock::new();
    static MAJOR_URL: OnceLock<Regex> = OnceLock::new();
    static KEY: OnceLock<Regex> = OnceLock::new();
    // `\bfall\b`: a publisher banner like "Fallout Day Sale" or "Nightfall Sale" is not the Autumn Sale.
    let major = re(r"(?i)(summer|winter|autumn|\bfall\b|spring|lunar|halloween|seasonal).*sale|sale.*(summer|winter|autumn|\bfall\b|spring|lunar|halloween|seasonal)", &MAJOR);
    let major_url = re(r"(?i)/sale/[^/]*(summer|winter|autumn|spring|lunar|halloween)", &MAJOR_URL);
    let key_re = re(r"(?i)(summer|winter|autumn|\bfall(?:\d+)?\b|spring|lunar|halloween)", &KEY);

    // The first banner that names a season: a "Seasonal Sale" banner without one doesn't hide a later themed one.
    banners.into_iter().find_map(|b| {
        if !(major.is_match(b["name"].as_str().unwrap_or("")) || major_url.is_match(b["url"].as_str().unwrap_or(""))) { return None; }
        let hay = format!("{} {}", b["name"].as_str().unwrap_or(""), b["url"].as_str().unwrap_or(""));
        let key = key_re.find(&hay)?.as_str().to_lowercase();
        Some(LiveSale {
            key: if key.starts_with("fall") { "autumn".into() } else { key },
            name: s(&b["name"]).unwrap_or_else(|| "Steam Sale".into()),
            url: s(&b["url"]),
        })
    })
}

/// Only a themed banner says a sale is on. The number of Specials at 50%+ off does not: Steam had 8 of
/// 10 on an ordinary 12 June 2025, and only 2 to 6 during its 2024 Summer and 2026 Winter Sales.
fn steam_sale_from(fdc: &Value) -> (bool, Option<LiveSale>) {
    let live = sale_from_banners(spotlights(fdc));
    (live.is_some(), live)
}

/// `(sale is on, themed sale)`. `None` when `body` is not a JSON object. A JSON object with
/// the wrong shape is `(false, None)` and does not panic.
#[cfg(test)]
fn read_steam_sale(body: &str) -> Option<(bool, Option<LiveSale>)> {
    let fdc: Value = serde_json::from_str(body).ok()?;
    if !fdc.is_object() { return None; }
    Some(steam_sale_from(&fdc))
}

/// `(sale is on, themed sale)` from a featuredcategories body already fetched this poll, so the
/// sale detection and the free-weekend list share that one request.
pub fn sale_from_featured(fdc: &Value) -> (bool, Option<LiveSale>) { steam_sale_from(fdc) }

pub async fn steam_free_featured() -> R<Vec<Free>> {
    parse_steam_featured(&get_json("https://store.steampowered.com/api/featured/?cc=us&l=en").await?)
}

fn parse_steam_featured(v: &Value) -> R<Vec<Free>> {
    if !v.is_object() { return Err("Steam featured reply is not an object".into()); }
    let capsules = v["large_capsules"].as_array();
    let featured = v["featured_win"].as_array();
    if capsules.is_none() && featured.is_none() {
        return Err("Steam featured reply has no item lists".into());
    }
    let items = capsules.into_iter().flatten().chain(featured.into_iter().flatten());
    Ok(items
        // Prices as numbers or numeric strings: `== 0` on the raw Value would miss "0".
        .filter(|i| num(&i["final_price"]) == Some(0.0) && num(&i["original_price"]).is_some_and(|p| p > 0.0))
        .filter_map(|i| {
            let id = i["id"].as_u64()?.to_string();
            Some(Free {
                id: format!("steam-{id}"),
                title: s(&i["name"])?,
                source: "steam".into(),
                url: format!("https://store.steampowered.com/app/{id}"),
                image: s(&i["large_capsule_image"]),
                app_id: Some(id),
                kind: "free".into(),
                ..Default::default()
            })
        })
        .collect())
}

pub async fn steam_free_weekends() -> R<Vec<Free>> {
    steam_free_weekends_in(&featured_categories().await?).await
}

/// Free weekends from a featuredcategories body fetched this poll (shared with sale detection).
pub async fn steam_free_weekends_in(fdc: &Value) -> R<Vec<Free>> {
    let ids = steam_free_weekend_ids(fdc);
    if ids.is_empty() { return Ok(vec![]) }
    // A failed name lookup fails the whole source (the poll keeps the last good weekend list),
    // so cards and notices always carry a real title.
    let names = steam_items(&ids).await?;
    Ok(free_weekend_cards(ids, &names))
}

/// One card per free-weekend appid. A name that didn't come back gets a unique per-app
/// placeholder, so two weekends at once don't collapse into one card (dedupe is by title).
fn free_weekend_cards(ids: Vec<String>, names: &HashMap<String, SteamItem>) -> Vec<Free> {
    ids.into_iter().map(|id| Free {
        id: format!("steam-fw-{id}"),
        title: names.get(&id).map(|n| n.name.clone()).unwrap_or_else(|| format!("Free weekend (app {id})")),
        source: "steam".into(),
        url: format!("https://store.steampowered.com/app/{id}"),
        image: names.get(&id).map(|n| n.image.clone()).or_else(|| Some(steam_header(&id))),
        app_id: Some(id),
        kind: "weekend".into(),
        ..Default::default()
    }).collect()
}

/// Appids of "Free Weekend" banners (in any category — the spotlight cluster is gone from the live
/// API during sales), plus legacy coming_soon items at 100% off; sorted, unique.
fn steam_free_weekend_ids(fdc: &Value) -> Vec<String> {
    static APP: OnceLock<Regex> = OnceLock::new();
    let app_re = re(r"/app/(\d+)", &APP);
    let mut ids: Vec<String> = all_featured_items(fdc).into_iter()
        .filter(|b| b["name"].as_str().is_some_and(|n| n.to_lowercase().contains("free weekend")))
        .filter_map(|b| app_re.captures(b["url"].as_str()?).map(|c| c[1].to_string()))
        .collect();
    // Legacy shape: coming_soon items at 100% off
    ids.extend(fdc["coming_soon"]["items"].as_array().into_iter().flatten()
        .filter(|i| i["discount_percent"] == 100)
        .filter_map(|i| i["id"].as_u64().map(|n| n.to_string())));
    ids.sort();
    ids.dedup();
    ids
}

/// One `appdetails` body. `Some(true)` when `data.type` is `"dlc"`, `Some(false)`
/// for any other type, `None` when there is no type (`success: false`, bad JSON).
fn appdetails_is_dlc(body: &str) -> Option<bool> {
    let v: Value = serde_json::from_str(body).ok()?;
    let entry = v.as_object()?.values().next()?;
    if entry.get("success").and_then(|s| s.as_bool()) != Some(true) {
        return None;
    }
    let kind = entry.get("data")?.get("type")?.as_str()?;
    Some(kind == "dlc")
}

/// Paid apps at 100% off (`specials=1&maxprice=free`). Rows are HTML inside JSON.
/// Id prefix `steam-ftk-` so a failure restore does not collide with `steam-{appid}`.
pub async fn steam_free_to_keep() -> R<Vec<Free>> {
    let search = get_text("https://store.steampowered.com/search/results/?query&start=0&count=50&specials=1&maxprice=free&infinite=1&cc=us&l=en&json=1").await?;
    let mut out = parse_steam_free_to_keep(&search)?;
    // Search HTML has no app type. Label DLC; a failed or skipped lookup leaves the name as it was.
    // The lookups run 4 at a time and each may use the full 8s timeout, so the labeling pass
    // stops after 12s total (an unlabeled row is the existing fallback).
    let budget_at = tokio::time::Instant::now() + Duration::from_secs(12);
    let ids: Vec<String> = out.iter().filter_map(|i| i.app_id.clone()).take(12).collect();
    use futures::StreamExt;
    let labeled: Vec<(String, bool)> = futures::stream::iter(ids).map(|app_id| async move {
        let left = budget_at.saturating_duration_since(tokio::time::Instant::now());
        if left < Duration::from_millis(200) { return (app_id, false) }
        let url = format!(
            "https://store.steampowered.com/api/appdetails?appids={app_id}&filters=basic&cc=us&l=en"
        );
        let per = left.min(Duration::from_secs(8));
        let Ok(res) = send(client().get(&url).timeout(per)).await else { return (app_id, false) };
        let Ok(Ok(body)) = tokio::time::timeout(per, res.text()).await else { return (app_id, false) };
        (app_id, appdetails_is_dlc(&body) == Some(true))
    }).buffer_unordered(4).collect().await;
    for (app_id, is_dlc) in labeled {
        if is_dlc {
            if let Some(item) = out.iter_mut().find(|i| i.app_id.as_deref() == Some(app_id.as_str())) {
                item.title.push_str(" (DLC)");
            }
        }
    }
    Ok(out)
}

fn parse_steam_free_to_keep(body: &str) -> R<Vec<Free>> {
    static ROW: OnceLock<Regex> = OnceLock::new();
    static TITLE: OnceLock<Regex> = OnceLock::new();
    static DISC: OnceLock<Regex> = OnceLock::new();
    static FINAL: OnceLock<Regex> = OnceLock::new();
    static ORIG: OnceLock<Regex> = OnceLock::new();
    static CAPSULE: OnceLock<Regex> = OnceLock::new();
    // A package/bundle row lists several appids ("200,300"): it still starts its own chunk (so its
    // price cannot leak into the row before) but is skipped: it is not one game's page or price.
    let row = re(r#"data-ds-appid="(\d+)([",])"#, &ROW);
    let title = re(r#"<span class="title">([^<]*)</span>"#, &TITLE);
    let disc = re(r#"data-discount="(\d+)""#, &DISC);
    let fin = re(r#"data-price-final="(\d+)""#, &FINAL);
    let orig = re(r#"discount_original_price">([^<]+)<"#, &ORIG);
    let capsule = re(r#"<img src="([^"]+)""#, &CAPSULE);

    let v: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let html = v["results_html"].as_str().ok_or("no results_html")?;
    let starts: Vec<_> = row.captures_iter(html).map(|c| (c.get(0).unwrap().start(), c[1].to_string(), &c[2] == ",")).collect();
    let mut out = vec![];
    for (n, (at, id, bundle)) in starts.iter().enumerate() {
        if *bundle { continue; }
        let end = starts.get(n + 1).map_or(html.len(), |x| x.0);
        let chunk = &html[*at..end];
        let (Some(t), Some(d), Some(p)) = (title.captures(chunk), disc.captures(chunk), fin.captures(chunk)) else { continue };
        // 100% off a listed original price: drops permanent free-to-play, which has no such pair.
        // The original must be a real price: "$0.00" or "Free" is not a giveaway.
        let original = orig.captures(chunk).and_then(|o| {
            o[1].trim().trim_start_matches('$').replace(',', "").parse::<f64>().ok().filter(|n| n.is_finite() && *n > 0.0)
        });
        if &d[1] != "100" || &p[1] != "0" || original.is_none() { continue; }
        if unescape(t[1].trim()).is_empty() { continue; }
        out.push(Free {
            id: format!("steam-ftk-{id}"),
            title: unescape(t[1].trim()),
            source: "steam".into(),
            url: format!("https://store.steampowered.com/app/{id}"),
            image: capsule.captures(chunk).map(|c| c[1].to_string()),
            app_id: Some(id.clone()),
            kind: "free".into(),
            ..Default::default()
        });
    }
    Ok(out)
}

/// Steam's own "specials" search — the same list the store's Specials page
/// shows. The JSON wraps server-rendered HTML rows, so we pick the fields out.
pub async fn steam_sales() -> R<Vec<Deal>> {
    let search = get_text("https://store.steampowered.com/search/results/?query&start=0&count=50&specials=1&infinite=1&cc=us&l=en&json=1").await?;
    let mut out = parse_steam_sales(&search)?;
    // Replace the tiny search capsules with proper header art where we can
    let ids: Vec<String> = out.iter().filter_map(|d| d.app_id.clone()).collect();
    if let Ok(items) = steam_items(&ids).await {
        for d in &mut out {
            if let Some(i) = d.app_id.as_ref().and_then(|a| items.get(a)) { d.image = Some(i.image.clone()); }
        }
    }
    Ok(out)
}

fn parse_steam_sales(body: &str) -> R<Vec<Deal>> {
    static ROW: OnceLock<Regex> = OnceLock::new();
    static TITLE: OnceLock<Regex> = OnceLock::new();
    static DISC: OnceLock<Regex> = OnceLock::new();
    static FINAL: OnceLock<Regex> = OnceLock::new();
    static ORIG: OnceLock<Regex> = OnceLock::new();
    static CAPSULE: OnceLock<Regex> = OnceLock::new();
    // A package/bundle row lists several appids ("200,300"): it still starts its own chunk (so its
    // price cannot leak into the row before) but is skipped: it is not one game's page or price.
    let row = re(r#"data-ds-appid="(\d+)([",])"#, &ROW);
    let title = re(r#"<span class="title">([^<]*)</span>"#, &TITLE);
    let disc = re(r#"data-discount="(\d+)""#, &DISC);
    let fin = re(r#"data-price-final="(\d+)""#, &FINAL);
    let orig = re(r#"discount_original_price">\$?([\d.,]+)<"#, &ORIG);
    let capsule = re(r#"<img src="([^"]+)""#, &CAPSULE);

    let v: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let html = v["results_html"].as_str().ok_or("no results_html")?;
    let mut out = vec![];
    // Each result row starts at its anchor tag; chunk on the appid attribute.
    let starts: Vec<_> = row.captures_iter(html).map(|c| (c.get(0).unwrap().start(), c[1].to_string(), &c[2] == ",")).collect();
    for (n, (at, id, bundle)) in starts.iter().enumerate() {
        if *bundle { continue; }
        let end = starts.get(n + 1).map_or(html.len(), |x| x.0);
        let chunk = &html[*at..end];
        let (Some(t), Some(d), Some(p)) = (title.captures(chunk), disc.captures(chunk), fin.captures(chunk)) else { continue };
        let cut: u32 = d[1].parse().unwrap_or(0);
        if cut == 0 || cut > 100 { continue; }
        let Some(price) = p[1].parse::<f64>().ok().filter(|c| c.is_finite()).map(|c| c / 100.0) else { continue };
        let title = unescape(t[1].trim());
        if title.is_empty() { continue; }
        let regular = orig.captures(chunk)
            // a garbled original (a huge digit run parses to inf in Rust, unlike JSON) must not
            // survive as the row's "was" price: inf serializes as null and the UI reads "Free"
            .and_then(|o| o[1].replace(',', "").parse::<f64>().ok().filter(|c| c.is_finite()))
            .unwrap_or(if cut >= 100 { 0.0 } else { price / (1.0 - cut as f64 / 100.0) }); // 100% off: no base to divide
        // A stale original below the final price (or a 100% row with a non-zero final) would
        // invert the display ("Was $0.50, now $5.00, -50%"); parse_steam_items guards the same.
        if regular < price || (cut == 100 && price > 0.005) || (cut < 100 && price <= 0.0) { continue; }
        out.push(Deal {
            id: format!("steam-{id}"),
            title,
            shop: "Steam".into(),
            url: format!("https://store.steampowered.com/app/{id}"),
            image: capsule.captures(chunk).map(|c| c[1].to_string()),
            cut, price, regular,
            app_id: Some(id.clone()),
            ..Default::default()
        });
    }
    Ok(out)
}

// ─── Steam: wishlist ──────────────────────────────────────────────────────────

pub async fn steam_wishlist(steam_id: &str) -> R<Vec<WishItem>> {
    let ids = parse_steam_wishlist_ids(&get_json(&format!(
        "https://api.steampowered.com/IWishlistService/GetWishlist/v1?steamid={steam_id}"
    )).await?)?;
    let info = if ids.is_empty() { HashMap::new() } else { steam_items(&ids).await? };
    Ok(wishlist_rows(ids, info))
}

/// Wishlist rows from the id list and the GetItems answer; an id without details keeps a
/// placeholder name and no price (a partially answered chunk is normal, e.g. a removed app).
fn wishlist_rows(ids: Vec<String>, info: HashMap<String, SteamItem>) -> Vec<WishItem> {
    ids.into_iter().map(|id| {
        let it = info.get(&id);
        WishItem {
            store: "steam".into(),
            url: format!("https://store.steampowered.com/app/{id}"),
            image: Some(it.map_or_else(|| steam_header(&id), |i| i.image.clone())),
            name: it.map_or_else(|| format!("App {id}"), |i| i.name.clone()),
            price_info: it.and_then(|i| i.price.clone()),
            app_id: Some(id.clone()),
            id,
            ..Default::default()
        }
    }).collect()
}

/// Appids in display order: user-ranked first (by rank), then unranked newest first. A duplicate
/// appid in the reply lists the game once.
fn parse_steam_wishlist_ids(v: &Value) -> R<Vec<String>> {
    // Steam omits items for an empty or private wishlist.
    let items = match v["response"].get("items") {
        None if v["response"].as_object().is_some_and(|o| o.is_empty()) => return Ok(vec![]),
        Some(Value::Array(items)) => items,
        _ => return Err("Steam sent an unexpected wishlist reply".into()),
    };
    let mut raw: Vec<(String, u64, u64)> = items.iter()
        .filter_map(|i| Some((i["appid"].as_u64()?.to_string(), i["priority"].as_u64().unwrap_or(0), i["date_added"].as_u64().unwrap_or(0))))
        .collect();
    if !items.is_empty() && raw.is_empty() { return Err("Steam wishlist has no readable app ids".into()); }
    // priority 0 means "unranked" — user-ranked entries first, then newest
    raw.sort_by_key(|(_, p, added)| (*p == 0, *p, std::cmp::Reverse(*added)));
    let mut seen = std::collections::HashSet::new();
    Ok(raw.into_iter().filter(|r| seen.insert(r.0.clone())).map(|r| r.0).collect())
}

/// Distinguishes "wishlist is empty" from "we can't see it".
pub async fn steam_profile_private(steam_id: &str) -> bool {
    get_text(&format!("https://steamcommunity.com/profiles/{steam_id}/?xml=1")).await
        .is_ok_and(|x| profile_is_private(&x))
}

/// Private OR friends-only: both hide the wishlist from the public API, so an empty answer
/// means "can't see it", not "empty" (the XML spells it `<privacyState>friendsonly</privacyState>`).
fn profile_is_private(xml: &str) -> bool {
    let x = xml.to_lowercase();
    x.contains("<privacystate>private</privacystate>") || x.contains("<privacystate>friendsonly</privacystate>")
}

/// Returns (name, avatar) from the public profile XML (no API key needed).
pub async fn steam_profile(steam_id: &str) -> (String, Option<String>) {
    if let Some(p) = get_text(&format!("https://steamcommunity.com/profiles/{steam_id}/?xml=1")).await.ok().and_then(|x| parse_steam_profile(&x)) {
        return p;
    }
    let tail = steam_id.char_indices().nth_back(3).map(|(i, _)| &steam_id[i..]).unwrap_or(steam_id);
    (format!("Steam user {tail}"), None)
}

/// (name, avatar) from profile XML; `None` without a name. Text may be CDATA-wrapped
/// and a name may contain `]` (clan tags like "[TAG] Bob").
fn parse_steam_profile(xml: &str) -> Option<(String, Option<String>)> {
    static NAME: OnceLock<Regex> = OnceLock::new();
    static AVATAR: OnceLock<Regex> = OnceLock::new();
    let name_re = re(r"(?s)<steamID>(?:<!\[CDATA\[(.*?)\]\]>|([^<]*))", &NAME);
    let avatar_re = re(r"(?s)<avatarMedium>(?:<!\[CDATA\[(.*?)\]\]>|([^<]*))", &AVATAR);
    let text = |r: &Regex| r.captures(xml).and_then(|c| c.get(1).or(c.get(2)))
        .map(|m| m.as_str().trim().to_string()).filter(|t| !t.is_empty());
    Some((text(name_re)?, text(avatar_re)))
}

// ─── Free games: Epic + GamerPower ────────────────────────────────────────────

/// (free now, coming next) from one request.
pub async fn epic_free() -> R<(Vec<Free>, Vec<Free>)> {
    let body = get_text_browser("https://store-site-backend-static.ak.epicgames.com/freeGamesPromotions?locale=en-US&country=US&allowCountries=US").await?;
    let now = crate::now_ms();
    Ok((parse_epic_free_at(&body, now)?, parse_epic_upcoming_at(&body, now)?))
}

#[cfg(test)]
fn parse_epic_free(body: &str) -> R<Vec<Free>> { parse_epic_free_at(body, crate::now_ms()) }
#[cfg(test)]
fn parse_epic_upcoming(body: &str) -> R<Vec<Free>> { parse_epic_upcoming_at(body, crate::now_ms()) }

/// An ISO-8601 stamp ("2026-10-22T15:00:00.000Z") that lies before `now_ms`. A stamp without a
/// time of day lasts through that day (UTC), like GamerPower's date-only ends; an unreadable
/// stamp is never "past" (the row is kept, as before). Epic always sends Z; any other zone is
/// read as UTC.
pub(crate) fn iso8601_past(stamp: &str, now_ms: u64) -> bool {
    let Some(date) = stamp.get(..10) else { return false };
    let (y, m, d) = crate::ymd(date);
    if !(1000..=9999).contains(&y) { return false } // unreadable or absurd year: keep the row
    let day = crate::days_from_civil((y, m, d));
    if stamp.len() < 16 { return day < now_ms as i64 / 86_400_000 }
    // A time component that is present but unreadable must not read as midnight: keep the row.
    if stamp.as_bytes().get(10) != Some(&b'T') { return false }
    let (Some(h), Some(m), Some(s)) = (stamp.get(11..13), stamp.get(14..16), stamp.get(17..19)) else { return false };
    let (Ok(h), Ok(m), Ok(s)) = (h.parse::<u64>(), m.parse::<u64>(), s.parse::<u64>()) else { return false };
    match day.checked_mul(86_400_000).and_then(|d| d.checked_add((h * 3600 + m * 60 + s) as i64 * 1000)) {
        Some(ms) => ms < now_ms as i64,
        None => false, // overflow: an absurd date is not "past"
    }
}

/// A 0% window that has not ended yet: however the percentage is spelled ("0", 0, 0.0), and an
/// end date already in the past does not make the game free now (a stale window lingers in the
/// list around the weekly switch).
fn free_window(o: &Value, now_ms: u64) -> bool {
    num(&o["discountSetting"]["discountPercentage"]) == Some(0.0)
        && !iso8601_past(o["endDate"].as_str().unwrap_or(""), now_ms)
}

fn parse_epic_free_at(body: &str, now_ms: u64) -> R<Vec<Free>> {
    let v: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let elements = v["data"]["Catalog"]["searchStore"]["elements"].as_array()
        .ok_or("Epic free-games reply has no elements list")?;
    let current: Vec<_> = elements.iter()
        .filter_map(|g| {
            // An element can carry several current windows (a plain discount next to the giveaway):
            // any window at 0% makes it free now, like the upcoming parser below.
            let offer = g["promotions"]["promotionalOffers"].as_array()?.iter()
                .flat_map(|o| o["promotionalOffers"].as_array().into_iter().flatten())
                .find(|o| free_window(o, now_ms))?;
            Some(Free {
                id: format!("epic-{}", s(&g["id"])?),
                title: s(&g["title"])?,
                source: "epic".into(),
                url: epic_url(g),
                end_date: s(&offer["endDate"]),
                image: epic_thumb(g),
                kind: "free".into(),
                ..Default::default()
            })
        })
        .collect();
    // An error can leave placeholder games with no promotions in either list.
    if current.is_empty() && v["errors"].as_array().is_some_and(|e| !e.is_empty())
        && parse_epic_upcoming_at(body, now_ms)?.is_empty()
    {
        return Err("GraphQL errors with no usable offers".into());
    }
    Ok(current)
}

/// Upcoming offers at 0% (free next); one that is only discounted or already ended is skipped.
fn parse_epic_upcoming_at(body: &str, now_ms: u64) -> R<Vec<Free>> {
    let v: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let elements = v["data"]["Catalog"]["searchStore"]["elements"].as_array()
        .ok_or("Epic upcoming reply has no elements list")?;
    Ok(elements.iter()
        .filter_map(|g| {
            let offer = g["promotions"]["upcomingPromotionalOffers"].as_array()?.iter()
                .flat_map(|o| o["promotionalOffers"].as_array().into_iter().flatten())
                .find(|o| free_window(o, now_ms))?;
            Some(Free {
                id: format!("epic-next-{}", s(&g["id"])?),
                title: s(&g["title"])?,
                source: "epic".into(),
                url: epic_url(g),
                starts: s(&offer["startDate"]),
                end_date: s(&offer["endDate"]),
                image: epic_thumb(g),
                kind: "upcoming".into(),
                ..Default::default()
            })
        })
        .collect())
}

fn epic_thumb(g: &Value) -> Option<String> {
    // The free-games card keeps the square Thumbnail first (as before), but falls back
    // to the sale card's wide/tall art when Epic ships no Thumbnail at all.
    crate::stores::epic_image_of(g, &["Thumbnail", "OfferImageWide", "OfferImageTall"])
}

pub fn epic_url(g: &Value) -> String {
    // Each candidate is checked: Epic sends "" or "[]" in productSlug while a mapping has the real slug.
    // Not urlSlug: it is Epic's internal name, and a mystery game's leads to a page that doesn't exist.
    let slug = [&g["productSlug"], &g["catalogNs"]["mappings"][0]["pageSlug"], &g["offerMappings"][0]["pageSlug"]]
        .into_iter().find_map(|v| v.as_str().filter(|x| !x.is_empty() && *x != "[]"));
    match slug {
        Some(sl) => format!("https://store.epicgames.com/p/{}", sl.trim_end_matches("/home")),
        None => "https://store.epicgames.com/free-games".into(),
    }
}

/// "Foo (Epic Games) Giveaway" → "Foo", so it dedupes against the store's own listing.
/// Loot titles also lose "(DLC)" and a trailing "Steam Key Giveaway".
fn gp_title(raw: &str) -> String {
    static NOISE: OnceLock<Regex> = OnceLock::new();
    let noise = re(r"(?i)\s*\((epic games|epic|steam|gog|gog\.com|free game|dlc)[^)]*\)|\s+(steam\s+)?(key\s+)?giveaway$", &NOISE);
    let clean = noise.replace_all(raw, "").trim().to_string();
    if clean.is_empty() { raw.trim().to_string() } else { clean } // all noise: keep the raw text
}

pub async fn gamerpower() -> R<Vec<Free>> {
    let body = get_text("https://www.gamerpower.com/api/giveaways?platform=pc&type=game").await?;
    parse_gamerpower(&body, "gp-", "free").map(not_ended)
}

/// Free DLC & in-game items (opt-in `show_loot`): shown on the Free page, never notified or counted.
pub async fn gamerpower_loot() -> R<Vec<Free>> {
    let body = get_text("https://www.gamerpower.com/api/giveaways?platform=pc&type=loot").await?;
    parse_gamerpower(&body, "gp-loot-", "loot").map(not_ended)
}

fn not_ended(giveaways: Vec<Free>) -> Vec<Free> { open_on(giveaways, (crate::now_ms() / 86_400_000) as i64) }

/// GamerPower can leave a finished giveaway "Active" for days, so its end date decides too. An
/// unreadable date keeps the giveaway. `today` is days since 1970-01-01, UTC.
// ponytail: compares whole days because the feed doesn't name a time zone, so one that ended
// earlier today still shows, as "Ended", until midnight UTC.
pub(crate) fn open_on(mut giveaways: Vec<Free>, today: i64) -> Vec<Free> {
    giveaways.retain(|g| {
        let Some(date) = g.end_date.as_deref().and_then(|e| e.get(..10)) else { return true };
        let (y, m, d) = crate::ymd(date);
        y == 0 || crate::days_from_civil((y, m, d)) >= today
    });
    giveaways
}

/// A whole id as u64, given as a JSON integer or an integer string ("3100") — exact, not via f64.
fn u64_of(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.trim().parse::<u64>().ok(),
        _ => None,
    }
}

fn parse_gamerpower(body: &str, prefix: &str, kind: &str) -> R<Vec<Free>> {
    let v: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let rows = v.as_array().ok_or("GamerPower reply is not a list")?;
    Ok(rows.iter()
        .filter(|g| g["status"].as_str().is_none_or(|st| st.eq_ignore_ascii_case("active")))
        .filter_map(|g| {
            let plat = g["platforms"].as_str().unwrap_or("").to_lowercase();
            let source = if plat.contains("steam") { "steam" } else if plat.contains("epic") { "epic" }
                else if plat.contains("gog") { "gog" } else { "other" };
            let end = s(&g["end_date"]).filter(|e| e != "N/A");
            let title = gp_title(&s(&g["title"])?);
            if title.is_empty() { return None; }
            Some(Free {
                id: format!("{prefix}{}", u64_of(&g["id"])?),
                title,
                source: source.into(),
                app_id: u64_of(&g["steam_appid"]).filter(|&n| n != 0).map(|n| n.to_string()),
                url: s(&g["open_giveaway_url"]).or(s(&g["open_giveaway"])).unwrap_or_else(|| "#".into()),
                end_date: end,
                image: s(&g["thumbnail"]),
                kind: kind.into(),
                ..Default::default()
            })
        })
        .collect())
}

// ─── GOG sales ────────────────────────────────────────────────────────────────

pub async fn gog_sales() -> R<Vec<Deal>> {
    let body = get_text("https://catalog.gog.com/v1/catalog?limit=48&order=desc:trending&discounted=eq:true&productType=in:game,pack&page=1&countryCode=US&locale=en-US&currencyCode=USD").await?;
    parse_gog_sales(&body)
}

/// Find a GOG product by exact title when a user opens a CheapShark deal.
pub async fn gog_product_for_title(title: &str) -> R<Option<String>> {
    let mut url = url::Url::parse("https://catalog.gog.com/v1/catalog").unwrap();
    url.query_pairs_mut()
        .append_pair("limit", "48")
        .append_pair("productType", "in:game,pack")
        .append_pair("query", title)
        .append_pair("page", "1")
        .append_pair("countryCode", "US")
        .append_pair("locale", "en-US")
        .append_pair("currencyCode", "USD");
    let v = get_json(url.as_str()).await?;
    Ok(parse_gog_product(&v, title))
}

fn parse_gog_product(v: &Value, title: &str) -> Option<String> {
    let wanted = title.trim();
    v["products"].as_array()?.iter().find_map(|p| {
        if !p["title"].as_str()?.trim().eq_ignore_ascii_case(wanted) { return None; }
        p["id"].as_str().map(str::to_string).or_else(|| p["id"].as_u64().map(|id| id.to_string()))
    })
}

fn parse_gog_sales(body: &str) -> R<Vec<Deal>> {
    let v: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let products = v["products"].as_array().ok_or("GOG sales reply has no products list")?;
    let n_products = products.len();
    let mut foreign = 0usize;
    let out: Vec<Deal> = products.iter().filter_map(|p| {
        // The request pins currencyCode=USD; a row that came back in another currency is skipped:
        // deal prices print as dollars, so a euro amount would show a wrong price.
        if s(&p["price"]["finalMoney"]["currency"]).is_some_and(|c| c != "USD") { foreign += 1; return None; }
        let price = money(&p["price"]["finalMoney"]["amount"])?;
        let regular = money(&p["price"]["baseMoney"]["amount"])?;
        let cut: u32 = match &p["price"]["discount"] {
            Value::String(t) => t.trim_start_matches('-').trim_end_matches('%').parse().ok()?,
            other => num(other).map(|n| n.abs().round() as u32)?,
        };
        if cut == 0 || cut > 100 { return None; }
        if regular < price { return None; } // a base below the final price is a garbled row, not a discount
        Some(Deal {
            id: format!("gog-{}", s(&p["id"])?),
            title: s(&p["title"])?,
            shop: "GOG".into(),
            url: s(&p["storeLink"])?,
            image: s(&p["coverHorizontal"]),
            cut, price, regular,
            ..Default::default()
        })
    }).collect();
    // Products came back but every one was in another currency: that is a failed reply, not an
    // empty sales list — fail, so the poll keeps the last good list instead of blanking it.
    if n_products > 0 && out.is_empty() && foreign == n_products {
        return Err("GOG answered in a currency other than USD".into());
    }
    // Products came back but every row was skipped: a broken reply, not an empty sales list.
    if n_products > 0 && out.is_empty() {
        return Err("GOG sales reply had no usable rows".into());
    }
    Ok(out)
}

// ─── CheapShark rate-limit cooldown ───────────────────────────────────────────

/// (blocked until, last default backoff), unix seconds. Shared by every CheapShark call,
/// so one HTTP 429 stops them all instead of letting the poll extend the block.
static CS_COOLDOWN: std::sync::Mutex<(u64, u64)> = std::sync::Mutex::new((0, 0));
const CS_BACKOFF: u64 = 15 * 60;
const CS_MAX_WAIT: u64 = 2 * 60 * 60;

fn unix_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// After a 429 at `now`: wait Retry-After seconds when sane (capped at 2 h), else the default
/// backoff (15 min, doubling per repeated 429 up to 2 h). Returns (blocked until, next backoff).
fn cooldown_after(prev_backoff: u64, retry_after: Option<&str>, now: u64) -> (u64, u64) {
    let backoff = if prev_backoff == 0 { CS_BACKOFF } else { (prev_backoff * 2).min(CS_MAX_WAIT) };
    let wait = retry_after.and_then(|h| h.trim().parse::<u64>().ok()).filter(|&s| s > 0).map_or(backoff, |s| s.min(CS_MAX_WAIT));
    (now + wait, backoff)
}

/// Start of the cooldown error, so the poll can tell it apart from other CheapShark failures.
pub const CS_BLOCKED: &str = "CheapShark is rate-limiting requests";

/// The error every CheapShark call returns while blocked; `None` once `until` has passed.
fn blocked_msg(until: u64, now: u64) -> Option<String> {
    (until > now).then(|| format!(
        "{CS_BLOCKED}; trying again in {} min ({:02}:{:02} UTC)",
        (until - now).div_ceil(60), until / 3600 % 24, until / 60 % 60,
    ))
}

pub fn cheapshark_blocked() -> Option<String> {
    blocked_msg(CS_COOLDOWN.lock().unwrap().0, unix_secs())
}

/// Every CheapShark request goes through here. While blocked it fails without touching the network.
async fn cheapshark_get(url: &str) -> R<String> {
    if let Some(e) = cheapshark_blocked() { return Err(e) }
    let res = client().get(url).send().await.map_err(|e| e.without_url().to_string())?;
    let status = res.status();
    let now = unix_secs();
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        let retry_after = res.headers().get(reqwest::header::RETRY_AFTER).and_then(|v| v.to_str().ok());
        let mut cd = CS_COOLDOWN.lock().unwrap();
        // Parallel requests that 429 together count as one, not one doubling each
        if cd.0 <= now { *cd = cooldown_after(cd.1, retry_after, now); }
        return Err(blocked_msg(cd.0, now).unwrap_or_else(|| "HTTP 429".into()));
    }
    if !status.is_success() { return Err(format!("HTTP {}", status.as_u16())) }
    {
        let mut cd = CS_COOLDOWN.lock().unwrap();
        if cd.0 <= now { *cd = (0, 0); } // a reply sent before a sibling's 429 must not lift the block
    }
    res.text().await.map_err(|e| e.without_url().to_string())
}

async fn cheapshark_json(url: &str) -> R<Value> {
    serde_json::from_str(&cheapshark_get(url).await?).map_err(|e| e.to_string())
}

// ─── Hot deals: CheapShark ────────────────────────────────────────────────────

pub async fn cheapshark_stores() -> HashMap<String, String> {
    let Ok(v) = cheapshark_json("https://www.cheapshark.com/api/1.0/stores").await else { return HashMap::new() };
    parse_cheapshark_stores(&v)
}

fn parse_cheapshark_stores(v: &Value) -> HashMap<String, String> {
    v.as_array().into_iter().flatten()
        .filter_map(|x| Some((s(&x["storeID"])?, s(&x["storeName"])?)))
        .collect()
}

/// CheapShark's store list barely changes, so it is cached for a day instead of being
/// refetched every poll (each request spends the shared 429 budget). A failed or empty
/// refresh keeps the last good map without touching its timestamp, so the next poll retries.
static CS_STORES: std::sync::Mutex<Option<(u64, HashMap<String, String>)>> = std::sync::Mutex::new(None);
const CS_STORES_TTL_SECS: u64 = 24 * 3600;

/// Whether a store-list fetch from `at` is still fresh at `now`.
fn stores_cache_fresh(at: u64, now: u64) -> bool { now.saturating_sub(at) < CS_STORES_TTL_SECS }

/// The stores map, refreshed at most once a day; falls back to the last good map on a
/// failed refresh (empty only when no fetch ever succeeded).
pub async fn cheapshark_stores_cached() -> HashMap<String, String> {
    let now = unix_secs();
    if let Some((at, m)) = CS_STORES.lock().unwrap().as_ref() {
        if stores_cache_fresh(*at, now) { return m.clone(); }
    }
    match cheapshark_stores().await {
        m if !m.is_empty() => {
            *CS_STORES.lock().unwrap() = Some((now, m.clone()));
            m
        }
        _ => CS_STORES.lock().unwrap().as_ref().map_or_else(HashMap::new, |(_, m)| m.clone()),
    }
}

/// No key needed: CheapShark aggregates ~30 stores and sorts by savings.
pub async fn cheapshark_deals() -> R<Vec<Deal>> { Ok(cheapshark_deals_with_stores().await?.0) }

/// Hot deals plus the stores map they were named with, so a poll that also prices the
/// wishlist doesn't fetch CheapShark's store list a second time.
pub async fn cheapshark_deals_with_stores() -> R<(Vec<Deal>, HashMap<String, String>)> {
    let (stores, body) = futures::join!(
        cheapshark_stores_cached(),
        cheapshark_get("https://www.cheapshark.com/api/1.0/deals?sortBy=Savings&onSale=1&pageSize=60&lowerPrice=1&metacritic=60&steamRating=70")
    );
    let body = body?;
    if stores.is_empty() {
        // No store names ever fetched: the caller keeps the previous poll's hot deals
        // instead of every shop showing as "store". A 429 on the store list must keep its wait time.
        return Err(cheapshark_blocked().unwrap_or_else(|| "CheapShark store list unavailable".into()));
    }
    let mut deals = parse_cheapshark_deals(&body, &stores)?;
    let game_by_deal = cheapshark_deals_by_game(&body);
    let (lowest, _) = cheapshark_games(game_by_deal.values().cloned()).await;
    for deal in &mut deals {
        deal.lowest = game_by_deal.get(&deal.id).and_then(|id| lowest.get(id)).copied();
    }
    Ok((deals, stores))
}

/// gameID → all-time low, and dealID → storeID of each game's current deals; 25 ids per request,
/// 4 requests at a time (the shared 429 cooldown caps any burst); failed batches are just missing.
async fn cheapshark_games(ids: impl IntoIterator<Item = String>) -> (HashMap<String, f64>, HashMap<String, String>) {
    let (full, _) = cheapshark_games_full(ids).await;
    (full.iter().filter_map(|(id, g)| g.lowest.map(|l| (id.clone(), l))).collect(),
     full.into_iter().flat_map(|(_, g)| g.deal_store).collect())
}

/// One game from a `games?ids=` answer: its cheapest offer and that deal's id, the all-time low,
/// and each current deal's store (dealID → storeID).
struct CsGame {
    offers_complete: bool,
    cheapest: Option<f64>,
    deal: Option<String>,
    lowest: Option<f64>,
    deal_store: HashMap<String, String>,
}

/// gameID → parsed entry for a batched `games?ids=` lookup: 25 ids per request, 4 requests at a
/// time; failed batches are just missing.
async fn cheapshark_games_full(ids: impl IntoIterator<Item = String>) -> (HashMap<String, CsGame>, Option<String>) {
    use futures::StreamExt;
    let ids: Vec<String> = ids.into_iter().collect::<std::collections::HashSet<_>>().into_iter().collect();
    let urls: Vec<String> = ids.chunks(25).map(|chunk| format!("https://www.cheapshark.com/api/1.0/games?ids={}", chunk.join(","))).collect();
    let bodies: Vec<R<String>> = futures::stream::iter(urls)
        .map(|url| async move { cheapshark_get(&url).await })
        .buffer_unordered(4).collect().await;
    let mut err = None;
    let mut games = HashMap::new();
    for body in bodies {
        match body {
            Ok(b) => games.extend(parse_cheapshark_games(&b)),
            Err(e) => { if err.is_none() { err = Some(e); } }
        }
    }
    (games, err)
}

fn parse_cheapshark_games(body: &str) -> HashMap<String, CsGame> {
    let Ok(v) = serde_json::from_str::<Value>(body) else { return HashMap::new() };
    v.as_object().into_iter().flatten().filter_map(|(id, g)| {
        // The batch `games?ids=` answer carries each game's current offers in `deals[]` only —
        // root `cheapest`/`cheapestDealID` belong to the `steamAppID=` search shape and are absent
        // here (verified against the live API). The cheapest offer is the minimum valid
        // `deals[].price`, kept together with that deal's id and store.
        let mut deal_store = HashMap::new();
        let mut best: Option<(f64, String)> = None;
        let deals = g["deals"].as_array();
        // A genuine empty array confirms there are no offers. Even one
        // unreadable row could be the previous cheapest deal.
        let mut offers_complete = deals.is_some();
        for d in deals.into_iter().flatten() {
            let Some(deal_id) = s(&d["dealID"]) else { offers_complete = false; continue };
            if let Some(sid) = s(&d["storeID"]) { deal_store.insert(deal_id.clone(), sid); }
            if let Some(price) = money(&d["price"]) {
                if best.as_ref().map_or(true, |(p, _)| price < *p) { best = Some((price, deal_id)); }
            } else { offers_complete = false; }
        }
        Some((id.clone(), CsGame {
            offers_complete,
            cheapest: best.as_ref().map(|(p, _)| *p),
            deal: best.map(|(_, d)| d),
            lowest: money(&g["cheapestPriceEver"]["price"]),
            deal_store,
        }))
    }).collect()
}

#[cfg(test)]
fn parse_deal_stores(body: &str) -> HashMap<String, String> {
    parse_cheapshark_games(body).into_iter().flat_map(|(_, g)| g.deal_store).collect()
}

fn cheapshark_deals_by_game(body: &str) -> HashMap<String, String> {
    let Ok(v) = serde_json::from_str::<Value>(body) else { return HashMap::new() };
    v.as_array().into_iter().flatten().filter_map(|d| Some((s(&d["dealID"])?, s(&d["gameID"])?))).collect()
}

#[cfg(test)]
fn parse_cheapshark_lowest(body: &str) -> HashMap<String, f64> {
    parse_cheapshark_games(body).into_iter().filter_map(|(id, g)| g.lowest.map(|l| (id, l))).collect()
}

fn parse_cheapshark_deals(body: &str, stores: &HashMap<String, String>) -> R<Vec<Deal>> {
    let v: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let rows = v.as_array().ok_or("CheapShark deals reply is not a list")?;
    let deals: Vec<_> = rows.iter().filter_map(|d| {
        let id = s(&d["dealID"])?;
        let (price, regular) = (money(&d["salePrice"])?, money(&d["normalPrice"])?);
        if price > regular { return None; } // savings and prices disagree: a garbled row, not a deal
        let rating = Some(f(&d["steamRatingPercent"]).round().clamp(0.0, 100.0) as u32).filter(|&r| r > 0 && f(&d["steamRatingCount"]) > 0.0);
        Some(Deal {
            url: format!("https://www.cheapshark.com/redirect?dealID={id}"),
            id,
            title: s(&d["title"])?,
            shop: stores.get(s(&d["storeID"])?.as_str()).cloned().unwrap_or_else(|| "store".into()),
            image: s(&d["thumb"]),
            cut: f(&d["savings"]).round().clamp(0.0, 100.0) as u32,
            price, regular,
            app_id: s(&d["steamAppID"]).filter(|x| !x.is_empty() && x != "0"),
            rating_text: rating.and(s(&d["steamRatingText"])).filter(|x| !x.is_empty()),
            rating,
            ..Default::default()
        })
    }).collect();
    if !rows.is_empty() && deals.is_empty() { return Err("CheapShark returned no readable hot deals".into()); }
    Ok(deals)
}

/// CheapShark prices are USD, so only USD-priced items are compared (GOG may use the account's currency).
pub fn usd_priced(w: &WishItem) -> bool {
    w.price_info.as_ref().is_some_and(|p| p.currency.as_deref() == Some("USD"))
}

/// How many Steam wishlist games per poll get a `games?ids=` batch slot (25 ids per request).
const STEAM_LOOKUP_CAP: usize = 250;
/// How many title matches (GOG/Epic items without a Steam appid) per poll.
const TITLE_LOOKUP_CAP: usize = 30;

/// The keys the caller needs CheapShark gameIDs for: (Steam appids, store titles of the items
/// without one), most discounted first and capped like `attach_cheapest_in` — the per-poll cap on
/// new gameID lookups resolves them in this order. One request per key, cached by the caller in Db.
/// Titles stay as the store sent them: CheapShark `exact=1` matches punctuation, so a
/// `norm_title` key ("the witcher 3 wild hunt") misses "The Witcher 3: Wild Hunt".
pub fn cs_lookup_keys(items: &[WishItem]) -> (Vec<String>, Vec<String>) {
    let apps = most_discounted(items, |w| w.app_id.is_some() && usd_priced(w), STEAM_LOOKUP_CAP)
        .into_iter().filter_map(|i| items[i].app_id.clone()).collect();
    let titles = most_discounted(items, |w| w.app_id.is_none() && usd_priced(w), TITLE_LOOKUP_CAP)
        .into_iter().map(|i| items[i].name.clone()).filter(|t| !norm_title(t).is_empty()).collect();
    (apps, titles)
}

/// CheapShark's gameID for one Steam appid. `games?steamAppID=` takes a SINGLE appid — a list
/// answers only the first — so this is one request per appid, cached by the caller in Db.
/// Ok(None): CheapShark has no game for that appid.
pub async fn cheapshark_game_for_appid(app_id: &str) -> R<Option<String>> {
    let v = cheapshark_json(&format!("https://www.cheapshark.com/api/1.0/games?steamAppID={}", urlenc(app_id))).await?;
    game_id_of_first(&v)
}

/// CheapShark's gameID for one exact title (GOG/Epic wishlist items). Ok(None): no exact match.
pub async fn cheapshark_game_for_title(title: &str) -> R<Option<String>> {
    let v = cheapshark_json(&format!("https://www.cheapshark.com/api/1.0/games?title={}&exact=1&limit=1", urlenc(title))).await?;
    game_id_of_first(&v)
}

/// The gameID of a search answer's first entry. `Ok(None)` only for a list with no entries —
/// a non-list body or an entry without a usable gameID is an `Err`, so a malformed response is
/// retried later instead of being cached as a confident "no game".
fn game_id_of_first(v: &Value) -> R<Option<String>> {
    let arr = v.as_array().ok_or("CheapShark answer is not a list")?;
    match arr.first() {
        None => Ok(None),
        Some(g) => s(&g["gameID"]).filter(|g| !g.is_empty()).map(Some)
            .ok_or_else(|| "CheapShark answer entry has no usable gameID".to_string()),
    }
}

/// Fill `cheapest`/`lowest` on wishlist items from CheapShark. Steam appids and non-Steam titles are
/// first mapped to CheapShark gameIDs by the caller (`app_games`/`title_games`, one request per key,
/// cached in Db; a cached `None` entry is a confident "no such game", not a miss), then the batched
/// `games?ids=` lookup answers up to 25 games per request with each game's cheapest offer, all-time
/// low and current deals — one pass covers everything.
/// Returns the cooldown error (if CheapShark rate-limited this pass — report it once) and the
/// indexes CheapShark gave no answer for. The poll keeps the last good offer only for those:
/// batches that did answer keep their fresh offers even when a sibling batch was 429'd.
/// A cached negative answer and rows past the lookup caps count as answered — the former really
/// has no CheapShark entry, the latter are governed by their own-store price, so price targets on
/// both may re-arm; only failed or deferred lookups stay unanswered (outage protection).
/// `stores` is the CheapShark store list, fetched once per poll (hot deals fetched it too).
pub async fn attach_cheapest_in(
    items: &mut [WishItem],
    stores: HashMap<String, String>,
    app_games: &HashMap<String, Option<String>>,
    title_games: &HashMap<String, Option<String>>,
) -> (Option<String>, Vec<usize>) {
    // At most STEAM_LOOKUP_CAP Steam games (10 `games?ids=` batches) and TITLE_LOOKUP_CAP
    // title-matched ones, most discounted first — a huge wishlist fills in over a few polls (its
    // gameIDs are cached) instead of drawing CheapShark 429s. Rows past the cap are "excluded":
    // they count as answered (own-store price rules apply), they just get no third-party offer.
    let mut resolved: Vec<(usize, String)> = vec![];
    let mut no_game: Vec<usize> = vec![]; // confident "no such game": answered, no offer
    let mut excluded: Vec<usize> = vec![]; // past the lookup cap: answered, own-store rules
    let app_all = most_discounted(items, |w| w.app_id.is_some() && usd_priced(w), usize::MAX);
    let (app_sel, app_excl) = app_all.split_at(STEAM_LOOKUP_CAP.min(app_all.len()));
    excluded.extend(app_excl.iter().copied());
    for &i in app_sel {
        match items[i].app_id.as_deref().and_then(|a| app_games.get(a)) {
            Some(Some(g)) => resolved.push((i, g.clone())),
            Some(None) => no_game.push(i),
            None => {}
        }
    }
    let title_all = most_discounted(items, |w| w.app_id.is_none() && usd_priced(w), usize::MAX);
    let (title_sel, title_excl) = title_all.split_at(TITLE_LOOKUP_CAP.min(title_all.len()));
    excluded.extend(title_excl.iter().copied());
    for &i in title_sel {
        match title_games.get(&items[i].name) {
            Some(Some(g)) => resolved.push((i, g.clone())),
            Some(None) => no_game.push(i),
            None => {}
        }
    }
    if items.is_empty() { return (None, vec![]); }
    let (games, games_err) = cheapshark_games_full(resolved.iter().map(|(_, g)| g.clone())).await;
    let mut answered = assign_cheapest(items, &resolved, &games, &stores);
    answered.extend(no_game);
    answered.extend(excluded);
    let unanswered: Vec<usize> = (0..items.len()).filter(|&i| !answered.contains(&i)).collect();
    (cheapshark_blocked().or(games_err), unanswered)
}

/// Set `cheapest` (only when strictly cheaper than the store's own price, and only with a store name
/// and link) and `lowest` (all-time low, on-sale items) from a `games?ids=` answer. Returns the
/// answered item indexes. Price history alone cannot confirm that an offer ended.
fn assign_cheapest(
    items: &mut [WishItem],
    resolved: &[(usize, String)],
    games: &HashMap<String, CsGame>,
    stores: &HashMap<String, String>,
) -> Vec<usize> {
    let mut answered: Vec<usize> = vec![];
    for &(i, ref game) in resolved {
        let Some(g) = games.get(game) else { continue }; // batch failed or no such game: unanswered
        if items[i].price_info.as_ref().is_some_and(|p| p.discount > 0) { items[i].lowest = g.lowest; }
        // A partial list can prove a price drop, but cannot prove an earlier offer ended.
        if let (Some(price), Some(deal)) = (g.cheapest, g.deal.as_deref()) {
            if items[i].price_info.as_ref().is_some_and(|p| price + 0.005 < p.fin) {
                let Some(store) = g.deal_store.get(deal).and_then(|sid| stores.get(sid).cloned()) else { continue };
                items[i].cheapest = Some(Cheapest { store, price, url: format!("https://www.cheapshark.com/redirect?dealID={deal}") });
            }
        }
        if g.offers_complete { answered.push(i); }
    }
    answered
}

/// Indexes of the items `keep` accepts, biggest discount first (list order among equals), at most `cap`.
fn most_discounted(items: &[WishItem], keep: impl Fn(&WishItem) -> bool, cap: usize) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..items.len()).filter(|&i| keep(&items[i])).collect();
    idx.sort_by_key(|&i| std::cmp::Reverse(items[i].price_info.as_ref().map_or(0, |p| p.discount)));
    idx.truncate(cap);
    idx
}

/// Cheapest third-party price for one Steam game (wishlist detail panel).
pub async fn cheapest_for_steam_app(app_id: &str) -> R<Option<Value>> {
    let url = format!("https://www.cheapshark.com/api/1.0/deals?steamAppID={}&pageSize=15", urlenc(app_id));
    let (stores, deals) = futures::join!(cheapshark_stores_cached(), cheapshark_json(&url));
    let deals = deals?;
    if !deals.is_array() { return Err("CheapShark deals reply is not a list".into()); }
    Ok(parse_cheapest_deal(&deals, &stores))
}

/// Lowest non-free `salePrice` in a CheapShark `deals?` list, as the detail panel's JSON.
fn parse_cheapest_deal(deals: &Value, stores: &HashMap<String, String>) -> Option<Value> {
    let best = deals.as_array().into_iter().flatten()
        .filter(|d| {
            let Some(price) = money(&d["salePrice"]).filter(|p| *p > 0.0) else { return false };
            money(&d["normalPrice"]).is_some_and(|r| r >= price)
        })
        .min_by(|a, b| f(&a["salePrice"]).total_cmp(&f(&b["salePrice"])));
    best.and_then(|b| {
        let deal_id = s(&b["dealID"]);
        let price = money(&b["salePrice"])?;
        let retail = money(&b["normalPrice"]).filter(|r| *r >= price)?;
        let savings = if retail > 0.0 { ((1.0 - price / retail) * 100.0).round().clamp(0.0, 100.0) } else { 0.0 };
        Some(json!({
            "store": stores.get(s(&b["storeID"]).unwrap_or_default().as_str()).cloned().unwrap_or_else(|| "store".into()),
            "price": price,
            "retailPrice": retail,
            "savingsPercent": savings,
            "url": deal_id.map(|d| format!("https://www.cheapshark.com/redirect?dealID={d}")),
        }))
    })
}

// ─── ProtonDB ─────────────────────────────────────────────────────────────────

const PROTON_TIERS: [&str; 5] = ["platinum", "gold", "silver", "bronze", "borked"];

/// Title as compared for a Steam match: lowercase, ™®© dropped, punctuation as spaces, single-spaced.
pub fn norm_title(t: &str) -> String {
    let t: String = t.chars().filter(|c| !matches!(c, '™' | '®' | '©'))
        .flat_map(|c| if c.is_alphanumeric() { c.to_lowercase().collect::<Vec<_>>() } else { vec![' '] }).collect();
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A normalised title without one trailing purchase-tier suffix ("deluxe edition", "goty").
/// Never "definitive", "remastered" and the like: those are often separate Steam apps.
fn base_title(norm: &str) -> &str {
    const TIERS: [&str; 10] = ["digital deluxe edition", "game of the year edition", "standard edition", "deluxe edition",
        "premium edition", "gold edition", "ultimate edition", "complete edition", "goty edition", "goty"];
    TIERS.iter().find_map(|t| norm.strip_suffix(t)?.strip_suffix(' ').filter(|b| !b.is_empty())).unwrap_or(norm)
}

/// The Steam appid for `title` from a storesearch answer, only when exactly one app matches:
/// first by the normalised title, else by both sides' `base_title`. A wrong badge is worse than none.
fn pick_steam_match(title: &str, found: &Value) -> Option<String> {
    let apps: Vec<(String, String)> = found["items"].as_array()?.iter()
        .filter(|v| v["type"] == "app")
        .filter_map(|v| Some((v["id"].as_u64()?.to_string(), norm_title(v["name"].as_str()?)))).collect();
    let want = norm_title(title);
    let only = |same: &dyn Fn(&str) -> bool| -> Option<Option<String>> {
        let ids: std::collections::HashSet<&String> = apps.iter().filter(|(_, n)| same(n)).map(|(id, _)| id).collect();
        match ids.len() { 0 => None, 1 => Some(ids.into_iter().next().cloned()), _ => Some(None) }
    };
    if want.is_empty() { return None; }
    only(&|n| n == want).or_else(|| only(&|n| base_title(n) == base_title(&want))).flatten()
}

/// Steam appid for a non-Steam listing, matched by title through Steam's own store search
/// (not CheapShark, so its shared 429 budget stays for prices). Ok(None): no confident match.
pub async fn steam_appid_for_title(title: &str) -> R<Option<String>> {
    if norm_title(title).is_empty() { return Ok(None); }
    let v = get_json(&format!("https://store.steampowered.com/api/storesearch/?term={}&cc=us&l=english", urlenc(title))).await?;
    Ok(pick_steam_match(title, &v))
}

/// ProtonDB's community rating for a Steam app: how well it runs on Linux through Proton.
/// Ok(None) when there's no settled rating: no reports yet (404) or still "pending".
pub async fn protondb_tier(app_id: &str) -> R<Option<String>> {
    if app_id.is_empty() || !app_id.bytes().all(|b| b.is_ascii_digit()) { return Ok(None); }
    match get_json(&format!("https://www.protondb.com/api/v1/reports/summaries/{app_id}.json")).await {
        Ok(v) => Ok(parse_protondb(&v)),
        Err(e) if e == "HTTP 404" => Ok(None),
        Err(e) => Err(e),
    }
}

fn parse_protondb(v: &Value) -> Option<String> {
    s(&v["tier"]).filter(|t| PROTON_TIERS.contains(&t.as_str()))
}

// Live smoke tests: `cargo test -- --ignored --nocapture` (needs network).
#[cfg(test)]
mod live {
    use super::*;

    fn show<T: std::fmt::Debug>(name: &str, r: R<Vec<T>>) {
        let v = r.unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(!v.is_empty(), "{name} returned nothing");
        println!("{name}: {} items, first = {:?}", v.len(), v[0]);
    }

    // May legitimately be empty (no free-to-keep promotion running); only an Err is a failure.
    #[tokio::test] #[ignore] async fn steam_free_to_keep_live() {
        let v = steam_free_to_keep().await.expect("steam free-to-keep");
        println!("steam free-to-keep: {} items, first = {:?}", v.len(), v.first());
    }
    // The sale and free-weekend consumers share one featuredcategories body; the cat_spotlight
    // cluster is gone from the live API during major sales, so both must work on whatever
    // clusters the API returns now. Weekends may legitimately be empty when none is running.
    #[tokio::test] #[ignore] async fn featured_categories_live() {
        let fdc = featured_categories().await.expect("featuredcategories");
        let (on, live) = sale_from_featured(&fdc);
        println!("sale_from_featured: on={on} live={live:?}");
        if let Some(l) = &live { assert!(!l.key.is_empty() && !l.name.is_empty(), "{l:?}"); }
        let ids = steam_free_weekend_ids(&fdc);
        println!("free weekend ids: {ids:?}");
        let cards = steam_free_weekends_in(&fdc).await.expect("steam_free_weekends_in");
        println!("free weekend cards: {}", cards.len());
        assert_eq!(cards.len(), ids.len());
        for c in &cards { assert!(c.id.starts_with("steam-fw-") && c.kind == "weekend" && !c.title.is_empty(), "{c:?}"); }
    }
    #[tokio::test] #[ignore] async fn latest_release_live() {
        let res = send(client().head(format!("{RELEASES}/latest"))).await.expect("GitHub latest release");
        let latest = res.url().as_str().to_owned();
        let version = newer_version(&latest, "0.0.1").unwrap_or_else(|| panic!("no vX.Y.Z tag in {latest}"));
        println!("latest release: v{version}; offered to this build: {:?}", latest_release().await);
    }
    #[tokio::test] #[ignore] async fn update_download_live() {
        // v0.10.2's bundle: GitHub redirects it to its download host, which the update client must follow
        let url = format!("{RELEASES}/download/v0.10.2/DealDrop_0.10.2_x86_64.flatpak");
        let res = send(update_client().head(&url)).await.expect("redirect to GitHub's download host");
        println!("served from {}", res.url().host_str().unwrap_or_default());
        // Releases before v0.10.4 have no .sha256, so the download stops before fetching the bundle
        let e = download(&url).await.unwrap_err();
        assert!(e.contains("no checksum file"), "{e}");
    }
    #[tokio::test] #[ignore] async fn steam_sales_live() { show("steam sales", steam_sales().await) }
    #[tokio::test] #[ignore] async fn gog_sales_live() { show("gog sales", gog_sales().await) }
    #[tokio::test] #[ignore] async fn deal_title_lookup_live() {
        let gog = gog_product_for_title("Cyberpunk 2077").await.expect("GOG title lookup");
        let epic = crate::stores::epic_product_for_title("Alan Wake 2").await.expect("Epic title lookup");
        println!("GOG Cyberpunk 2077: {gog:?}");
        println!("Epic Alan Wake 2: {epic:?}");
        assert!(gog.is_some(), "GOG exact title not found");
        assert!(epic.is_some(), "Epic exact title not found");
    }
    #[tokio::test] #[ignore] async fn epic_sales_live() { show("epic sales", crate::stores::epic_sales().await) }
    #[tokio::test] #[ignore] async fn epic_free_live() {
        let (now, next) = epic_free().await.expect("epic free");
        println!("epic coming next: {} items, first = {:?}", next.len(), next.first());
        show("epic free", Ok(now));
    }
    #[tokio::test] #[ignore] async fn gamerpower_live() {
        show("gamerpower loot", gamerpower_loot().await);
        show("gamerpower", gamerpower().await);
    }
    #[tokio::test] #[ignore] async fn cheapshark_live() {
        let deals = cheapshark_deals().await.expect("CheapShark deals");
        assert!(deals.iter().any(|deal| deal.lowest.is_some()), "no deals included a lowest-ever price");
        assert!(deals.iter().any(|deal| deal.rating.is_some() && deal.rating_text.is_some()), "no deals included a Steam rating");
        show("cheapshark", Ok(deals));
    }
    #[tokio::test] #[ignore] async fn cheapshark_steamappid_list_answers_only_the_first_game_live() {
        // `games?steamAppID=620,400` returns one game (620's): appid → gameID is one request per
        // appid (cached in Db), and only the batched `games?ids=` answers many games at once.
        let v = cheapshark_json("https://www.cheapshark.com/api/1.0/games?steamAppID=620,400").await.unwrap();
        let entries = v.as_array().unwrap();
        assert_eq!(entries.len(), 1, "{v}");
        assert_eq!(s(&entries[0]["steamAppID"]).as_deref(), Some("620"));
        assert!(s(&entries[0]["gameID"]).is_some());
    }
    #[tokio::test] #[ignore] async fn wishlist_cheapest_live() {
        // STEAM_ID=7656... cargo test wishlist_cheapest_live -- --ignored --nocapture
        use futures::StreamExt;
        let id = std::env::var("STEAM_ID").expect("set STEAM_ID");
        let mut w = steam_wishlist(&id).await.unwrap();
        w.truncate(30); // the gameID lookups are one request per appid: keep the smoke test small
        let (apps, titles) = cs_lookup_keys(&w);
        let lookup = |keys: Vec<String>, ask: fn(String) -> futures::future::BoxFuture<'static, R<Option<String>>>| async move {
            futures::stream::iter(keys).map(|k| {
                let a = ask(k.clone());
                async move { (k, a.await.ok().flatten()) }
            }).buffer_unordered(4).collect::<Vec<_>>().await
                .into_iter().filter_map(|(k, g)| g.map(|g| (k, g))).collect::<HashMap<_, _>>()
        };
        let app_games: HashMap<String, Option<String>> = lookup(apps, |a| Box::pin(async move { cheapshark_game_for_appid(&a).await })).await
            .into_iter().map(|(k, v)| (k, Some(v))).collect();
        let title_games: HashMap<String, Option<String>> = lookup(titles, |t| Box::pin(async move { cheapshark_game_for_title(&t).await })).await
            .into_iter().map(|(k, v)| (k, Some(v))).collect();
        let unanswered = attach_cheapest_in(&mut w, cheapshark_stores_cached().await, &app_games, &title_games).await.1;
        let n = w.iter().filter(|i| i.cheapest.is_some()).count();
        println!("{} items, {} have a cheaper non-Steam offer, {} have a lowest-ever price, {} unanswered",
            w.len(), n, w.iter().filter(|i| i.lowest.is_some()).count(), unanswered.len());
        for i in w.iter().filter(|i| i.cheapest.is_some()).take(5) {
            println!("{} steam ${:.2} -> {:?}", i.name, i.price_info.as_ref().unwrap().fin, i.cheapest);
        }
    }
    #[tokio::test] #[ignore] async fn wishlist_cheaper_store_live() {
        // Priced far above any real offer, so CheapShark must name a cheaper store from the batched games?ids= lookup.
        // Two appids: both must get an answer now, not just the first of a `steamAppID=` list.
        let price = Some(Price { fin: 999.0, currency: Some("USD".into()), ..Default::default() });
        let mut w = vec![
            WishItem { app_id: Some("620".into()), name: "Portal 2".into(), price_info: price.clone(), ..Default::default() },
            WishItem { app_id: Some("400".into()), name: "Portal".into(), price_info: price, ..Default::default() },
        ];
        let app_games: HashMap<String, Option<String>> = HashMap::from([
            ("620".to_string(), Some(cheapshark_game_for_appid("620").await.unwrap().expect("gameID for 620"))),
            ("400".to_string(), Some(cheapshark_game_for_appid("400").await.unwrap().expect("gameID for 400"))),
        ]);
        let unanswered = attach_cheapest_in(&mut w, cheapshark_stores_cached().await, &app_games, &HashMap::new()).await.1;
        println!("{:?}", w.iter().map(|i| i.cheapest.as_ref().map(|c| (&c.store, c.price))).collect::<Vec<_>>());
        assert!(unanswered.is_empty());
        for i in &w {
            let c = i.cheapest.as_ref().expect("a cheaper store");
            assert!(!c.store.is_empty() && c.url.starts_with("https://www.cheapshark.com/redirect?dealID="));
        }
    }
    #[tokio::test] #[ignore] async fn steam_wishlist_prices_live() {
        let ids = vec!["60".to_string(), "1203620".to_string()];
        let m = steam_items(&ids).await.unwrap();
        assert_eq!(m.len(), 2);
        println!("{:?}", m);
    }
    #[tokio::test] #[ignore] async fn protondb_live() {
        let hades = protondb_tier("1145360").await.expect("ProtonDB summary");
        println!("Hades on ProtonDB: {hades:?}");
        assert!(hades.is_some(), "a heavily reported game has no tier");
        assert_eq!(protondb_tier("1").await, Ok(None)); // no such app: 404 means no rating, not an error
    }
    #[tokio::test] #[ignore] async fn steam_title_match_live() {
        assert_eq!(steam_appid_for_title("Hades").await.expect("Steam store search").as_deref(), Some("1145360"));
        assert_eq!(steam_appid_for_title("No Such Game Xq7 Zz").await, Ok(None));
    }
}

#[cfg(test)]
pub(crate) mod unit {
    #[test]
    fn only_a_newer_x_y_z_release_is_offered() {
        let tag = |t: &str| format!("https://github.com/SusieeTheLinuxUser/dealdrop/releases/tag/{t}");
        assert_eq!(super::newer_version(&tag("v0.10.0"), "0.9.2").as_deref(), Some("0.10.0")); // as numbers, not text
        assert_eq!(super::newer_version(&tag("v1.0.0"), "0.9.2").as_deref(), Some("1.0.0"));
        assert!(super::newer_version(&tag("v0.9.2"), "0.9.2").is_none());
        assert!(super::newer_version(&tag("v0.9.1"), "0.9.2").is_none());
        assert!(super::newer_version(&tag("v1.0.0-beta"), "0.9.2").is_none());
        assert!(super::newer_version(&tag("v1.0"), "0.9.2").is_none());
        assert!(super::newer_version(&tag("v1.0.0/../../evil"), "0.9.2").is_none());
        assert!(super::newer_version("https://github.com/SusieeTheLinuxUser/dealdrop/releases", "0.9.2").is_none()); // no release yet
        assert!(super::newer_version("https://example.com/SusieeTheLinuxUser/dealdrop/releases/tag/v9.9.9", "0.9.2").is_none());
        let file = if cfg!(windows) { "DealDrop_0.10.0_x64_en-US.msi".into() } else if cfg!(target_os = "macos") { "DealDrop_0.10.0_universal.dmg".into() }
            else { format!("DealDrop_0.10.0_{}.flatpak", std::env::consts::ARCH) };
        assert_eq!(super::asset("0.10.0"), file); // the names release-linux.sh and release.yml publish
    }

    #[test]
    fn release_files_are_named_per_platform() {
        assert_eq!(super::asset_for("windows", "x86_64", "0.10.0"), "DealDrop_0.10.0_x64_en-US.msi");
        assert_eq!(super::asset_for("macos", "x86_64", "0.10.0"), "DealDrop_0.10.0_universal.dmg");
        assert_eq!(super::asset_for("macos", "aarch64", "0.10.0"), "DealDrop_0.10.0_universal.dmg"); // one universal build
        assert_eq!(super::asset_for("linux", "x86_64", "0.10.0"), "DealDrop_0.10.0_x86_64.flatpak");
        assert_eq!(super::asset_for("linux", "aarch64", "0.10.0"), "DealDrop_0.10.0_aarch64.flatpak");
    }

    #[test]
    fn an_update_installs_only_when_its_sha256_file_matches() {
        let f = "DealDrop_0.10.4_x86_64.flatpak";
        // sha256 of "abc"
        let h = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(super::verify_sha256(b"abc", &format!("{h}  {f}\n"), f).is_ok()); // what sha256sum writes
        assert!(super::verify_sha256(b"abc", &format!("{}  *{f}", h.to_uppercase()), f).is_ok()); // binary mode, upper-case hex
        let bad = super::verify_sha256(b"abd", &format!("{h}  {f}\n"), f).unwrap_err();
        assert!(bad.contains("doesn't match"), "{bad}");
        for sums in ["", "\n", h, &format!("{h}  other.flatpak"), &format!("{}  {f}", &h[1..]), &format!("{}  {f}", h.replace('b', "g")),
                     &format!("{h}  {f}\n{h}  {f}"), &format!("md5 {h}  {f}"), "<html>Not Found</html>"] {
            let e = super::verify_sha256(b"abc", sums, f).unwrap_err();
            assert!(e.contains("isn't valid"), "{sums:?}: {e}");
        }
    }

    #[test]
    fn the_update_client_follows_redirects_only_to_github() {
        let ok = |u: &str| super::update_host(&reqwest::Url::parse(u).unwrap());
        assert!(ok("https://github.com/SusieeTheLinuxUser/dealdrop/releases/tag/v0.10.2"));
        assert!(ok("https://release-assets.githubusercontent.com/github-production-release-asset/1/x?sig=y")); // where assets go today
        assert!(ok("https://objects.githubusercontent.com/github-production-release-asset-2e65be/1/x"));
        for u in ["http://github.com/x", "https://evil.com/x", "https://github.com.evil.com/x", "https://evilgithub.com/x",
                  "https://raw.githubusercontent.com/x", "https://user@evil.com/x", "https://140.82.121.4/x"] {
            assert!(!ok(u), "{u}");
        }
    }

    #[test]
    fn an_offered_update_points_at_this_platforms_file_only_when_attached() {
        let up = super::update_for("0.10.0".into(), true).unwrap();
        assert_eq!(up.version, "0.10.0");
        assert_eq!(up.page, "https://github.com/SusieeTheLinuxUser/dealdrop/releases/tag/v0.10.0");
        assert!(!up.can_install); // main.rs decides whether this copy may install, not the fetch
        if cfg!(target_os = "linux") {
            assert_eq!(up.bundle.as_deref(), Some(
                format!("https://github.com/SusieeTheLinuxUser/dealdrop/releases/download/v0.10.0/{}", super::asset("0.10.0")).as_str()));
        } else {
            assert!(up.bundle.is_none()); // Windows/macOS open the release page instead
        }
        // a release without this platform's file (yet, or ever) is not offered
        assert!(super::update_for("0.10.0".into(), false).is_none());
    }

    #[test]
    fn an_html_error_page_is_not_parsed_as_data() {
        let page = "<html><head><title>502 Bad Gateway</title></head><body><center>nginx</center></body></html>";
        assert!(super::parse_steam_sales(page).is_err());
        assert!(super::parse_steam_free_to_keep(page).is_err());
        assert!(super::parse_gog_sales(page).is_err());
        assert!(super::parse_epic_free(page).is_err());
        assert!(super::parse_epic_upcoming(page).is_err());
        assert!(super::parse_gamerpower(page, "gp-", "free").is_err());
        assert!(super::parse_cheapshark_deals(page, &Default::default()).is_err());
        assert!(super::read_steam_sale(page).is_none());
        assert!(super::parse_cheapshark_lowest(page).is_empty());
        assert!(super::parse_deal_stores(page).is_empty());
        assert!(super::cheapshark_deals_by_game(page).is_empty());
        assert_eq!(super::parse_steam_profile(page), None);
        assert!(!super::profile_is_private(page));
        // an empty list is not an error either
        assert!(super::parse_gog_sales("[]").is_err());
        assert!(super::parse_epic_free("[]").is_err());
    }

    #[test]
    fn unicode_titles_survive_the_html_parsers() {
        // CJK, an emoji and a combining accent come through whole (never split mid-character)
        let html = r#"<a data-ds-appid="1"><img src="https://cdn.example/ja.jpg"><span class="title">合同会社 🎮 Cafe&#769; &amp; Co</span>
<div data-discount="50" data-price-final="500"><div class="discount_original_price">$10.00</div></div></a>"#;
        let sales = super::parse_steam_sales(&search_body(html)).unwrap();
        assert_eq!(sales.len(), 1);
        // the combining accent stays a separate character (U+0301), not a panic or a cut
        assert_eq!(sales[0].title, "合同会社 🎮 Cafe\u{301} & Co");
        let ftk = super::parse_steam_free_to_keep(&search_body(&html.replace(r#"data-discount="50" data-price-final="500""#, r#"data-price-final="0" data-discount="100""#))).unwrap();
        assert_eq!(ftk[0].title, sales[0].title);
    }

    #[test]
    fn titles_normalise_for_steam_matching() {
        use super::{base_title, norm_title};
        assert_eq!(norm_title("DOOM® Eternal™"), "doom eternal");
        assert_eq!(norm_title("Hades: Battle out of Hell"), norm_title("HADES - Battle Out of Hell"));
        assert_eq!(norm_title("  Café — Ōkami ©  "), "café ōkami");
        assert_eq!(norm_title("™®:"), "");
        assert_eq!(base_title("hogwarts legacy deluxe edition"), "hogwarts legacy");
        assert_eq!(base_title("cyberpunk 2077 digital deluxe edition"), "cyberpunk 2077");
        assert_eq!(base_title("the witcher 3 game of the year edition"), "the witcher 3");
        assert_eq!(base_title("borderlands goty"), "borderlands");
        assert_eq!(base_title("age of empires ii definitive edition"), "age of empires ii definitive edition");
        assert_eq!(base_title("tomb raider remastered"), "tomb raider remastered");
        assert_eq!(base_title("superdeluxe edition"), "superdeluxe edition"); // whole words only
        assert_eq!(base_title("deluxe edition"), "deluxe edition"); // never down to nothing
    }

    #[test]
    fn steam_title_match_takes_only_one_confident_app() {
        use serde_json::{json, Value};
        let pick = |title: &str, items: Value| super::pick_steam_match(title, &json!({ "total": 9, "items": items }));
        let app = |id: u64, name: &str| json!({"type": "app", "id": id, "name": name});
        // exact (normalised) hit; a near miss next to it is ignored
        assert_eq!(pick("Hades", json!([app(1145360, "Hades™"), app(1145350, "Hades II")])).as_deref(), Some("1145360"));
        assert_eq!(pick("Hades", json!([app(1145350, "Hades II")])), None);
        // a purchase tier falls back to the base game; "Definitive Edition" does not
        assert_eq!(pick("Hogwarts Legacy Deluxe Edition", json!([app(990080, "Hogwarts Legacy")])).as_deref(), Some("990080"));
        assert_eq!(pick("Age of Empires II: Definitive Edition", json!([app(221380, "Age of Empires II (2013)"), app(1, "Age of Empires II")])), None);
        // the exact name wins over a base-title match
        assert_eq!(pick("Control Ultimate Edition", json!([app(870780, "Control Ultimate Edition"), app(2, "Control")])).as_deref(), Some("870780"));
        // two different apps with the same name: ambiguous, no badge
        assert_eq!(pick("Doom", json!([app(2280, "DOOM"), app(379720, "DOOM")])), None);
        assert_eq!(pick("Doom", json!([app(2280, "DOOM"), app(2280, "Doom")])).as_deref(), Some("2280"));
        // two different apps equal only after the suffix is dropped: ambiguous too
        assert_eq!(pick("Hades Deluxe Edition", json!([app(1, "Hades Gold Edition"), app(2, "Hades Standard Edition")])), None);
        // only apps with a numeric id count; garbage never matches
        assert_eq!(pick("Hades", json!([{"type": "sub", "id": 1, "name": "Hades"}, {"type": "app", "id": "x", "name": "Hades"}])), None);
        assert_eq!(super::pick_steam_match("Hades", &json!({"items": "nope"})), None);
        assert_eq!(super::pick_steam_match("Hades", &json!(null)), None);
        assert_eq!(pick("™", json!([app(1, "")])), None);
    }

    #[test]
    fn protondb_tier_is_a_known_rating_only() {
        let tier = |body: &str| super::parse_protondb(&serde_json::from_str(body).unwrap());
        assert_eq!(tier(r#"{"tier":"platinum","total":756,"trendingTier":"gold"}"#).as_deref(), Some("platinum"));
        assert_eq!(tier(r#"{"tier":"borked"}"#).as_deref(), Some("borked"));
        assert_eq!(tier(r#"{"tier":"pending","total":1}"#), None);
        assert_eq!(tier(r#"{"tier":"<b>x</b>"}"#), None); // never pass arbitrary text on to the UI
        assert_eq!(tier("{}"), None);
    }

    #[test]
    fn appdetails_is_dlc_parses_type() {
        assert_eq!(super::appdetails_is_dlc(r#"{"10":{"success":true,"data":{"type":"game"}}}"#), Some(false));
        assert_eq!(super::appdetails_is_dlc(r#"{"5007040":{"success":true,"data":{"type":"dlc"}}}"#), Some(true));
        assert_eq!(super::appdetails_is_dlc(r#"{"5007040":{"success":false}}"#), None);
    }

    #[test]
    fn gamerpower_titles_are_cleaned() {
        assert_eq!(super::gp_title("Agent A: A puzzle in disguise (Epic Games) Giveaway"), "Agent A: A puzzle in disguise");
        assert_eq!(super::gp_title("Bad Cheese (Epic Games)"), "Bad Cheese");
        assert_eq!(super::gp_title("Foo (Steam) Giveaway"), "Foo");
        assert_eq!(super::gp_title("Voidtrain - Big Catch (DLC) Giveaway"), "Voidtrain - Big Catch");
        assert_eq!(super::gp_title("RIDE 6 Welcome Bikes Pack Steam Key Giveaway"), "RIDE 6 Welcome Bikes Pack");
    }

    #[test]
    fn gamerpower_titles_keep_their_own_words() {
        assert_eq!(super::gp_title("Café Noir (Epic Games) Giveaway"), "Café Noir");
        assert_eq!(super::gp_title("Foo (Steam) Key Giveaway"), "Foo");
        assert_eq!(super::gp_title("Not A Giveaway Indeed"), "Not A Giveaway Indeed"); // only a trailing giveaway is noise
        assert_eq!(super::gp_title("Plain Title"), "Plain Title");
    }

    #[test]
    fn gamerpower_rows_without_a_title_or_an_id_are_skipped() {
        let body = r#"[{"title":"No Id","status":"Active","platforms":"PC"},
                       {"id":5,"title":"No Platform","status":"Active","platforms":"PC"},
                       {"id":6,"title":"Free Game","status":"Active","platforms":"PC, GOG","end_date":"N/A"}]"#;
        let v = super::parse_gamerpower(body, "gp-", "free").unwrap();
        assert_eq!(v.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["gp-5", "gp-6"]);
        assert_eq!(v[0].source, "other"); // no store in the platform list
        assert_eq!(v[1].source, "gog");
        assert!(v[1].end_date.is_none()); // "N/A" is not a date
    }

    #[test]
    fn html_entities_in_titles_are_decoded() {
        assert_eq!(super::unescape("Hades &amp; Co"), "Hades & Co");
        assert_eq!(super::unescape("&lt;Tag&gt;"), "<Tag>");
        assert_eq!(super::unescape("&quot;quoted&quot; &amp; &#39;single&#39;"), "\"quoted\" & 'single'");
        assert_eq!(super::unescape("Trade &trade; Mark &reg; 2026 &copy;"), "Trade ™ Mark ® 2026 ©");
        assert_eq!(super::unescape("plain"), "plain");
        assert_eq!(super::unescape("&amp;lt;b&amp;gt; &amp;amp;"), "&lt;b&gt; &amp;"); // decoded once, not twice
    }

    #[test]
    fn titles_are_encoded_before_they_go_into_a_url() {
        assert_eq!(super::urlenc("Portal 2"), "Portal+2");
        assert_eq!(super::urlenc("a/b"), "a%2Fb");
        assert_eq!(super::urlenc("a&b=c"), "a%26b%3Dc");
        assert_eq!(super::urlenc("ü"), "%C3%BC");
    }

    #[test]
    fn prices_are_read_from_numbers_or_strings() {
        use serde_json::json;
        assert_eq!(super::f(&json!(5)), 5.0);
        assert_eq!(super::f(&json!("5.50")), 5.5);
        assert_eq!(super::f(&json!("n/a")), 0.0);
        assert_eq!(super::f(&json!(null)), 0.0);
        assert_eq!(super::f(&json!(true)), 0.0);
        assert_eq!(super::s(&json!("x")).as_deref(), Some("x"));
        assert_eq!(super::s(&json!(5)), None);
    }

    fn search_body(html: &str) -> String {
        serde_json::json!({"results_html": html}).to_string()
    }

    /// Fixed poll time for the Epic fixtures: 2026-10-20 00:00 UTC in ms.
    fn at(day: (i64, u32, u32)) -> u64 { crate::days_from_civil(day) as u64 * 86_400_000 }

    #[test]
    fn steam_free_to_keep_parses_search_html() {
        let html = r#"
<a data-ds-appid="1091500"><img src="https://cdn.example/c.jpg"><span class="title">Hades &amp; Co </span>
<div data-price-final="0"><div data-discount="100"><div class="discount_original_price">$9.99</div></div></div></a>
<a data-ds-appid="10"><span class="title">Half Off</span><div data-price-final="500" data-discount="50"><div class="discount_original_price">$10.00</div></div></a>
<a data-ds-appid="20"><span class="title">Free To Play</span><div data-discount="100" data-price-final="0"></div></a>"#;
        let v = super::parse_steam_free_to_keep(&search_body(html)).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].id, "steam-ftk-1091500");
        assert_eq!(v[0].title, "Hades & Co");
        assert_eq!(v[0].app_id.as_deref(), Some("1091500"));
        assert_eq!(v[0].source, "steam");
        assert_eq!(v[0].kind, "free");
        assert_eq!(v[0].url, "https://store.steampowered.com/app/1091500");
        assert_eq!(v[0].image.as_deref(), Some("https://cdn.example/c.jpg"));
        assert!(v[0].end_date.is_none());
        assert!(super::parse_steam_free_to_keep("{}").is_err());
        assert!(super::parse_steam_free_to_keep("not json").is_err());
    }

    #[test]
    fn steam_sales_parses_search_html() {
        let html = r#"
<a data-ds-appid="1091500"><img src="https://cdn.example/c.jpg"><span class="title">Hades &amp; Co</span>
<div data-discount="50" data-price-final="50000"><div class="discount_original_price">$1,000.00</div></div></a>
<a data-ds-appid="2"><span class="title">Fallback</span><div data-discount="25" data-price-final="750"></div></a>
<a data-ds-appid="1"><span class="title">No Cut</span><div data-discount="0" data-price-final="100"></div></a>"#;
        let v = super::parse_steam_sales(&search_body(html)).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].id, "steam-1091500");
        assert_eq!(v[0].title, "Hades & Co");
        assert_eq!(v[0].shop, "Steam");
        assert_eq!(v[0].cut, 50);
        assert_eq!(v[0].price, 500.0);
        assert_eq!(v[0].regular, 1000.0);
        assert_eq!(v[0].app_id.as_deref(), Some("1091500"));
        assert_eq!(v[0].url, "https://store.steampowered.com/app/1091500");
        assert_eq!(v[0].image.as_deref(), Some("https://cdn.example/c.jpg"));
        assert_eq!(v[1].id, "steam-2");
        assert_eq!(v[1].title, "Fallback");
        assert_eq!(v[1].cut, 25);
        assert_eq!(v[1].price, 7.5);
        assert_eq!(v[1].regular, 10.0);
        assert!(v[1].image.is_none());
        assert!(super::parse_steam_sales("{}").is_err());
        assert!(super::parse_steam_sales("not json").is_err());
    }

    #[test]
    fn steam_sales_never_show_a_nan_regular_price() {
        let html = r#"<a data-ds-appid="440"><span class="title">Team Fortress 2</span><div data-discount="100" data-price-final="0"></div></a>"#;
        let v = super::parse_steam_sales(&search_body(html)).unwrap();
        assert_eq!(v[0].regular, 0.0);
    }

    #[test]
    fn gog_sales_parses_catalog() {
        let body = r#"{
            "products": [
                {"id":"1454315831","title":"The Witcher 3","storeLink":"https://www.gog.com/en/game/the_witcher_3_wild_hunt","coverHorizontal":"https://images.gog.com/cover.jpg","price":{"finalMoney":{"amount":"5.00"},"baseMoney":{"amount":"10.00"},"discount":"-50%"}},
                {"id":"999","title":"No Link","price":{"finalMoney":{"amount":"1.00"},"baseMoney":{"amount":"2.00"},"discount":"-50%"}}
            ]
        }"#;
        let v = super::parse_gog_sales(body).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].id, "gog-1454315831");
        assert_eq!(v[0].title, "The Witcher 3");
        assert_eq!(v[0].shop, "GOG");
        assert_eq!(v[0].url, "https://www.gog.com/en/game/the_witcher_3_wild_hunt");
        assert_eq!(v[0].image.as_deref(), Some("https://images.gog.com/cover.jpg"));
        assert_eq!(v[0].cut, 50);
        assert_eq!(v[0].price, 5.0);
        assert_eq!(v[0].regular, 10.0);
        assert!(v[0].app_id.is_none());
        assert!(super::parse_gog_sales("nope").is_err());
        assert!(super::parse_gog_sales("{}").is_err());
        assert!(super::parse_gog_sales(r#"{"products":[]}"#).unwrap().is_empty());
    }

    #[test]
    fn gog_lookup_requires_an_exact_trimmed_case_insensitive_title() {
        use serde_json::json;
        let v = json!({"products": [
            {"id":"12", "title":"  The Witcher 3  ", "slug":"witcher-3"},
            {"id":"13", "title":"The Witcher 3: Wild Hunt", "slug":"witcher-3-wild-hunt"}
        ]});
        assert_eq!(super::parse_gog_product(&v, " the witcher 3 "), Some("12".into()));
        assert_eq!(super::parse_gog_product(&v, "Witcher 3"), None);
    }

    #[test]
    fn epic_free_parses_promotions() {
        let body = r#"{
            "data": {"Catalog": {"searchStore": {"elements": [
                {"title":"Control","id":"offer1","productSlug":"control/home",
                 "promotions":{"promotionalOffers":[{"promotionalOffers":[{"endDate":"2026-10-22T15:00:00.000Z","discountSetting":{"discountPercentage":0}}]}]},
                 "keyImages":[{"type":"Thumbnail","url":"https://cdn.example/thumb.jpg"}]},
                {"title":"Not Free","id":"offer2",
                 "promotions":{"promotionalOffers":[{"promotionalOffers":[{"discountSetting":{"discountPercentage":20}}]}]}}
            ]}}}
        }"#;
        let v = super::parse_epic_free_at(body, at((2026, 10, 20))).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].id, "epic-offer1");
        assert_eq!(v[0].title, "Control");
        assert_eq!(v[0].source, "epic");
        assert_eq!(v[0].kind, "free");
        assert_eq!(v[0].end_date.as_deref(), Some("2026-10-22T15:00:00.000Z"));
        assert_eq!(v[0].url, "https://store.epicgames.com/p/control");
        assert_eq!(v[0].image.as_deref(), Some("https://cdn.example/thumb.jpg"));
        assert!(v[0].app_id.is_none());
        assert!(super::parse_epic_free("nope").is_err());
        assert!(super::parse_epic_free("{}").is_err());
        assert!(super::parse_epic_free(r#"{"data":{"Catalog":{"searchStore":{"elements":[]}}}}"#).unwrap().is_empty());
    }

    #[test]
    fn epic_free_falls_back_to_wide_art_when_the_thumbnail_is_missing() {
        // Some giveaways ship no "Thumbnail" keyImage at all; the card must still get an image
        let body = r#"{"data":{"Catalog":{"searchStore":{"elements":[
            {"title":"No Thumb","id":"nt1","productSlug":"no-thumb",
             "promotions":{"promotionalOffers":[{"promotionalOffers":[
                {"endDate":"2026-12-01T15:00:00.000Z","discountSetting":{"discountPercentage":0}}]}]},
             "keyImages":[{"type":"OfferImageWide","url":"https://cdn.example/wide.jpg"},{"type":"OfferImageTall","url":"https://cdn.example/tall.jpg"}]}
        ]}}}}"#;
        let v = super::parse_epic_free_at(body, at((2026, 10, 20))).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].image.as_deref(), Some("https://cdn.example/wide.jpg"));
        // The upcoming parser falls back the same way
        let up = super::parse_epic_upcoming_at(body, at((2026, 10, 20))).unwrap();
        assert!(up.is_empty());
    }

    #[test]
    fn epic_free_finds_the_free_window_among_current_discounts() {
        // An element can carry several current windows (a plain discount and the giveaway):
        // any window at 0% makes it free now, like the upcoming parser
        let body = r#"{"data":{"Catalog":{"searchStore":{"elements":[
            {"title":"Overlap","id":"o1","productSlug":"overlap",
             "promotions":{"promotionalOffers":[{"promotionalOffers":[
                {"endDate":"2026-12-01T15:00:00.000Z","discountSetting":{"discountPercentage":20}},
                {"endDate":"2026-12-08T15:00:00.000Z","discountSetting":{"discountPercentage":0}}]}]}}
        ]}}}}"#;
        let v = super::parse_epic_free_at(body, at((2026, 10, 20))).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].id, "epic-o1");
        assert_eq!(v[0].end_date.as_deref(), Some("2026-12-08T15:00:00.000Z"));
        // A discounted-only element is still not free
        assert!(super::parse_epic_free(r#"{"data":{"Catalog":{"searchStore":{"elements":[
            {"title":"Paid","id":"o2","promotions":{"promotionalOffers":[{"promotionalOffers":[
                {"endDate":"e","discountSetting":{"discountPercentage":20}}]}]}}
        ]}}}}"#).unwrap().is_empty());
    }

    #[test]
    fn epic_upcoming_keeps_only_free_offers() {
        let body = r#"{
            "data": {"Catalog": {"searchStore": {"elements": [
                {"title":"Control","id":"offer1","productSlug":"control/home",
                 "promotions":{"promotionalOffers":[{"promotionalOffers":[{"startDate":"2026-10-15T15:00:00.000Z","endDate":"2026-10-22T15:00:00.000Z","discountSetting":{"discountType":"PERCENTAGE","discountPercentage":0}}]}],"upcomingPromotionalOffers":[]}},
                {"title":"Hades","id":"offer2","catalogNs":{"mappings":[{"pageSlug":"hades","pageType":"productHome"}]},
                 "keyImages":[{"type":"OfferImageWide","url":"https://cdn.example/wide.jpg"},{"type":"Thumbnail","url":"https://cdn.example/hades.jpg"}],
                 "promotions":{"promotionalOffers":[],"upcomingPromotionalOffers":[{"promotionalOffers":[{"startDate":"2026-10-22T15:00:00.000Z","endDate":"2026-10-29T15:00:00.000Z","discountSetting":{"discountType":"PERCENTAGE","discountPercentage":0}}]}]}},
                {"title":"Half Price","id":"offer3","productSlug":"half-price",
                 "promotions":{"promotionalOffers":[],"upcomingPromotionalOffers":[{"promotionalOffers":[{"startDate":"2026-10-22T15:00:00.000Z","endDate":"2026-10-29T15:00:00.000Z","discountSetting":{"discountType":"PERCENTAGE","discountPercentage":50}}]}]}}
            ]}}}
        }"#;
        let now = super::parse_epic_free_at(body, at((2026, 10, 20))).unwrap();
        assert_eq!(now.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["epic-offer1"]);
        let next = super::parse_epic_upcoming_at(body, at((2026, 10, 20))).unwrap();
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].id, "epic-next-offer2");
        assert_eq!(next[0].title, "Hades");
        assert_eq!(next[0].kind, "upcoming");
        assert_eq!(next[0].starts.as_deref(), Some("2026-10-22T15:00:00.000Z"));
        assert_eq!(next[0].url, "https://store.epicgames.com/p/hades");
        assert_eq!(next[0].image.as_deref(), Some("https://cdn.example/hades.jpg"));
        assert!(super::parse_epic_upcoming("nope").is_err());
    }

    #[test]
    fn epic_free_rejects_errors_without_elements() {
        // HTTP 200 + GraphQL errors + no elements is a failure, not "no free games"
        // (returning empty would drop the cached current/upcoming games).
        let err = super::parse_epic_free(r#"{"data":null,"errors":[{"message":"boom"}]}"#).unwrap_err();
        assert!(!err.contains("boom"), "{err}"); // static message, no remote text
        assert!(super::parse_epic_free(r#"{"data":{"Catalog":{"searchStore":null}},"errors":[{"message":"boom"}]}"#).is_err());
        assert!(super::parse_epic_free(r#"{"data":{"Catalog":{"searchStore":{"elements":[{"id":"1","title":"Game","promotions":null}]}}},"errors":[{}]}"#).is_err());
        // A legitimate empty list (no errors) stays Ok(empty).
        assert!(super::parse_epic_free(r#"{"data":{"Catalog":{"searchStore":{"elements":[]}}}}"#).unwrap().is_empty());
        // Partial data is kept: usable elements alongside errors still parse.
        let partial = r#"{"data":{"Catalog":{"searchStore":{"elements":[{"title":"Control","id":"offer1","productSlug":"control","promotions":{"promotionalOffers":[{"promotionalOffers":[{"discountSetting":{"discountPercentage":0}}]}]}}]}}},"errors":[{"message":"boom"}]}"#;
        let v = super::parse_epic_free(partial).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].title, "Control");
        let upcoming = partial.replacen("promotionalOffers", "upcomingPromotionalOffers", 1);
        assert!(super::parse_epic_free(&upcoming).unwrap().is_empty());
        assert_eq!(super::parse_epic_upcoming(&upcoming).unwrap().len(), 1);
    }

    #[test]
    fn epic_free_skips_a_window_whose_end_is_past() {
        // A 0% window whose endDate already passed is not "free now" (a stale window lingers in
        // the list around the weekly switch): no card, no notification. The percentage may be
        // a string; a date-only end lasts through that day; a missing/unreadable end is kept.
        let el = |id: &str, end: Option<&str>, pct: serde_json::Value| {
            let end = end.map(|e| format!(r#""endDate":"{e}","#)).unwrap_or_default();
            format!(r#"{{"title":"T{id}","id":"{id}","productSlug":"{id}","promotions":{{"promotionalOffers":[{{"promotionalOffers":[{{{end}"discountSetting":{{"discountPercentage":{pct}}}}}]}}]}}}}"#)
        };
        let body = format!(r#"{{"data":{{"Catalog":{{"searchStore":{{"elements":[{},{},{},{},{}]}}}}}}}}"#,
            el("past", Some("2026-10-19T15:00:00.000Z"), serde_json::json!(0)),
            el("future_str", Some("2026-10-22T15:00:00.000Z"), serde_json::json!("0")),
            el("today_date_only", Some("2026-10-20"), serde_json::json!(0.0)),
            el("yesterday_date_only", Some("2026-10-19"), serde_json::json!(0)),
            el("no_end", None, serde_json::json!(0)));
        let v = super::parse_epic_free_at(&body, at((2026, 10, 20))).unwrap();
        assert_eq!(v.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["epic-future_str", "epic-today_date_only", "epic-no_end"]);
        // the upcoming parser applies the same end check
        let up_body = format!(r#"{{"data":{{"Catalog":{{"searchStore":{{"elements":[{}]}}}}}}}}"#,
            el("next", Some("2026-10-29T15:00:00.000Z"), serde_json::json!(0)).replacen("promotionalOffers", "upcomingPromotionalOffers", 1));
        assert_eq!(super::parse_epic_upcoming_at(&up_body, at((2026, 10, 20))).unwrap().len(), 1);
        let up_past = format!(r#"{{"data":{{"Catalog":{{"searchStore":{{"elements":[{}]}}}}}}}}"#,
            el("old", Some("2026-10-21T15:00:00.000Z"), serde_json::json!(0)).replacen("promotionalOffers", "upcomingPromotionalOffers", 1));
        assert!(super::parse_epic_upcoming_at(&up_past, at((2026, 10, 22))).unwrap().is_empty());
        // the stamp reader itself
        let now = at((2026, 10, 20)) + 12 * 3_600_000; // 2026-10-20 12:00 UTC
        assert!(super::iso8601_past("2026-10-20T11:59:59.000Z", now));
        assert!(!super::iso8601_past("2026-10-20T12:00:00.000Z", now));
        assert!(!super::iso8601_past("2026-10-20T23:00:00.000Z", now));
        assert!(super::iso8601_past("2026-10-19", now));       // date-only: before today
        assert!(!super::iso8601_past("2026-10-20", now));       // date-only: lasts through today
        assert!(!super::iso8601_past("soon", now));             // unreadable: kept
        assert!(!super::iso8601_past("", now));
        assert!(!super::iso8601_past("2026-1", now));
        assert!(!super::iso8601_past("2026-10-20Txx:yy:zz.000Z", now)); // unreadable time: not midnight, kept
        assert!(!super::iso8601_past("2026-10-20X15:00:00.000Z", now)); // no 'T': not a stamp, kept
        assert!(!super::iso8601_past("9999999999T00:00:00.000Z", now)); // absurd year: kept, no overflow
        assert!(super::iso8601_past("1969-12-31T00:00:00Z", now));
        assert!(!super::iso8601_past("2026-10-20T15:00:00.000Z", at((2026, 10, 20)))); // future time that day
    }

    #[test]
    fn steam_featured_accepts_numeric_string_prices() {
        use serde_json::json;
        let v = json!({
            "large_capsules": [
                {"id":1,"name":"Gift","final_price":"0","original_price":"1999"},
                {"id":2,"name":"Still Free","final_price":0,"original_price":"0"},   // permanent F2P: no pair
                {"id":3,"name":"Paid","final_price":"499","original_price":"999"},
                {"id":4,"name":"Neg","final_price":"-5","original_price":"100"}
            ],
            "featured_win": []
        });
        let v = super::parse_steam_featured(&v).unwrap();
        assert_eq!(v.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["steam-1"]);
    }

    #[test]
    fn steam_items_zero_final_without_a_discount_is_no_price_and_a_foreign_symbol_labels_the_currency() {
        use serde_json::json;
        let v = json!({"response": {"store_items": [
            {"appid":1,"name":"Garbled","best_purchase_option":{"final_price_in_cents":"0","discount_pct":0,"formatted_final_price":"$0.00"}},
            {"appid":2,"name":"Euro","best_purchase_option":{"final_price_in_cents":"199","original_price_in_cents":"999","discount_pct":80,"formatted_final_price":"1,99 €"}},
            {"appid":3,"name":"Usual","best_purchase_option":{"final_price_in_cents":"199","original_price_in_cents":"999","discount_pct":80,"formatted_final_price":"$1.99"}},
            {"appid":4,"name":"No Fmt","best_purchase_option":{"final_price_in_cents":"199","discount_pct":0}},
            {"appid":5,"name":"Rubles","best_purchase_option":{"final_price_in_cents":"199","discount_pct":0,"formatted_final_price":"199 RUB"}},
            {"appid":6,"name":"Aussie","best_purchase_option":{"final_price_in_cents":"199","discount_pct":0,"formatted_final_price":"A$ 1.99"}}
        ]}});
        let m = super::parse_steam_items(&v);
        // $0 with no discount: not a price (would read "Free" and fire a $0 target)
        assert!(m["1"].price.is_none());
        // a non-$ formatted price labels the currency, so USD-only checks skip the row
        assert_eq!(m["2"].price.as_ref().unwrap().currency.as_deref(), Some("€"));
        assert_eq!(m["2"].price.as_ref().unwrap().fin, 1.99);
        assert_eq!(m["3"].price.as_ref().unwrap().currency.as_deref(), Some("USD"));
        assert_eq!(m["4"].price.as_ref().unwrap().currency.as_deref(), Some("USD")); // no formatted price: the pinned US store
        // alphabetic markers are not USD either ("199 RUB", "A$ 1.99")
        assert_eq!(m["5"].price.as_ref().unwrap().currency.as_deref(), Some("RUB"));
        assert_eq!(m["6"].price.as_ref().unwrap().currency.as_deref(), Some("A$"));
    }

    #[test]
    fn steam_wishlist_ids_are_deduped_and_details_chunks_are_checked() {
        use serde_json::json;
        let v = json!({"response": {"items": [
            {"appid": 10, "priority": 1, "date_added": 5},
            {"appid": 10, "priority": 2, "date_added": 9},
            {"appid": 20, "priority": 0, "date_added": 7},
            {"appid": "not a number"}
        ]}});
        assert_eq!(super::parse_steam_wishlist_ids(&v).unwrap(), ["10", "20"]);
        // a details chunk with no store_items (or none for the requested ids) is an error-shaped
        // 200 answer: the call fails, so the poll keeps the last good wishlist rows
        assert!(super::steam_items_chunk(&json!({"response": {}})).is_err());
        assert!(super::steam_items_chunk(&json!({"response": {"store_items": []}})).is_err());
        assert!(super::steam_items_chunk(&json!({"response": {"store_items": "nope"}})).is_err());
        // entries present but nameless (a removed app, success:15) do NOT fail the chunk
        let nameless = super::steam_items_chunk(&json!({"response": {"store_items": [{"appid": 535230, "success": 15}]}})).unwrap();
        assert!(nameless.is_empty());
        // a partial answer keeps placeholder rows for the ids without details
        let info = std::collections::HashMap::from([("10".to_string(), super::SteamItem { name: "Portal".into(), price: None, image: "i".into() })]);
        let rows = super::wishlist_rows(vec!["10".into(), "20".into()], info);
        assert_eq!(rows.iter().map(|r| (r.id.as_str(), r.name.as_str())).collect::<Vec<_>>(), [("10", "Portal"), ("20", "App 20")]);
        assert!(rows[1].price_info.is_none());
        assert!(super::wishlist_rows(vec![], Default::default()).is_empty());
    }

    #[test]
    fn gamerpower_accepts_numeric_string_ids() {
        let body = r#"[
            {"id":"3100","title":"Hades (Steam) Giveaway","status":"Active","platforms":"PC, Steam","steam_appid":"1145360","open_giveaway_url":"u"},
            {"id":3101,"title":"Numeric","status":"Active","platforms":"PC","steam_appid":0},
            {"id":"garbage","title":"Bad Id","status":"Active","platforms":"PC"}
        ]"#;
        let v = super::parse_gamerpower(body, "gp-", "free").unwrap();
        assert_eq!(v.iter().map(|g| (g.id.as_str(), g.app_id.as_deref())).collect::<Vec<_>>(),
            [("gp-3100", Some("1145360")), ("gp-3101", None)]);
        // exact integers, no f64 round-trip; out-of-range and non-integer strings are rejected
        use serde_json::json;
        assert_eq!(super::u64_of(&json!(9007199254740993u64)), Some(9007199254740993));
        assert_eq!(super::u64_of(&json!("3100")), Some(3100));
        assert_eq!(super::u64_of(&json!("1e300")), None);
        assert_eq!(super::u64_of(&json!("-5")), None);
        assert_eq!(super::u64_of(&json!(3100.5)), None);
        assert_eq!(super::u64_of(&json!(null)), None);
    }

    #[test]
    fn gog_sales_skip_non_usd_rows_and_accept_a_numeric_discount() {
        let row = |id: &str, cur: &str, disc: serde_json::Value| format!(
            r#"{{"id":"{id}","title":"T{id}","storeLink":"https://www.gog.com/en/game/t{id}","price":{{"finalMoney":{{"amount":"5.00","currency":"{cur}"}},"baseMoney":{{"amount":"10.00","currency":"{cur}"}},"discount":{disc}}}}}"#);
        let body = format!(r#"{{"products":[{},{},{}]}}"#,
            row("1", "USD", serde_json::json!("-50%")),
            row("2", "EUR", serde_json::json!("-50%")),   // another currency: amounts would print as dollars
            row("3", "USD", serde_json::json!(-50)));       // a bare number, sign included
        let v = super::parse_gog_sales(&body).unwrap();
        assert_eq!(v.iter().map(|d| (d.id.as_str(), d.cut)).collect::<Vec<_>>(), [("gog-1", 50), ("gog-3", 50)]);
        // no currency field at all: the pinned USD request, kept
        let plain = r#"{"products":[{"id":"4","title":"T4","storeLink":"https://www.gog.com/en/game/t4","price":{"finalMoney":{"amount":"5.00"},"baseMoney":{"amount":"10.00"},"discount":"-50%"}}]}"#;
        assert_eq!(super::parse_gog_sales(plain).unwrap().len(), 1);
        // products came back but ALL were in another currency: an error, not an empty sales list
        // (the poll then keeps the last good list instead of silently blanking it)
        let all_eur = format!(r#"{{"products":[{},{}]}}"#,
            row("5", "EUR", serde_json::json!("-50%")), row("6", "EUR", serde_json::json!("-30%")));
        let e = super::parse_gog_sales(&all_eur).unwrap_err();
        assert!(e.contains("other than USD"), "{e}");
        // a mixed list is fine: the USD rows parse, the foreign one is skipped
        let mixed = format!(r#"{{"products":[{},{}]}}"#, row("7", "USD", serde_json::json!("-50%")), row("8", "EUR", serde_json::json!("-50%")));
        assert_eq!(super::parse_gog_sales(&mixed).unwrap().iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["gog-7"]);
    }

    #[test]
    fn the_release_check_needs_the_tag_redirect() {
        assert!(super::release_tag_redirect(super::RELEASES, &format!("{}/tag/v0.10.6", super::RELEASES)));
        let req = format!("{}/latest", super::RELEASES);
        // a 200 HTML page served at the requested URL (a portal) is not "up to date"
        assert!(!super::release_tag_redirect(super::RELEASES, &req));
        // nor is a redirect to a login page or another repo's tag after a rename
        assert!(!super::release_tag_redirect(super::RELEASES, "https://github.com/login?returnTo=/x"));
        assert!(!super::release_tag_redirect(super::RELEASES, "https://github.com/SomeoneElse/dealdrop/releases/tag/v9.9.9"));
    }

    #[test]
    fn gamerpower_drops_a_giveaway_past_its_end_date() {
        let game = |id: &str, end: Option<&str>| super::Free { id: id.into(), end_date: end.map(str::to_string), ..Default::default() };
        let today = crate::days_from_civil((2026, 11, 5));
        let kept = super::open_on(vec![
            game("yesterday", Some("2026-11-04 23:59:00")),
            game("today", Some("2026-11-05 23:59:00")),
            game("tomorrow", Some("2026-11-06 00:00:00")),
            game("no end", None),
            game("unreadable", Some("soon")),
            game("multibyte", Some("2026-11-0é")),
        ], today);
        let ids: Vec<_> = kept.iter().map(|g| g.id.as_str()).collect();
        assert_eq!(ids, ["today", "tomorrow", "no end", "unreadable", "multibyte"]);
    }

    #[test]
    fn gamerpower_parses_giveaways() {
        let body = r#"[
            {"id":3100,"title":"Hades (Steam) Giveaway","status":"Active","platforms":"PC, Steam","end_date":"2026-10-24 23:59:59","steam_appid":1145360,"open_giveaway_url":"https://www.gamerpower.com/open/hades","thumbnail":"https://www.gamerpower.com/thumb.jpg"},
            {"id":3101,"title":"Old (Epic Games)","status":"Ended","platforms":"PC, Epic Games Store","end_date":"N/A"}
        ]"#;
        let v = super::parse_gamerpower(body, "gp-", "free").unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].id, "gp-3100");
        assert_eq!(v[0].title, "Hades");
        assert_eq!(v[0].source, "steam");
        assert_eq!(v[0].app_id.as_deref(), Some("1145360"));
        assert_eq!(v[0].end_date.as_deref(), Some("2026-10-24 23:59:59"));
        assert_eq!(v[0].url, "https://www.gamerpower.com/open/hades");
        assert_eq!(v[0].image.as_deref(), Some("https://www.gamerpower.com/thumb.jpg"));
        assert_eq!(v[0].kind, "free");
        assert!(super::parse_gamerpower("nope", "gp-", "free").is_err());
        assert!(super::parse_gamerpower(r#"{"status":0}"#, "gp-", "free").is_err());
        assert!(super::parse_gamerpower("[]", "gp-", "free").unwrap().is_empty());
        let loot = r#"[{"id":3818,"title":"Squad Weapon Skins - Recon Team Pack (Steam) Giveaway","type":"DLC","status":"Active","platforms":"PC, Steam","end_date":"N/A","open_giveaway_url":"https://www.gamerpower.com/open/squad"}]"#;
        let v = super::parse_gamerpower(loot, "gp-loot-", "loot").unwrap();
        assert_eq!((v[0].id.as_str(), v[0].title.as_str(), v[0].kind.as_str()), ("gp-loot-3818", "Squad Weapon Skins - Recon Team Pack", "loot"));
        assert_eq!((v[0].source.as_str(), v[0].end_date.as_deref()), ("steam", None));
    }

    #[test]
    fn gamerpower_epic_platform_is_an_epic_item() {
        // GamerPower lists the store in `platforms` ("PC, Epic Games Store"); the card links to
        // gamerpower.com, so the UI must treat it as Epic for the launcher button (open_deal_in_app
        // looks the product up by title via epic_product_for_title).
        let body = r#"[
            {"id":3876,"title":"Wondering Heart (Epic Games) Giveaway","worth":"$4.99","status":"Active","platforms":"PC, Epic Games Store","end_date":"2027-01-09 23:59:00","open_giveaway_url":"https://www.gamerpower.com/open/wondering-heart-epic-games-giveaway"},
            {"id":3878,"title":"TTPK (Stove) Giveaway","status":"Active","platforms":"PC","open_giveaway_url":"https://www.gamerpower.com/open/ttpk-stove-giveaway"}
        ]"#;
        let v = super::parse_gamerpower(body, "gp-", "free").unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].id.as_str(), v[0].title.as_str(), v[0].source.as_str()), ("gp-3876", "Wondering Heart", "epic"));
        assert_eq!(v[0].url, "https://www.gamerpower.com/open/wondering-heart-epic-games-giveaway");
        assert_eq!(v[0].app_id, None);
        assert_eq!((v[1].title.as_str(), v[1].source.as_str()), ("TTPK (Stove)", "other"));
    }

    #[test]
    fn broken_hot_deals_do_not_replace_the_last_list() {
        let body = r#"[{"dealID":"a","title":"Game","storeID":"1","salePrice":null,"normalPrice":"20.00"}]"#;
        assert!(super::parse_cheapshark_deals(body, &Default::default()).is_err());
    }

    #[test]
    fn broken_offers_do_not_rearm_a_hit_price_target() {
        use super::{Price, WishItem};
        use std::collections::{HashMap, HashSet};
        let stores = HashMap::from([("1".into(), "Steam".into())]);
        let targets = HashMap::from([("steam:620".into(), 5.0)]);
        let mut fired = HashMap::new();
        let offer = r#"{"36":{"deals":[{"dealID":"a","storeID":"1","price":"4.00"}]}}"#;
        let partial = r#"{"36":{"deals":[{"dealID":"a","price":null},{"dealID":"b","storeID":"1","price":"8.00"}]}}"#;
        for (body, expected_hits, stays_fired) in [
            (offer, 1, true), (r#"{"36":null}"#, 0, true), (offer, 0, true),
            (partial, 0, true), (offer, 0, true),
            (r#"{"36":{"deals":[]}}"#, 0, false), (offer, 1, true),
        ] {
            let mut rows = [WishItem {
                store: "steam".into(), id: "620".into(),
                price_info: Some(Price { fin: 10.0, currency: Some("USD".into()), ..Default::default() }),
                ..Default::default()
            }];
            let games = super::parse_cheapshark_games(body);
            let answered = super::assign_cheapest(&mut rows, &[(0, "36".into())], &games, &stores);
            let mut unanswered = HashSet::new();
            if answered.is_empty() { unanswered.insert(crate::sale_key(&rows[0])); }
            let (hits, next) = crate::target_hits(&rows, &targets, &fired, &[], &unanswered);
            assert_eq!(hits.len(), expected_hits, "{body}");
            assert_eq!(next.contains_key("steam:620"), stays_fired, "{body}");
            fired = next;
        }
    }

    #[test]
    fn a_partial_offer_list_can_trigger_a_new_target_once() {
        use super::{Cheapest, Price, WishItem};
        use std::collections::{HashMap, HashSet};
        let stores = HashMap::from([("1".into(), "GOG".into())]);
        let targets = HashMap::from([("steam:620".into(), 5.0)]);
        let games = super::parse_cheapshark_games(r#"{"36":{"deals":[
            {"dealID":"a","storeID":"1","price":null},
            {"dealID":"b","storeID":"1","price":"4.00"}
        ]}}"#);
        let mut rows = [WishItem {
            store: "steam".into(), id: "620".into(),
            price_info: Some(Price { fin: 10.0, currency: Some("USD".into()), ..Default::default() }),
            ..Default::default()
        }];
        let mut prev = rows.clone();
        prev[0].cheapest = Some(Cheapest { price: 8.0, ..Default::default() });
        let answered = super::assign_cheapest(&mut rows, &[(0, "36".into())], &games, &stores);
        assert!(answered.is_empty());
        crate::carry_cheapest(&mut rows, &prev, &[0]);
        let unanswered = HashSet::from([crate::sale_key(&rows[0])]);
        let (hits, fired) = crate::target_hits(&rows, &targets, &HashMap::new(), &[], &unanswered);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].1, 4.0);
        assert_eq!(rows[0].cheapest.as_ref().unwrap().store, "GOG");
        assert!(crate::target_hits(&rows, &targets, &fired, &[], &unanswered).0.is_empty());
    }

    #[test]
    fn broken_categories_do_not_seed_free_weekends_or_end_a_sale() {
        use serde_json::json;
        for v in [
            json!({"success": false}), json!({}), json!({"specials": {"items": null}}),
            json!({"specials":{"items":[7]}}),
            json!({"specials":{"items":[null]}, "coming_soon":{"items":[]}}),
        ] {
            let result = super::checked_categories(v);
            let (seed, _, _) = crate::priming_plan(false, &Default::default(), &[("steam-fw", result.is_ok())]);
            assert!(seed.is_empty(), "a failed response must leave the first real weekend list silent");
            assert!(result.is_err());
        }
        assert!(super::checked_categories(json!({"specials":{"items":[]}})).is_ok());
        let mixed = json!({"specials":{"items":[null, {"name":"Free Weekend","url":"https://store.steampowered.com/app/620"}]}});
        assert_eq!(super::steam_free_weekend_ids(&super::checked_categories(mixed).unwrap()), ["620"]);
    }

    #[test]
    fn broken_steam_wishlist_keeps_cached_games() {
        use serde_json::json;
        let prev = crate::Snapshot { wishlist: super::wishlist_rows(vec!["620".into()], Default::default()), ..Default::default() };
        for v in [json!({"error":"unavailable"}), json!({"response":{"items":null}}), json!({"response":{"items":[{}]}})] {
            let result = super::parse_steam_wishlist_ids(&v).map(|ids| super::wishlist_rows(ids, Default::default()));
            let mut errors = Default::default();
            let rows = crate::keep_or_fail(result, "steam", &prev, &mut errors);
            assert_eq!(rows.len(), 1, "{v}");
            assert!(crate::answered_rows(&rows, &errors).is_empty());
        }
        assert!(super::parse_steam_wishlist_ids(&json!({"response":{"items":[]}})).unwrap().is_empty());
    }

    #[test]
    fn cheapshark_parses_deals() {
        let body = r#"[
            {"dealID":"AbC","gameID":"10","title":"Hades","storeID":"1","salePrice":"5.00","normalPrice":"20.00","savings":"75.6","steamAppID":"1145360","thumb":"https://cdn.example/t.jpg","steamRatingText":"Overwhelmingly Positive","steamRatingPercent":"98","steamRatingCount":"250000"},
            {"dealID":"XyZ","gameID":"11","title":"Loose","storeID":"9","salePrice":"3.00","normalPrice":"3.00","savings":"0","steamAppID":"0","steamRatingText":null,"steamRatingPercent":"0","steamRatingCount":"0"}
        ]"#;
        let stores = std::collections::HashMap::from([("1".into(), "Steam".into())]);
        let v = super::parse_cheapshark_deals(body, &stores).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].id, "AbC");
        assert_eq!(v[0].title, "Hades");
        assert_eq!(v[0].shop, "Steam");
        assert_eq!(v[0].url, "https://www.cheapshark.com/redirect?dealID=AbC");
        assert_eq!(v[0].cut, 76);
        assert_eq!(v[0].price, 5.0);
        assert_eq!(v[0].regular, 20.0);
        assert_eq!(v[0].lowest, None);
        assert_eq!(v[0].app_id.as_deref(), Some("1145360"));
        assert_eq!(v[0].image.as_deref(), Some("https://cdn.example/t.jpg"));
        assert_eq!(v[1].shop, "store");
        assert_eq!(v[1].app_id, None);
        assert_eq!(v[1].url, "https://www.cheapshark.com/redirect?dealID=XyZ");
        assert_eq!(v[0].rating, Some(98));
        assert_eq!(v[0].rating_text.as_deref(), Some("Overwhelmingly Positive"));
        assert_eq!((v[1].rating, v[1].rating_text.as_deref()), (None, None));
        assert!(super::parse_cheapshark_deals("nope", &stores).is_err());
        assert!(super::parse_cheapshark_deals("{}", &stores).is_err());
        assert!(super::parse_cheapshark_deals("[]", &stores).unwrap().is_empty());
        assert_eq!(super::cheapshark_deals_by_game(body).get("AbC").map(String::as_str), Some("10"));
        let history = r#"{"10":{"cheapestPriceEver":{"price":"4.25"}},"11":{"cheapestPriceEver":{"price":"2.50"}}}"#;
        assert_eq!(super::parse_cheapshark_lowest(history).get("10"), Some(&4.25));
    }

    #[test]
    fn wishlist_games_are_matched_by_game_id_from_the_ids_batch() {
        use super::{Price, WishItem};
        use std::collections::HashMap;
        // `games?steamAppID=620,400` answers only the FIRST appid's game (asserted by the
        // cheapshark_steamappid_list_answers_only_the_first_game_live smoke test), so appid → gameID
        // is one request per appid, cached by the caller. The batched `games?ids=` answer is keyed by
        // gameID and carries everything one item needs: cheapest, cheapestDealID, all-time low, deals.
        let item = |app: &str, fin: f64, discount: u32| WishItem {
            app_id: Some(app.into()),
            price_info: Some(Price { fin, discount, currency: Some("USD".into()), ..Default::default() }),
            ..Default::default()
        };
        let mut items = vec![item("620", 19.99, 50), item("400", 4.99, 0)];
        let app_games = HashMap::from([("620".to_string(), "36".to_string()), ("400".to_string(), "7".to_string())]);
        let resolved: Vec<(usize, String)> = vec![(0, app_games["620"].clone()), (1, app_games["400"].clone())];
        // The real batch shape: offers live in deals[] (price/retailPrice/savings/storeID/dealID);
        // there is no root cheapest/cheapestDealID.
        let body = r#"{
            "36": {"cheapestPriceEver": {"price": "8.00"}, "info": {"title": "Portal 2"},
                   "deals": [{"dealID": "d620b", "storeID": "2", "price": "12.49", "retailPrice": "19.99", "savings": "37"},
                             {"dealID": "d620", "storeID": "2", "price": "9.99", "retailPrice": "19.99", "savings": "50"}]},
            "7":  {"cheapestPriceEver": {},
                   "deals": [{"dealID": "d400", "storeID": "1", "price": "1.99", "retailPrice": "4.99", "savings": "60"}]}
        }"#;
        let games = super::parse_cheapshark_games(body);
        let stores = HashMap::from([("1".to_string(), "Steam".to_string()), ("2".to_string(), "GOG".to_string())]);
        let answered = super::assign_cheapest(&mut items, &resolved, &games, &stores);
        assert_eq!(answered, vec![0, 1], "every resolved game is answered, not just the first");
        // the cheapest offer is the minimum deals[].price (d620 at 9.99, not d620b at 12.49), kept with its dealID and store
        assert_eq!(items[0].cheapest.as_ref().map(|c| (c.store.as_str(), c.price, c.url.as_str())),
            Some(("GOG", 9.99, "https://www.cheapshark.com/redirect?dealID=d620")));
        assert_eq!(items[0].lowest, Some(8.0)); // on sale: lowest-ever tag
        assert_eq!(items[1].cheapest.as_ref().map(|c| (c.store.as_str(), c.price)), Some(("Steam", 1.99))); // 1.99 < 4.99
        assert_eq!(items[1].lowest, None); // not on sale: no lowest-ever tag
        // a game missing from the answer stays unanswered, so the poll keeps its earlier offer
        let answered = super::assign_cheapest(&mut items, &[(0, "999".to_string())], &games, &stores);
        assert!(answered.is_empty());
        // An unreadable price cannot confirm the end of the earlier offer.
        let bad = super::parse_cheapshark_games(r#"{"36": {"deals": [{"dealID": "d620", "storeID": "2", "price": "NaN"}]}}"#);
        let mut items = vec![item("620", 19.99, 50)];
        let answered = super::assign_cheapest(&mut items, &[(0, "36".to_string())], &bad, &stores);
        assert!(answered.is_empty());
        assert!(items[0].cheapest.is_none() && items[0].lowest.is_none());
        // a cheaper offer whose store is unknown is not answered (the poll keeps the earlier offer)
        let no_store = super::parse_cheapshark_games(r#"{"36": {"deals": [{"dealID": "d620", "storeID": "9", "price": "9.99"}]}}"#);
        let mut items = vec![item("620", 19.99, 50)];
        let answered = super::assign_cheapest(&mut items, &[(0, "36".to_string())], &no_store, &stores);
        assert!(answered.is_empty() && items[0].cheapest.is_none());
    }

    #[test] fn malformed_gameid_answers_are_errors_not_confident_negatives() {
        use serde_json::json;
        // an empty list is a genuine "no match"; anything malformed is an Err so it is retried
        // later instead of being cached as a confident "no game"
        assert_eq!(super::game_id_of_first(&json!([])).unwrap(), None);
        assert_eq!(super::game_id_of_first(&json!([{"gameID": "36"}])).unwrap().as_deref(), Some("36"));
        assert!(super::game_id_of_first(&json!({"error": "x"})).is_err());
        assert!(super::game_id_of_first(&json!([{}])).is_err());
        assert!(super::game_id_of_first(&json!([{"gameID": ""}])).is_err());
    }

    #[tokio::test] async fn rows_past_the_lookup_cap_count_as_answered_not_unanswered() {
        use super::{Price, WishItem};
        use std::collections::HashMap;
        // 251 eligible rows, no cached gameIDs: the first STEAM_LOOKUP_CAP get looked up (and are
        // unanswered here — no batch answers), the rest are past the cap and must NOT be
        // unanswered, so a price target on them re-arms on its own-store price; failed lookups
        // stay protected. No resolved games: no request is made.
        let mut items: Vec<WishItem> = (0..251).map(|i| WishItem {
            app_id: Some(format!("{i}")), name: format!("G{i}"),
            price_info: Some(Price { fin: 10.0, discount: 0, currency: Some("USD".into()), ..Default::default() }),
            ..Default::default()
        }).collect();
        let (_, unanswered) = super::attach_cheapest_in(&mut items, HashMap::new(), &HashMap::new(), &HashMap::new()).await;
        assert_eq!(unanswered.len(), super::STEAM_LOOKUP_CAP);
        assert!(!unanswered.contains(&250), "the row past the cap counts as answered: {unanswered:?}");
    }

    #[tokio::test] async fn a_cached_no_game_answer_counts_as_answered_not_unanswered() {
        use super::{Price, WishItem};
        use std::collections::HashMap;
        // A cached confident Ok(None) ("no such game on CheapShark") must count as answered, so a
        // price target on the item can re-arm on a higher own-store price; only a key absent from
        // the map (failed or deferred lookup) stays unanswered. No resolved games: no request.
        let mut items = vec![WishItem {
            app_id: Some("620".into()), name: "Portal 2".into(),
            price_info: Some(Price { fin: 20.0, discount: 0, currency: Some("USD".into()), ..Default::default() }),
            ..Default::default()
        }];
        let app_games: HashMap<String, Option<String>> = HashMap::from([("620".to_string(), None)]);
        let (_, unanswered) = super::attach_cheapest_in(&mut items, HashMap::new(), &app_games, &HashMap::new()).await;
        assert!(unanswered.is_empty(), "a cached no-game answer is an answer: {unanswered:?}");
        assert!(items[0].cheapest.is_none() && items[0].lowest.is_none());
        // an absent key (lookup failed or past the cap) is still unanswered
        let (_, unanswered) = super::attach_cheapest_in(&mut items, HashMap::new(), &HashMap::new(), &HashMap::new()).await;
        assert_eq!(unanswered, vec![0]);
    }

    #[tokio::test]
    async fn a_title_lookup_answer_is_keyed_by_the_store_title() {
        use super::{Price, WishItem};
        use std::collections::HashMap;
        // The poll caches CheapShark answers under the same key cs_lookup_keys returns. Looking
        // the answer up by a punctuation-stripped title would drop a found gameID.
        let mut items = vec![WishItem {
            store: "gog".into(), id: "1".into(), name: "The Witcher 3: Wild Hunt".into(),
            price_info: Some(Price { fin: 20.0, discount: 40, currency: Some("USD".into()), ..Default::default() }),
            ..Default::default()
        }];
        let title_games: HashMap<String, Option<String>> = HashMap::from([
            ("The Witcher 3: Wild Hunt".to_string(), None),
        ]);
        let (_, unanswered) = super::attach_cheapest_in(&mut items, HashMap::new(), &HashMap::new(), &title_games).await;
        assert!(unanswered.is_empty(), "the store title is the lookup key: {unanswered:?}");
        let stripped: HashMap<String, Option<String>> = HashMap::from([
            (super::norm_title("The Witcher 3: Wild Hunt"), None),
        ]);
        let (_, unanswered) = super::attach_cheapest_in(&mut items, HashMap::new(), &HashMap::new(), &stripped).await;
        assert_eq!(unanswered, vec![0], "a punctuation-stripped key is not the store title");
    }

    #[test]
    fn wishlist_gameid_lookup_keys_are_capped_and_most_discounted_first() {
        use super::{Price, WishItem};
        let item = |app: Option<&str>, name: &str, discount: u32, cur: &str| WishItem {
            app_id: app.map(str::to_string), name: name.into(),
            price_info: Some(Price { discount, currency: Some(cur.into()), ..Default::default() }),
            ..Default::default()
        };
        let items = vec![
            item(Some("1"), "A", 0, "USD"),
            item(None, "Epic Game", 50, "USD"),
            item(Some("2"), "B", 90, "USD"),
            item(None, "GOG Game", 10, "USD"),
            item(Some("3"), "C", 80, "EUR"),      // not USD: no lookup
            WishItem { app_id: None, name: "No Price".into(), ..Default::default() }, // no price: not USD-priced
        ];
        let (apps, titles) = super::cs_lookup_keys(&items);
        assert_eq!(apps, vec!["2", "1"]); // most discounted first
        assert_eq!(titles, vec!["Epic Game", "GOG Game"]);
        // the caps bound the `games?ids=` batches (25 ids per request)
        let many = (0..300).map(|i| item(Some(&i.to_string()), "x", (i % 100) as u32, "USD")).collect::<Vec<_>>();
        assert_eq!(super::cs_lookup_keys(&many).0.len(), super::STEAM_LOOKUP_CAP);
        let many_titles = (0..50).map(|i| item(None, &format!("T{i}"), i as u32, "USD")).collect::<Vec<_>>();
        assert_eq!(super::cs_lookup_keys(&many_titles).1.len(), super::TITLE_LOOKUP_CAP);
    }

    #[test]
    fn cheapshark_title_lookup_keeps_the_store_title() {
        use super::{Price, WishItem};
        // exact=1 matches CheapShark's stored title, punctuation included. A cache key that
        // stripped ":" / "'" would search "the witcher 3 wild hunt" and miss the game, then
        // remember that miss for a week — GOG/Epic wishlist rows would lose cheaper-store offers.
        let item = WishItem {
            name: "The Witcher 3: Wild Hunt".into(),
            price_info: Some(Price { discount: 40, currency: Some("USD".into()), fin: 20.0, ..Default::default() }),
            ..Default::default()
        };
        let (_, titles) = super::cs_lookup_keys(&[item]);
        assert_eq!(titles, vec!["The Witcher 3: Wild Hunt"]);
        assert_ne!(titles[0], super::norm_title("The Witcher 3: Wild Hunt"));
    }

    #[test]
    fn wishlist_lookups_take_the_most_discounted_first() {
        use super::{Price, WishItem};
        let item = |epic: bool, discount| WishItem { app_id: (!epic).then(|| "1".into()), price_info: Some(Price { discount, ..Default::default() }), ..Default::default() };
        // a discounted Epic game late in the list still gets one of the capped lookups
        let items = vec![item(true, 0), item(false, 90), item(true, 0), item(true, 50), item(true, 0), item(true, 75)];
        assert_eq!(super::most_discounted(&items, |w| w.app_id.is_none(), 3), vec![5, 3, 0]);
        assert_eq!(super::most_discounted(&items, |w| w.app_id.is_none(), 30), vec![5, 3, 0, 2, 4]);
    }

    #[test]
    fn sale_banners_map_to_theme_keys() {
        use serde_json::json;
        let key = |name: &str, url: &str| super::sale_from_banners(vec![json!({"name": name, "url": url})]).map(|s| s.key);
        assert_eq!(key("Steam Summer Sale", "https://store.steampowered.com/sale/summer2026"), Some("summer".into()));
        assert_eq!(key("Steam Fall Sale", "https://store.steampowered.com/sale/fall"), Some("autumn".into()));
        assert_eq!(key("Lunar New Year Sale", "https://store.steampowered.com/sale/lunarnewyear"), Some("lunar".into()));
        assert_eq!(key("Weekly Deals", "https://store.steampowered.com/sale/weekly"), None);
        assert_eq!(key("Summer Fest", "https://store.steampowered.com/sale/summerfest"), Some("summer".into()));
        // "fall" only as a word: a publisher spotlight is not the Autumn Sale (no notice, no theme)
        assert_eq!(key("Fallout Day Sale", "https://store.steampowered.com/sale/falloutday"), None);
        assert_eq!(key("Nightfall Sale", "https://store.steampowered.com/developer/nightfall/sale/x"), None);
        assert_eq!(key("Steam Autumn Sale", "https://store.steampowered.com/sale/autumn2026"), Some("autumn".into()));
        // a year-suffixed fall slug still names the season
        assert_eq!(key("Seasonal Sale", "https://store.steampowered.com/sale/fall2026"), Some("autumn".into()));
        // a season-less "Seasonal Sale" banner first does not hide the themed one after it
        let two = vec![json!({"name": "Seasonal Sale", "url": "https://store.steampowered.com/sale/seasonal"}),
                       json!({"name": "Steam Winter Sale", "url": "https://store.steampowered.com/sale/winter2026"})];
        assert_eq!(super::sale_from_banners(two).map(|s| s.key), Some("winter".into()));
        assert!(super::sale_from_banners(vec![]).is_none());
    }

    #[test]
    fn steam_sale_page_reads_spotlight_or_nothing() {
        // Trimmed featuredcategories shape: keys "0","1",…, id "cat_spotlight",
        // items {name, header_image, body, url}. specials items carry discount_percent.
        let sale = r#"{
            "0": {"id":"cat_spotlight","name":"Spotlights","items":[
                {"name":"Publisher Sale","header_image":"https://cdn.example/p.jpg","body":"","url":"https://store.steampowered.com/sale/wbpubsale2026"}
            ]},
            "1": {"id":"cat_spotlight","name":"Spotlights","items":[
                {"name":"Autumn Sale","header_image":"https://cdn.example/a.jpg","body":"","url":"https://store.steampowered.com/sale/autumn2026"}
            ]},
            "specials": {"id":"cat_specials","name":"Specials","items":[{"id":1,"discount_percent":10}]}
        }"#;
        let (on, live) = super::read_steam_sale(sale).unwrap();
        assert!(on);
        let live = live.unwrap();
        assert_eq!(live.key, "autumn");
        assert_eq!(live.name, "Autumn Sale");
        assert_eq!(live.url.as_deref(), Some("https://store.steampowered.com/sale/autumn2026"));

        let quiet = r#"{
            "0": {"id":"cat_spotlight","name":"Spotlights","items":[
                {"name":"Free Weekend","header_image":"https://cdn.example/f.jpg","body":"","url":"https://store.steampowered.com/app/313120"},
                {"name":"Publisher Sale","header_image":"https://cdn.example/p.jpg","body":"","url":"https://store.steampowered.com/sale/wbpubsale2026"}
            ]},
            "specials": {"id":"cat_specials","items":[
                {"discount_percent":70},{"discount_percent":75},{"discount_percent":85}
            ]}
        }"#;
        let (on, live) = super::read_steam_sale(quiet).unwrap();
        assert!(!on);
        assert!(live.is_none());

        // Steam's real specials on 12 June 2025 (Internet Archive), two weeks before the Summer Sale:
        // 8 of 10 at 50%+ off, and still an ordinary week
        let ordinary = r#"{"specials":{"id":"cat_specials","name":"Specials","items":[
            {"id":1551360,"discount_percent":50},{"id":886315,"discount_percent":50},{"id":1252652,"discount_percent":75},
            {"id":2504090,"discount_percent":10},{"id":1622910,"discount_percent":50},{"id":2050650,"discount_percent":50},
            {"id":235460,"discount_percent":60},{"id":132479,"discount_percent":60},{"id":1229490,"discount_percent":25},
            {"id":1659040,"discount_percent":60}
        ]}}"#;
        let (on, live) = super::read_steam_sale(ordinary).unwrap();
        assert!(!on);
        assert!(live.is_none());

        let (on, live) = super::read_steam_sale(r#"{"specials":"nope"}"#).unwrap();
        assert!(!on);
        assert!(live.is_none());
        assert!(super::read_steam_sale("{").is_none());
        assert!(super::read_steam_sale("").is_none());
        assert!(super::read_steam_sale("null").is_none());
        assert!(super::read_steam_sale("[1]").is_none());
    }

    #[test]
    fn steam_items_parses_store_browse() {
        use serde_json::json;
        // IStoreBrowseService/GetItems: string cents, discount_pct, asset manifest
        let v = json!({"response": {"store_items": [
            {"item_type":0,"id":620,"success":1,"name":"Portal 2","appid":620,
             "best_purchase_option":{"final_price_in_cents":"98","original_price_in_cents":"979","formatted_final_price":"$0.98","discount_pct":90},
             "assets":{"asset_url_format":"steam/apps/620/${FILENAME}?t=1745363004","header":"header.jpg","small_capsule":"capsule_231x87.jpg"}},
            {"id":440,"name":"Team Fortress 2","appid":440,"is_free":true,
             "assets":{"asset_url_format":"steam/apps/440/${FILENAME}","small_capsule":"capsule.jpg"}},
            {"id":10,"name":"Counter-Strike","best_purchase_option":{"final_price_in_cents":"999","original_price_in_cents":"1999","discount_pct":0}},
            {"id":999999,"success":2}
        ]}});
        let m = super::parse_steam_items(&v);
        assert_eq!(m.len(), 3);
        let p2 = &m["620"];
        assert_eq!(p2.name, "Portal 2");
        assert_eq!(p2.image, "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/620/header.jpg?t=1745363004");
        let pr = p2.price.as_ref().unwrap();
        assert_eq!((pr.discount, pr.fin, pr.initial), (90, 0.98, 9.79));
        assert_eq!(pr.formatted.as_deref(), Some("$0.98"));
        assert_eq!(pr.currency.as_deref(), Some("USD"));
        // Free-to-play: no purchase option → no price; small_capsule when there's no header
        assert!(m["440"].price.is_none());
        assert_eq!(m["440"].image, "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/440/capsule.jpg");
        // No discount: initial is the final price (original is ignored); no assets → legacy header; `id` when no `appid`
        let cs = m["10"].price.as_ref().unwrap();
        assert_eq!((cs.discount, cs.fin, cs.initial), (0, 9.99, 9.99));
        assert!(cs.formatted.is_none());
        assert_eq!(m["10"].image, super::steam_header("10"));
        assert!(super::parse_steam_items(&json!({"response": {}})).is_empty());
    }

    #[test]
    fn steam_featured_keeps_only_paid_games_at_zero() {
        use serde_json::json;
        let v = json!({
            "large_capsules": [
                {"id":1,"name":"Gift","final_price":0,"original_price":1999,"large_capsule_image":"https://cdn.example/l.jpg"}
            ],
            "featured_win": [
                {"id":2,"name":"Always Free","final_price":0,"original_price":0},
                {"id":3,"name":"Paid","final_price":499,"original_price":999},
                {"id":4,"name":"Also Gift","final_price":0,"original_price":499},
                {"name":"No Id","final_price":0,"original_price":499}
            ]
        });
        let v = super::parse_steam_featured(&v).unwrap();
        assert_eq!(v.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["steam-1", "steam-4"]);
        assert_eq!(v[0].title, "Gift");
        assert_eq!(v[0].url, "https://store.steampowered.com/app/1");
        assert_eq!(v[0].image.as_deref(), Some("https://cdn.example/l.jpg"));
        assert_eq!(v[0].app_id.as_deref(), Some("1"));
        assert_eq!((v[0].source.as_str(), v[0].kind.as_str()), ("steam", "free"));
        assert!(v[1].image.is_none());
        assert!(super::parse_steam_featured(&json!({})).is_err());
    }

    #[test]
    fn steam_free_weekend_ids_from_spotlights_and_coming_soon() {
        let fdc: serde_json::Value = serde_json::from_str(r#"{
            "0": {"id":"cat_spotlight","items":[
                {"name":"Free Weekend - Play Now","url":"https://store.steampowered.com/app/313120/?snr=1"},
                {"name":"FREE WEEKEND","url":"https://store.steampowered.com/sale/nolink"},
                {"name":"Autumn Sale","url":"https://store.steampowered.com/app/999"}
            ]},
            "1": {"id":"cat_spotlight","items":[{"name":"Free weekend","url":"https://store.steampowered.com/app/313120"}]},
            "coming_soon": {"items":[{"id":42,"discount_percent":100},{"id":43,"discount_percent":90}]}
        }"#).unwrap();
        assert_eq!(super::steam_free_weekend_ids(&fdc), ["313120", "42"]);
        assert!(super::steam_free_weekend_ids(&serde_json::json!({})).is_empty());
    }

    #[test]
    fn free_weekend_banners_are_found_outside_the_spotlight_too() {
        // The live featuredcategories has no cat_spotlight during major sales; a "Free Weekend"
        // banner sitting in any other cluster (top sellers, sale hero, …) must still be picked up.
        let fdc: serde_json::Value = serde_json::from_str(r#"{
            "top_sellers": {"id":"cat_topsellers","items":[
                {"name":"Steam Deck","url":"https://store.steampowered.com/app/1675200"},
                {"name":"Free Weekend: Painkiller","url":"https://store.steampowered.com/app/313120"}
            ]},
            "specials": {"id":"cat_specials","items":[{"id":7,"discount_percent":80}]}
        }"#).unwrap();
        assert_eq!(super::steam_free_weekend_ids(&fdc), ["313120"]);
        // a sale banner in another cluster is NOT a free weekend
        let sale_hero = serde_json::json!({"sale_hero": {"items": [{"name": "Winter Sale", "url": "https://store.steampowered.com/sale/winter2026"}]}});
        assert!(super::steam_free_weekend_ids(&sale_hero).is_empty());
    }

    #[test]
    fn free_weekend_cards_get_unique_placeholder_titles_when_a_name_is_missing() {
        // Two weekends at once while the name lookup only partly answered: both cards keep
        // their own title (dedupe is by title), so neither collapses into the other and both
        // can still notify.
        let names = std::collections::HashMap::from([("313120".to_string(), super::SteamItem {
            name: "Painkiller".into(), price: None, image: "img".into(),
        })]);
        let cards = super::free_weekend_cards(vec!["313120".into(), "42".into(), "999".into()], &names);
        assert_eq!(cards.iter().map(|c| (c.id.as_str(), c.title.as_str())).collect::<Vec<_>>(), [
            ("steam-fw-313120", "Painkiller"),
            ("steam-fw-42", "Free weekend (app 42)"),
            ("steam-fw-999", "Free weekend (app 999)"),
        ]);
        assert!(cards.iter().all(|c| c.app_id.is_some() && c.kind == "weekend" && c.url.contains("/app/")));
        assert_eq!(super::free_weekend_cards(vec![], &names).len(), 0);
    }

    #[test]
    fn steam_wishlist_orders_ranked_then_newest() {
        use serde_json::json;
        let v = json!({"response": {"items": [
            {"appid": 10, "priority": 0, "date_added": 100},
            {"appid": 20, "priority": 2, "date_added": 50},
            {"appid": 30, "priority": 0, "date_added": 300},
            {"appid": 40, "priority": 1, "date_added": 10},
            {"appid": 50},
            {"priority": 3}
        ]}});
        assert_eq!(super::parse_steam_wishlist_ids(&v).unwrap(), ["40", "20", "30", "10", "50"]);
        // Empty wishlist: Steam returns an empty response object
        assert!(super::parse_steam_wishlist_ids(&json!({"response": {}})).unwrap().is_empty());
    }

    #[test]
    fn steam_profile_xml_reads_name_avatar_and_privacy() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<profile><steamID64>76561197960287930</steamID64><steamID><![CDATA[[TAG] Rabscuttle ]]></steamID>
<privacyState>public</privacyState>
<avatarIcon><![CDATA[https://avatars.steamstatic.com/abc.jpg]]></avatarIcon>
<avatarMedium><![CDATA[https://avatars.steamstatic.com/abc_medium.jpg]]></avatarMedium></profile>"#;
        let (name, avatar) = super::parse_steam_profile(xml).unwrap();
        assert_eq!(name, "[TAG] Rabscuttle");
        assert_eq!(avatar.as_deref(), Some("https://avatars.steamstatic.com/abc_medium.jpg"));
        assert!(!super::profile_is_private(xml));
        // Plain text (no CDATA), no avatar
        let plain = "<profile><steamID>Bob</steamID><privacyState>Private</privacyState></profile>";
        assert_eq!(super::parse_steam_profile(plain), Some(("Bob".into(), None)));
        assert!(super::profile_is_private(plain));
        // Friends-only profiles hide the wishlist from the public API too, so they count as not public
        assert!(super::profile_is_private("<profile><privacyState>FriendsOnly</privacyState></profile>"));
        assert!(!super::profile_is_private("<profile><privacyState>public</privacyState></profile>"));
        // Unknown profile: Steam answers with an <error> document
        assert_eq!(super::parse_steam_profile("<response><error><![CDATA[The specified profile could not be found.]]></error></response>"), None);
        assert_eq!(super::parse_steam_profile("<profile><steamID><![CDATA[ ]]></steamID></profile>"), None);
    }

    #[test]
    fn a_mystery_game_opens_epics_free_games_page() {
        // Epic's real reply on 23 Dec 2026, trimmed. Epic has no page for the mystery game's urlSlug.
        let body = r#"{"data":{"Catalog":{"searchStore":{"elements":[
            {"title":"Mystery Game 9 - Holiday Sale 2026","id":"b515df1279a240a493e3841f3e6a0dc3",
             "productSlug":"[]","urlSlug":"holidaysale-mysterygame9-2026","catalogNs":{"mappings":[]},"offerMappings":[],
             "promotions":{"promotionalOffers":[],"upcomingPromotionalOffers":[{"promotionalOffers":[
                {"startDate":"2026-12-24T16:00:00.000Z","endDate":"2026-12-25T16:00:00.000Z","discountSetting":{"discountType":"PERCENTAGE","discountPercentage":0}}]}]}},
            {"title":"Fortune Seller","id":"86cc1add6fcb4338a3507126ecb8c12b",
             "productSlug":"fortune-seller-218103","urlSlug":"holidaysale-mysterygame8-2026","catalogNs":{"mappings":[]},"offerMappings":[],
             "promotions":{"promotionalOffers":[{"promotionalOffers":[
                {"startDate":"2026-12-23T16:00:00.000Z","endDate":"2026-12-24T16:00:00.000Z","discountSetting":{"discountType":"PERCENTAGE","discountPercentage":0}}]}],"upcomingPromotionalOffers":[]}}
        ]}}}}"#;
        let fetched_at = 1_798_068_347_000;
        let links = |games: Vec<super::Free>| games.into_iter().map(|g| (g.title, g.url)).collect::<Vec<_>>();
        assert_eq!(links(super::parse_epic_upcoming_at(body, fetched_at).unwrap()),
            [("Mystery Game 9 - Holiday Sale 2026".into(), "https://store.epicgames.com/free-games".into())]);
        assert_eq!(links(super::parse_epic_free_at(body, fetched_at).unwrap()),
            [("Fortune Seller".into(), "https://store.epicgames.com/p/fortune-seller-218103".into())]);
    }

    #[test]
    fn epic_urls_fall_back_through_slugs() {
        use serde_json::json;
        assert_eq!(super::epic_url(&json!({"productSlug": "[]", "offerMappings": [{"pageSlug": "from-offer"}]})), "https://store.epicgames.com/p/from-offer");
        assert_eq!(super::epic_url(&json!({"productSlug": "", "urlSlug": "internal-name"})), "https://store.epicgames.com/free-games");
        assert_eq!(super::epic_url(&json!({"title": "Mystery Game"})), "https://store.epicgames.com/free-games");
        // Mystery-game giveaways: a free element with no id is skipped, not an error
        let body = r#"{"data":{"Catalog":{"searchStore":{"elements":[
            {"title":"Mystery Game","promotions":{"promotionalOffers":[{"promotionalOffers":[{"discountSetting":{"discountPercentage":0}}]}]}},
            {"title":"No Promo","id":"x","promotions":null}
        ]}}}}"#;
        assert!(super::parse_epic_free(body).unwrap().is_empty());
        assert!(super::parse_epic_upcoming(body).unwrap().is_empty());
    }

    #[test]
    fn cheapshark_stores_and_cheapest_deal() {
        use serde_json::json;
        let stores = super::parse_cheapshark_stores(&json!([
            {"storeID":"1","storeName":"Steam","isActive":1},
            {"storeID":"25","storeName":"Epic Games Store","isActive":1},
            {"storeName":"No Id"}
        ]));
        assert_eq!(stores.len(), 2);
        assert_eq!(stores["25"], "Epic Games Store");
        assert!(super::parse_cheapshark_stores(&json!({"error": "rate limited"})).is_empty());
        let deals = json!([
            {"dealID":"steam1","storeID":"1","salePrice":"9.99","normalPrice":"19.99","savings":"50.025"},
            {"dealID":"free","storeID":"25","salePrice":"0.00","normalPrice":"19.99","savings":"100"},
            {"dealID":"cheap","storeID":"25","salePrice":"7.49","normalPrice":"19.99","savings":"62.531"},
            {"dealID":"odd","storeID":"77","salePrice":"8.00","normalPrice":"19.99","savings":"59.9"}
        ]);
        let best = super::parse_cheapest_deal(&deals, &stores).unwrap();
        assert_eq!(best, json!({
            "store": "Epic Games Store", "price": 7.49, "retailPrice": 19.99, "savingsPercent": 63.0,
            "url": "https://www.cheapshark.com/redirect?dealID=cheap",
        }));
        // Unknown store id → "store"; only free deals or none → no offer
        let only = super::parse_cheapest_deal(&json!([deals[3]]), &stores).unwrap();
        assert_eq!(only["store"], "store");
        assert!(super::parse_cheapest_deal(&json!([deals[1]]), &stores).is_none());
        assert!(super::parse_cheapest_deal(&json!([]), &stores).is_none());
        let mixed = json!([
            {"dealID":"bad","storeID":"1","salePrice":"1.00","normalPrice":"nope"},
            {"dealID":"ok","storeID":"1","salePrice":"2.00","normalPrice":"10.00"}
        ]);
        assert_eq!(super::parse_cheapest_deal(&mixed, &stores).unwrap()["price"], 2.0);
    }

    #[test] fn store_list_cache_freshness_boundary() {
        assert!(super::stores_cache_fresh(1000, 1000));
        assert!(super::stores_cache_fresh(1000, 1000 + super::CS_STORES_TTL_SECS - 1));
        assert!(!super::stores_cache_fresh(1000, 1000 + super::CS_STORES_TTL_SECS));
        assert!(!super::stores_cache_fresh(1000, 1000 + 10 * super::CS_STORES_TTL_SECS));
        // a fetch stamped in the future (clock skew) counts as fresh, never as stale
        assert!(super::stores_cache_fresh(2000, 1000));
    }

    #[tokio::test] async fn reqwest_errors_never_carry_the_url_or_its_query() {
        // Port 1 refuses the connection immediately, so this touches no external host.
        // The query mimics the Steam wishlist URL: its steamid must not reach
        // source_errors / the "Copy error" clipboard text.
        let url = "https://127.0.0.1:1/x?steamid=76561198000000000";
        for e in [
            super::get_text(url).await.unwrap_err(),
            super::get_json(url).await.unwrap_err(),
            super::get_text_browser(url).await.unwrap_err(),
        ] {
            assert!(!e.contains("steamid"), "error leaked the query: {e}");
            assert!(!e.contains("127.0.0.1"), "error leaked the host: {e}");
            assert!(!e.contains(url), "error leaked the full url: {e}");
        }
    }


    #[test]
    fn cheapshark_lowest_skips_bad_entries() {
        let body = r#"{"10":{"info":{"title":"Hades"},"cheapestPriceEver":{"price":"0.00","date":1}},"11":{"cheapestPriceEver":{"price":"n/a"}},"12":[]}"#;
        let m = super::parse_cheapshark_lowest(body);
        assert_eq!(m.len(), 1);
        assert_eq!(m.get("10"), Some(&0.0));
        assert!(super::parse_cheapshark_lowest("[]").is_empty());
        assert!(super::parse_cheapshark_lowest("not json").is_empty());
        let games = r#"{"36":{"deals":[{"storeID":"1","dealID":"a%3D"},{"storeID":"7"}]},"7":{"deals":[{"storeID":"25","dealID":"b"}]},"8":[]}"#;
        let m = super::parse_deal_stores(games);
        assert_eq!((m.len(), m.get("a%3D").map(String::as_str), m.get("b").map(String::as_str)), (2, Some("1"), Some("25")));
        assert!(super::parse_deal_stores("not json").is_empty());
        assert!(super::cheapshark_deals_by_game("not json").is_empty());
    }

    #[test]
    fn cheapshark_cooldown_rules() {
        use super::{blocked_msg, cooldown_after};
        let now = 1_000_000;
        // Retry-After honoured, capped at 2 h; the default backoff still advances
        assert_eq!(cooldown_after(0, Some(" 120 "), now), (now + 120, 900));
        assert_eq!(cooldown_after(0, Some("99999"), now), (now + 7200, 900));
        // Missing, garbage, zero or HTTP-date headers fall back to 15 min, doubling up to 2 h
        for h in [None, Some("soon"), Some("0"), Some("-5"), Some("Wed, 21 Oct 2026 07:28:00 GMT")] {
            assert_eq!(cooldown_after(0, h, now), (now + 900, 900), "{h:?}");
        }
        assert_eq!(cooldown_after(900, None, now), (now + 1800, 1800));
        assert_eq!(cooldown_after(3600, None, now), (now + 7200, 7200));
        assert_eq!(cooldown_after(7200, None, now), (now + 7200, 7200));
        // Blocked until the deadline, then not; (0, 0) after a success is never blocked
        // 1_000_900 s = 11 days 14:01:40 UTC
        assert_eq!(blocked_msg(now + 900, now).unwrap(), "CheapShark is rate-limiting requests; trying again in 15 min (14:01 UTC)");
        assert!(blocked_msg(now + 900, now + 899).unwrap().contains("in 1 min"));
        assert_eq!(blocked_msg(now + 900, now + 900), None);
        assert_eq!(blocked_msg(0, now), None);
    }

    #[test]
    fn prices_are_finite_and_never_negative() {
        use serde_json::json;
        for bad in [json!("NaN"), json!("inf"), json!("-inf"), json!("infinity")] {
            assert_eq!(super::f(&bad), 0.0, "{bad}");
            assert_eq!(super::money(&bad), None, "{bad}");
        }
        assert_eq!(super::money(&json!("-1.50")), None);
        assert_eq!(super::money(&json!(-3)), None);
        assert_eq!(super::money(&json!(null)), None);
        assert_eq!(super::money(&json!("1,234.56")), None); // a thousands separator is a parse failure, not $1
        assert_eq!(super::money(&json!(" 4.99 ")), Some(4.99));
        assert_eq!(super::money(&json!(0)), Some(0.0));
        assert_eq!(super::money(&json!("0.00")), Some(0.0));
    }

    #[test]
    fn steam_ratings_stay_within_zero_to_a_hundred() {
        let stores = std::collections::HashMap::new();
        let row = |rating: &str| format!(
            r#"{{"dealID":"d","title":"T","storeID":"1","salePrice":"5.00","normalPrice":"10.00","savings":"50","steamRatingPercent":"{rating}","steamRatingCount":"10","steamRatingText":"Good"}}"#);
        for (rating, shown) in [("98", Some(98)), ("100", Some(100)), ("0", None), ("-5", None), ("150", Some(100)), ("1e300", Some(100)), ("NaN", None)] {
            let v = super::parse_cheapshark_deals(&format!("[{}]", row(rating)), &stores).unwrap();
            assert_eq!(v[0].rating, shown, "steamRatingPercent {rating}");
        }
    }

    #[test]
    fn cheapshark_rows_without_a_real_price_are_skipped() {
        let stores = std::collections::HashMap::new();
        let body = r#"[
            {"dealID":"ok","gameID":"1","title":"Fine","storeID":"1","salePrice":"5.00","normalPrice":"10.00","savings":"50","steamAppID":""},
            {"dealID":"nosale","gameID":"2","title":"No Sale Price","storeID":"1","normalPrice":"10.00","savings":"50"},
            {"dealID":"nan","gameID":"3","title":"NaN","storeID":"1","salePrice":"NaN","normalPrice":"10.00","savings":"50"},
            {"dealID":"neg","gameID":"4","title":"Negative","storeID":"1","salePrice":"-1","normalPrice":"10.00","savings":"50"},
            {"dealID":"nonormal","gameID":"5","title":"No Normal","storeID":"1","salePrice":"5.00","savings":"50"},
            {"dealID":"over","gameID":"6","title":"Over","storeID":"1","salePrice":"1.00","normalPrice":"10.00","savings":"150"},
            {"dealID":"under","gameID":"7","title":"Under","storeID":"1","salePrice":"1.00","normalPrice":"10.00","savings":"-20"}
        ]"#;
        let v = super::parse_cheapshark_deals(body, &stores).unwrap();
        assert_eq!(v.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["ok", "over", "under"]);
        assert_eq!(v[0].app_id, None); // an empty steamAppID is not an app
        assert_eq!((v[1].cut, v[2].cut), (100, 0)); // never above 100% or below 0%
        for d in &v { assert!(d.price.is_finite() && d.price >= 0.0 && d.regular.is_finite()); }
    }

    #[test]
    fn cheapshark_lowest_and_cheapest_ignore_non_prices() {
        let m = super::parse_cheapshark_lowest(r#"{"1":{"cheapestPriceEver":{"price":"NaN"}},"2":{"cheapestPriceEver":{"price":"-3.00"}},"3":{"cheapestPriceEver":{"price":"inf"}},"4":{"cheapestPriceEver":{"price":"2.00"}}}"#);
        assert_eq!(m.len(), 1);
        assert_eq!(m.get("4"), Some(&2.0));
        // A games?ids= entry without a usable deals[].price must not become a $0 cheaper offer
        let games = super::parse_cheapshark_games(r#"{"1":{"deals":[{"dealID":"d","storeID":"1"}]},"2":{"deals":[{"dealID":"d","storeID":"1","price":"NaN"}]}}"#);
        assert!(games["1"].cheapest.is_none() && games["2"].cheapest.is_none());
        let stores = std::collections::HashMap::from([("1".to_string(), "Steam".to_string())]);
        let mut item = super::WishItem {
            app_id: Some("620".into()),
            price_info: Some(super::Price { fin: 10.0, discount: 50, currency: Some("USD".into()), ..Default::default() }),
            ..Default::default()
        };
        let answered = super::assign_cheapest(std::slice::from_mut(&mut item), &[(0, "1".to_string())], &games, &stores);
        assert!(answered.is_empty()); // no offer invented, no price target re-armed
        assert!(item.cheapest.is_none());
    }

    #[test]
    fn gog_rows_without_a_real_price_or_cut_are_skipped() {
        let row = |id: &str, fin: &str, base: &str, disc: &str| format!(
            r#"{{"id":"{id}","title":"T{id}","storeLink":"https://www.gog.com/en/game/t{id}","price":{{"finalMoney":{{"amount":"{fin}"}},"baseMoney":{{"amount":"{base}"}},"discount":"{disc}"}}}}"#);
        let body = format!(r#"{{"products":[{},{},{},{},{},{},{},{{"id":"9","title":"No Price","storeLink":"https://www.gog.com/en/game/x","price":{{"discount":"-50%"}}}}]}}"#,
            row("1", "5.00", "10.00", "-50%"), row("2", "NaN", "10.00", "-50%"), row("3", "5.00", "1,000.00", "-50%"),
            row("4", "5.00", "10.00", "-150%"), row("5", "10.00", "10.00", "-0%"), row("6", "-5.00", "10.00", "-50%"), row("7", "0.00", "10.00", "-100%"));
        let v = super::parse_gog_sales(&body).unwrap();
        assert_eq!(v.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["gog-1", "gog-7"]);
        assert_eq!((v[1].price, v[1].cut), (0.0, 100)); // a real 100% off stays
    }

    #[test]
    fn steam_search_rows_with_a_nonsense_cut_or_price_are_skipped() {
        let html = r#"
<a data-ds-appid="1"><span class="title">Over</span><div data-discount="150" data-price-final="500"></div></a>
<a data-ds-appid="2"><span class="title">Huge</span><div data-discount="50" data-price-final="99999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999"></div></a>
<a data-ds-appid="3"><span class="title"></span><div data-discount="50" data-price-final="500"></div></a>
<a data-ds-appid="4"><span class="title">Fine</span><div data-discount="50" data-price-final="500"><div class="discount_original_price">$1,234.56</div></div></a>
<a data-ds-appid="5"><span class="title">Dot</span><div data-discount="20" data-price-final="800"><div class="discount_original_price">$.</div></div></a>"#;
        let v = super::parse_steam_sales(&search_body(html)).unwrap();
        assert_eq!(v.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["steam-4", "steam-5"]);
        assert_eq!(v[0].regular, 1234.56);
        assert_eq!(v[1].regular, 10.0); // unparsable original: derived from the cut
        for d in &v { assert!(d.price.is_finite() && d.regular.is_finite() && d.regular >= d.price); }
    }

    #[test]
    fn steam_sales_skip_rows_whose_original_is_below_the_final_price() {
        // A stale/mismatched original price (or a 100% row with a non-zero final) must not
        // invert the display; parse_steam_items guards the same, the HTML parser now too.
        let html = r#"
<a data-ds-appid="1"><span class="title">Inverted</span><div data-discount="50" data-price-final="500"><div class="discount_original_price">$0.50</div></div></a>
<a data-ds-appid="2"><span class="title">Hundred Off Priced</span><div data-discount="100" data-price-final="500"><div class="discount_original_price">$10.00</div></div></a>
<a data-ds-appid="3"><span class="title">Fine</span><div data-discount="50" data-price-final="500"><div class="discount_original_price">$10.00</div></div></a>
<a data-ds-appid="4"><span class="title">Free</span><div data-discount="100" data-price-final="0"><div class="discount_original_price">$10.00</div></div></a>"#;
        let v = super::parse_steam_sales(&search_body(html)).unwrap();
        assert_eq!(v.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["steam-3", "steam-4"]);
        assert_eq!((v[0].price, v[0].regular), (5.0, 10.0));
        assert_eq!((v[1].price, v[1].regular), (0.0, 10.0)); // a real 100% off keeps its original as "was"
    }

    #[test]
    fn a_garbled_huge_original_price_is_derived_not_infinite() {
        // Rust's f64 parse saturates a 400-digit string to inf (serde_json would reject it, but this
        // is raw HTML). inf as `regular` would serialize as null and the UI would show "Was Free".
        let huge = "9".repeat(400);
        let html = format!(
            r#"<a data-ds-appid="1"><span class="title">Odd</span><div data-discount="50" data-price-final="500"><div class="discount_original_price">${huge}</div></div></a>
<a data-ds-appid="2"><span class="title">Fine</span><div data-discount="50" data-price-final="500"><div class="discount_original_price">$10.00</div></div></a>"#
        );
        let v = super::parse_steam_sales(&search_body(&html)).unwrap();
        assert_eq!(v.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["steam-1", "steam-2"]);
        assert_eq!((v[0].price, v[0].regular), (5.0, 10.0)); // derived from the cut, not inf
        for d in &v {
            assert!(d.regular.is_finite() && d.regular >= d.price);
            // a non-finite f64 serializes as null, which the UI renders as "Free": never send one
            let json = serde_json::to_value(d).unwrap();
            assert!(json["regular"].is_number() && json["price"].is_number(), "{json}");
        }
    }

    #[test]
    fn gog_sales_skip_rows_whose_base_is_below_the_final_price() {
        let row = |id: &str, fin: &str, base: &str, disc: &str| format!(
            r#"{{"id":"{id}","title":"T{id}","storeLink":"https://www.gog.com/en/game/t{id}","price":{{"finalMoney":{{"amount":"{fin}"}},"baseMoney":{{"amount":"{base}"}},"discount":"{disc}"}}}}"#);
        let body = format!(r#"{{"products":[{},{}]}}"#, row("1", "15.00", "10.00", "-33%"), row("2", "5.00", "10.00", "-50%"));
        let v = super::parse_gog_sales(&body).unwrap();
        assert_eq!(v.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["gog-2"]);
    }

    #[test]
    fn cheapshark_skips_deals_pricier_than_their_normal_price() {
        // savings says 33% off but the sale price is above the normal one: a garbled row
        let body = r#"[
            {"dealID":"bad","gameID":"1","title":"Bad","storeID":"1","salePrice":"15.00","normalPrice":"10.00","savings":"33"},
            {"dealID":"ok","gameID":"2","title":"Ok","storeID":"1","salePrice":"5.00","normalPrice":"10.00","savings":"50"},
            {"dealID":"flat","gameID":"3","title":"Flat","storeID":"1","salePrice":"10.00","normalPrice":"10.00","savings":"0"}
        ]"#;
        let v = super::parse_cheapshark_deals(body, &Default::default()).unwrap();
        assert_eq!(v.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["ok", "flat"]);
    }

    #[test]
    fn steam_rows_with_a_comma_separated_appid_list_chunk_on_their_own() {
        // A package/bundle row lists several appids ("200,300"); it must start its own chunk (so the
        // preceding row does not inherit its original price and get dropped) and is then skipped:
        // its first appid is not the package's page, price or art.
        let html = r#"
<a data-ds-appid="1"><span class="title">First</span><div data-discount="50" data-price-final="500"></div></a>
<a data-ds-appid="200,300"><span class="title">Bundle</span><div data-discount="30" data-price-final="700"><div class="discount_original_price">$10.00</div></div></a>"#;
        let v = super::parse_steam_sales(&search_body(html)).unwrap();
        assert_eq!(v.iter().map(|d| (d.id.as_str(), d.title.as_str(), d.price, d.regular)).collect::<Vec<_>>(),
            [("steam-1", "First", 5.0, 10.0)]);
        // same for the free-to-keep parser
        let ftk_html = r#"<a data-ds-appid="9"><span class="title">Freebie</span><div data-price-final="0" data-discount="100"><div class="discount_original_price">$9.99</div></div></a>
<a data-ds-appid="200,300"><span class="title">Bundle Free</span><div data-price-final="0" data-discount="100"><div class="discount_original_price">$9.99</div></div></a>"#;
        let v = super::parse_steam_free_to_keep(&search_body(ftk_html)).unwrap();
        assert_eq!(v.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["steam-ftk-9"]);
        // a non-numeric suffix is not an id list
        let odd = r#"<a data-ds-appid="5abc"><span class="title">Odd</span><div data-discount="50" data-price-final="500"><div class="discount_original_price">$10.00</div></div></a>"#;
        assert!(super::parse_steam_sales(&search_body(odd)).unwrap().is_empty());
    }

    #[test]
    fn steam_items_never_invent_a_zero_price() {
        use serde_json::json;
        let v = json!({"response": {"store_items": [
            {"appid":1,"name":"No Price","best_purchase_option":{"discount_pct":50}},
            {"appid":2,"name":"NaN","best_purchase_option":{"final_price_in_cents":"NaN","discount_pct":0}},
            {"appid":3,"name":"No Original","best_purchase_option":{"final_price_in_cents":"500","discount_pct":50}},
            {"appid":4,"name":"Over","best_purchase_option":{"final_price_in_cents":"500","original_price_in_cents":"1000","discount_pct":400}},
            {"appid":5,"name":"Free Sale","best_purchase_option":{"final_price_in_cents":"0","discount_pct":100}}
        ]}});
        let m = super::parse_steam_items(&v);
        assert!(m["1"].price.is_none() && m["2"].price.is_none());
        let p = m["3"].price.as_ref().unwrap();
        assert_eq!((p.discount, p.fin, p.initial), (50, 5.0, 10.0)); // the missing original is derived, not $0
        assert_eq!(m["4"].price.as_ref().unwrap().discount, 100);
        let p = m["5"].price.as_ref().unwrap();
        assert_eq!((p.fin, p.initial), (0.0, 0.0));
    }

    #[test]
    fn gamerpower_zero_app_ids_and_noise_only_titles() {
        let body = r#"[{"id":1,"title":"Foo","status":"Active","platforms":"PC","steam_appid":0},
                       {"id":2,"title":"(Steam) Giveaway","status":"Active","platforms":"PC, Steam"},
                       {"id":3,"title":"   ","status":"Active","platforms":"PC"}]"#;
        let v = super::parse_gamerpower(body, "gp-", "free").unwrap();
        assert_eq!(v.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["gp-1", "gp-2"]);
        assert_eq!(v[0].app_id, None); // appid 0 is "not a Steam game"
        assert_eq!(v[1].title, "(Steam) Giveaway"); // better the raw text than an empty card
    }

    /// Every copy of `v` with one leaf (or one container) swapped for a value of another type.
    pub(crate) fn mutations(v: &serde_json::Value) -> Vec<serde_json::Value> {
        use serde_json::{json, Value};
        let swaps = [json!(null), json!(""), json!("NaN"), json!(-1), json!(1e300), json!(150), json!([]), json!({}), json!("1,234.56"), json!(true)];
        let mut out = vec![];
        match v {
            Value::Array(a) => for (i, x) in a.iter().enumerate() {
                for m in mutations(x) { let mut c = a.clone(); c[i] = m; out.push(Value::Array(c)); }
            },
            Value::Object(o) => for (k, x) in o {
                for m in mutations(x) { let mut c = o.clone(); c.insert(k.clone(), m); out.push(Value::Object(c)); }
            },
            _ => {}
        }
        out.extend(swaps.into_iter().filter(|s| s != v));
        out
    }

    fn sane_deals(what: &str, deals: &[super::Deal]) {
        for d in deals {
            assert!(d.price.is_finite() && d.price >= 0.0 && d.regular.is_finite() && d.regular >= 0.0 && d.cut <= 100, "{what}: {d:?}");
            assert!(!d.title.is_empty() && !d.id.is_empty(), "{what}: {d:?}");
        }
    }

    #[test]
    fn json_parsers_survive_wrong_types_and_keep_prices_sane() {
        use serde_json::json;
        let stores = std::collections::HashMap::from([("1".to_string(), "Steam".to_string())]);
        let gog = json!({"products": [{"id":"1","title":"W3","storeLink":"https://www.gog.com/en/game/w3","coverHorizontal":"https://i/c.jpg","price":{"finalMoney":{"amount":"5.00"},"baseMoney":{"amount":"10.00"},"discount":"-50%"}}]});
        for m in mutations(&gog) {
            if let Ok(deals) = super::parse_gog_sales(&m.to_string()) { sane_deals("gog", &deals); }
            super::parse_gog_product(&m, "W3");
        }
        let cs = json!([{"dealID":"A","gameID":"10","title":"Hades","storeID":"1","salePrice":"5.00","normalPrice":"20.00","savings":"75.6","steamAppID":"1145360","thumb":"t","steamRatingText":"Good","steamRatingPercent":"98","steamRatingCount":"250"}]);
        for m in mutations(&cs) {
            if let Ok(deals) = super::parse_cheapshark_deals(&m.to_string(), &stores) { sane_deals("cheapshark", &deals); }
            super::cheapshark_deals_by_game(&m.to_string());
            super::parse_cheapest_deal(&m, &stores);
        }
        // the real games?ids= batch shape: the offer lives in deals[].price (no root cheapest fields)
        let games = json!({"10": {"cheapestPriceEver": {"price": "4.25"}, "deals": [{"dealID": "a", "storeID": "1", "price": "4.25", "retailPrice": "20.00", "savings": "78.75"}]}});
        // baseline: the unmutated fixture really produces an offer, so the mutations below are checked against it
        let base = super::parse_cheapshark_games(&games.to_string());
        assert_eq!(base["10"].cheapest, Some(4.25));
        assert_eq!(base["10"].deal.as_deref(), Some("a"));
        let mut base_item = super::WishItem {
            app_id: Some("1145360".into()),
            price_info: Some(super::Price { fin: 10.0, discount: 50, currency: Some("USD".into()), ..Default::default() }),
            ..Default::default()
        };
        let answered = super::assign_cheapest(std::slice::from_mut(&mut base_item), &[(0, "10".to_string())], &base, &stores);
        assert_eq!(answered, vec![0]);
        assert_eq!(base_item.cheapest.as_ref().map(|c| (c.price, c.url.as_str())), Some((4.25, "https://www.cheapshark.com/redirect?dealID=a")));
        for m in mutations(&games) {
            let parsed = super::parse_cheapshark_games(&m.to_string());
            for g in parsed.values() {
                assert!(g.cheapest.is_none_or(|p| p.is_finite() && p >= 0.0), "{m}");
                assert!(g.lowest.is_none_or(|p| p.is_finite() && p >= 0.0), "{m}");
            }
            assert!(super::parse_cheapshark_lowest(&m.to_string()).values().all(|p| p.is_finite() && *p >= 0.0), "{m}");
            super::parse_deal_stores(&m.to_string());
            // a resolved wishlist item never gets a garbled price as its offer
            let mut item = super::WishItem {
                app_id: Some("1145360".into()),
                price_info: Some(super::Price { fin: 10.0, discount: 50, currency: Some("USD".into()), ..Default::default() }),
                ..Default::default()
            };
            let answered = super::assign_cheapest(std::slice::from_mut(&mut item), &[(0, "10".to_string())], &parsed, &stores);
            if let Some(c) = &item.cheapest { assert!(c.price.is_finite() && c.price >= 0.0 && c.price + 0.005 < 10.0, "{m}: {c:?}"); }
            assert!(answered.is_empty() || answered == vec![0], "{m}");
        }
        let items = json!({"response": {"store_items": [{"appid": 620, "name": "Portal 2",
            "best_purchase_option": {"final_price_in_cents": "98", "original_price_in_cents": "979", "formatted_final_price": "$0.98", "discount_pct": 90},
            "assets": {"asset_url_format": "steam/apps/620/${FILENAME}", "header": "header.jpg"}}]}});
        for m in mutations(&items) {
            for it in super::parse_steam_items(&m).values() {
                if let Some(p) = &it.price { assert!(p.fin.is_finite() && p.fin >= 0.0 && p.initial.is_finite() && p.initial >= p.fin && p.discount <= 100, "{m}"); }
            }
        }
        let featured = json!({"large_capsules": [{"id": 1, "name": "Gift", "final_price": 0, "original_price": 1999, "large_capsule_image": "i"}], "featured_win": []});
        for m in mutations(&featured) { let _ = super::parse_steam_featured(&m); }
        let fdc = json!({"0": {"id": "cat_spotlight", "items": [{"name": "Free Weekend", "url": "https://store.steampowered.com/app/313120"}, {"name": "Autumn Sale", "url": "https://store.steampowered.com/sale/autumn2026"}]},
            "coming_soon": {"items": [{"id": 42, "discount_percent": 100}]}, "specials": {"items": [{"discount_percent": 60}]}});
        for m in mutations(&fdc) { super::steam_free_weekend_ids(&m); super::steam_sale_from(&m); }
        for m in mutations(&json!({"response": {"items": [{"appid": 10, "priority": 1, "date_added": 5}]}})) { let _ = super::parse_steam_wishlist_ids(&m); }
        let epic = json!({"data": {"Catalog": {"searchStore": {"elements": [{"title": "Control", "id": "o1", "productSlug": "control/home",
            "promotions": {"promotionalOffers": [{"promotionalOffers": [{"startDate": "s", "endDate": "e", "discountSetting": {"discountPercentage": 0}}]}],
                           "upcomingPromotionalOffers": [{"promotionalOffers": [{"startDate": "s", "discountSetting": {"discountPercentage": 0}}]}]},
            "keyImages": [{"type": "Thumbnail", "url": "u"}]}]}}}});
        for m in mutations(&epic) {
            let free = super::parse_epic_free(&m.to_string()).unwrap_or_default();
            let next = super::parse_epic_upcoming(&m.to_string()).unwrap_or_default();
            for g in free.iter().chain(&next) {
                assert!(!g.title.is_empty() && g.url.starts_with("https://store.epicgames.com/"), "{m}");
            }
        }
        let gp = json!([{"id": 1, "title": "Hades (Steam) Giveaway", "status": "Active", "platforms": "PC, Steam", "end_date": "2026-10-24 23:59:59", "steam_appid": 5, "open_giveaway_url": "u", "thumbnail": "t"}]);
        for m in mutations(&gp) {
            if let Ok(rows) = super::parse_gamerpower(&m.to_string(), "gp-", "free") {
                for g in rows { assert!(!g.title.is_empty(), "{m}"); }
            }
        }
    }

    #[test]
    fn html_parsers_survive_every_truncation() {
        let html = "<a data-ds-appid=\"1091500\"><img src=\"https://cdn/c.jpg\"><span class=\"title\">Hades &amp; Çé 🎮 \u{202e}עברית</span>\n\
<div data-discount=\"50\" data-price-final=\"50000\"><div class=\"discount_original_price\">$1,000.00</div></div></a>\
<a data-ds-appid=\"2\"><span class=\"title\">Free</span><div data-price-final=\"0\" data-discount=\"100\"><div class=\"discount_original_price\">$9.99</div></div></a>";
        for end in (0..=html.len()).filter(|&i| html.is_char_boundary(i)) {
            let body = search_body(&html[..end]);
            sane_deals("steam sales", &super::parse_steam_sales(&body).unwrap());
            for g in super::parse_steam_free_to_keep(&body).unwrap() { assert!(!g.title.is_empty()); }
        }
        let json_body = search_body(html);
        for end in (0..=json_body.len()).filter(|&i| json_body.is_char_boundary(i)) {
            let cut = &json_body[..end];
            let _ = (super::parse_steam_sales(cut), super::parse_steam_free_to_keep(cut), super::parse_gog_sales(cut), super::parse_epic_free(cut),
                     super::parse_epic_upcoming(cut), super::parse_gamerpower(cut, "gp-", "free"), super::read_steam_sale(cut),
                     super::appdetails_is_dlc(cut), super::parse_steam_profile(cut), super::profile_is_private(cut));
        }
        let title = "🎮".repeat(50_000);
        let v = super::parse_steam_sales(&search_body(&format!("<a data-ds-appid=\"1\"><span class=\"title\">{title}</span><div data-discount=\"10\" data-price-final=\"100\"></div></a>"))).unwrap();
        assert_eq!(v[0].title.chars().count(), 50_000);
    }

    #[test]
    fn numeric_and_named_entities_decode_once() {
        assert_eq!(super::unescape("Assassin&#039;s Creed &#x27;X&#X27; &apos;Y&apos;"), "Assassin's Creed 'X' 'Y'");
        assert_eq!(super::unescape("Caf&#233; &#x1F3AE; &nbsp;Go"), "Café 🎮  Go");
        assert_eq!(super::unescape("&#38;lt; &#x26;amp;"), "&lt; &amp;"); // an entity that decodes to "&" is not decoded again
        assert_eq!(super::unescape("a &bogus; b &#; &#xZZ; &#99999999; &#0; &#1; & &amp"), "a &bogus; b &#; &#xZZ; &#99999999; &#0; &#1; & &amp");
        assert_eq!(super::unescape("&#xD800; &#55296;"), "&#xD800; &#55296;"); // surrogates are not characters
    }

    #[test]
    fn checksum_files_parse_strictly() {
        // sha256 of "abc"
        let h = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let f = "DealDrop_0.10.5_x86_64.flatpak";
        assert_eq!(super::parse_sha256(&format!("{h}  {f}\n"), f).as_deref(), Some(h));
        assert_eq!(super::parse_sha256(&format!("{h}  *{f}"), f).as_deref(), Some(h)); // binary mode marker
        assert_eq!(super::parse_sha256(&format!("{}  {f}", h.to_uppercase()), f).as_deref(), Some(h)); // lowercased
        assert_eq!(super::parse_sha256(&format!("{h}  {f}\r\n"), f).as_deref(), Some(h));
        for bad in [format!("{h}  ./sub/{f}"), format!("{h}  {f} extra"), format!("{}  {f}", &h[..63]),
                    format!("{}  {f}", h.replace('a', "g")), format!("{h}  other.flatpak"), format!("{h}  {f} \t x"),
                    format!("{h}  {f}\n{h}  {f}"), String::new(), h.to_string() ] {
            assert_eq!(super::parse_sha256(&bad, f), None, "{bad:?}");
        }
        // the digest itself must hex-encode to the same string (sha2 0.11 dropped `{:x}` on digests)
        let sums = format!("{h}  {f}\n");
        assert!(super::verify_sha256(b"abc", &sums, f).is_ok());
        assert!(super::verify_sha256(b"abd", &sums, f).is_err());
    }

    #[test]
    fn gamerpower_open_on_reads_both_date_shapes() {
        let game = |id: &str, end: &str| super::Free { id: id.into(), end_date: Some(end.into()), ..Default::default() };
        let today = crate::days_from_civil((2026, 11, 27));
        let kept = super::open_on(vec![
            game("space", "2026-11-27 23:59:59"),   // GamerPower's shape
            game("iso", "2026-11-27T23:59:59.000Z"), // an ISO stamp reads the same
            game("ended", "2026-11-26 23:59:59"),
        ], today);
        assert_eq!(kept.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["space", "iso"]);
    }

    #[test]
    fn version_components_compare_as_numbers() {
        let tag = |t: &str| format!("https://github.com/SusieeTheLinuxUser/dealdrop/releases/tag/{t}");
        assert_eq!(super::newer_version(&tag("v0.10.10"), "0.10.5").as_deref(), Some("0.10.10")); // 10 > 5, not "10" < "5"
        assert_eq!(super::newer_version(&tag("v0.10.15"), "0.10.5").as_deref(), Some("0.10.15"));
        assert!(super::newer_version(&tag("v0.10.4"), "0.10.5").is_none());
    }

    #[test]
    fn retry_after_capped_at_two_hours() {
        use super::cooldown_after;
        let now = 1_000_000;
        assert_eq!(cooldown_after(0, Some("7200"), now), (now + 7200, 900));
        assert_eq!(cooldown_after(0, Some("7201"), now), (now + 7200, 900)); // a hair over the cap
        assert_eq!(cooldown_after(0, Some("86400"), now), (now + 7200, 900));
    }

    #[test]
    fn epic_free_images_use_the_square_thumbnail() {
        use serde_json::json;
        let wide = json!([{"type": "OfferImageWide", "url": "https://cdn.example/wide.jpg"}, {"type": "Thumbnail", "url": "https://cdn.example/thumb.jpg"}]);
        assert_eq!(super::epic_thumb(&json!({"keyImages": wide})).as_deref(), Some("https://cdn.example/thumb.jpg"));
        // No Thumbnail: the wide/tall art fills in instead of no image
        assert_eq!(super::epic_thumb(&json!({"keyImages": [{"type": "OfferImageTall", "url": "u"}]})), Some("u".to_string()));
        assert_eq!(super::epic_thumb(&json!({})), None);
    }

    #[test]
    fn gamerpower_falls_back_to_the_plain_open_giveaway_field() {
        let body = r#"[{"id":9,"title":"No Url Field","status":"Active","platforms":"PC","open_giveaway":"https://www.gamerpower.com/open/no-url-field"}]"#;
        let v = super::parse_gamerpower(body, "gp-", "free").unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].url, "https://www.gamerpower.com/open/no-url-field");
    }

    #[test]
    fn cheapshark_lowest_accepts_a_number_price() {
        // the games?ids= lookup may send the price as a number, not a string
        assert_eq!(super::parse_cheapshark_lowest(r#"{"10":{"cheapestPriceEver":{"price":4.25}}}"#).get("10"), Some(&4.25));
        assert_eq!(super::parse_cheapshark_lowest(r#"{"10":{"cheapestPriceEver":{"price":4}}}"#).get("10"), Some(&4.0));
    }

    #[test]
    fn gamerpower_titles_clean_more_noise_shapes() {
        assert_eq!(super::gp_title("Foo (GOG.COM) Giveaway"), "Foo"); // the alternation also covers gog.com
        assert_eq!(super::gp_title("Foo (Free Game)"), "Foo");
        assert_eq!(super::gp_title("Foo Steam Key Giveaway"), "Foo"); // without parentheses
        assert_eq!(super::gp_title("Foo (dlc)"), "Foo");
    }

    #[test]
    fn steam_items_ignore_an_original_below_the_final_price() {
        use serde_json::json;
        let v = json!({"response": {"store_items": [
            {"appid": 7, "name": "Odd", "best_purchase_option": {"final_price_in_cents": "500", "original_price_in_cents": "100", "discount_pct": 50}}
        ]}});
        let m = super::parse_steam_items(&v);
        let p = m["7"].price.as_ref().unwrap();
        assert_eq!((p.discount, p.fin, p.initial), (50, 5.0, 10.0)); // the bogus original is dropped, the cut derives it
    }

    #[test]
    fn broken_replies_are_errors_not_empty_lists() {
        use serde_json::json;
        let zero_cut = json!({"response": {"store_items": [{"appid": 1, "name": "Odd",
            "best_purchase_option": {"final_price_in_cents": "0", "original_price_in_cents": "999", "discount_pct": 50}}]}});
        assert!(super::parse_steam_items(&zero_cut)["1"].price.is_none());
        let html = r#"<a data-ds-appid="1"><span class="title">Odd</span><div data-discount="50" data-price-final="0"><div class="discount_original_price">$10.00</div></div></a>"#;
        assert!(super::parse_steam_sales(&search_body(html)).unwrap().is_empty());
        let ftk = r#"<a data-ds-appid="1"><span class="title">Odd</span><div data-price-final="0" data-discount="100"><div class="discount_original_price">$0.00</div></div></a>"#;
        assert!(super::parse_steam_free_to_keep(&search_body(ftk)).unwrap().is_empty());
        assert!(super::parse_gamerpower("{}", "gp-", "free").is_err());
        assert!(super::parse_steam_featured(&json!({"status": 1})).is_err());
        assert!(super::parse_cheapshark_deals("{}", &Default::default()).is_err());
        assert!(super::parse_gog_sales(r#"{"products":[{"id":"1","title":"T","storeLink":"https://www.gog.com/en/game/t","price":{"finalMoney":{"amount":"nope"},"baseMoney":{"amount":"10.00"},"discount":"-50%"}}]}"#).is_err());
        let garbled = json!([{"dealID":"x","storeID":"1","salePrice":"7.49","normalPrice":"nope","savings":"nope"}]);
        assert!(super::parse_cheapest_deal(&garbled, &Default::default()).is_none());
    }
}
