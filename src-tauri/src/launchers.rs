//! Which desktop app opens a store page. Data-driven so a new launcher is one row + one match arm
//! (e.g. GOG's native Linux client once it ships: if it uses another URL scheme, edit the
//! `native` row for "gog" below).

use serde::Serialize;
use std::collections::HashMap;
use url::Url;

pub struct Opt {
    pub key: &'static str,
    pub label: &'static str,
    pub scheme: &'static str,
}

const fn opt(key: &'static str, label: &'static str, scheme: &'static str) -> Opt { Opt { key, label, scheme } }

const STEAM: [Opt; 1] = [opt("native", "Steam app", "steam")];
const EPIC: [Opt; 1] = [opt("native", "Epic app", "com.epicgames.launcher")];
const GOG: [Opt; 1] = [opt("native", "GOG Galaxy", "goggalaxy")];

/// Order = what "Auto" prefers.
pub fn options(store: &str) -> &'static [Opt] {
    match store {
        "steam" => &STEAM,
        "epic" => &EPIC,
        "gog" => &GOG,
        _ => &[],
    }
}

/// Is a desktop app installed that handles this URL scheme?
#[cfg(target_os = "linux")]
fn has_scheme(scheme: &str) -> bool {
    // The Flatpak's own xdg-mime only knows the sandbox: ask the host's.
    let mut cmd = std::process::Command::new(if crate::update::in_flatpak() { "flatpak-spawn" } else { "xdg-mime" });
    if crate::update::in_flatpak() { cmd.args(["--host", "xdg-mime"]); }
    cmd.args(["query", "default", &format!("x-scheme-handler/{scheme}")])
        .output().map(|o| !o.stdout.iter().all(u8::is_ascii_whitespace)).unwrap_or(false)
}

/// A class description (/ve) alone doesn't register a URL handler.
#[cfg(target_os = "windows")]
fn has_scheme(scheme: &str) -> bool {
    use std::os::windows::process::CommandExt;
    let query = |args: &[&str]| std::process::Command::new("reg")
        .arg("query").args(args)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW: no console flash
        .output().is_ok_and(|o| o.status.success());
    let key = format!(r"HKCR\{scheme}");
    query(&[&key, "/v", "URL Protocol"]) && query(&[&format!(r"{key}\shell\open\command"), "/ve"])
}

/// macOS has no scheme lookup without extra frameworks; check for the app bundle instead.
#[cfg(target_os = "macos")]
fn has_scheme(scheme: &str) -> bool {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    mac_bundle(scheme, std::path::Path::new("/Applications"), home.as_deref())
}

#[cfg(any(target_os = "macos", test))]
fn mac_bundle(scheme: &str, applications: &std::path::Path, home: Option<&std::path::Path>) -> bool {
    let app = match scheme {
        "steam" => "Steam.app",
        "com.epicgames.launcher" => "Epic Games Launcher.app",
        "goggalaxy" => "GOG Galaxy.app",
        _ => return false,
    };
    // An interrupted install or removal can leave just the .app directory.
    let info = std::path::Path::new(app).join("Contents/Info.plist");
    applications.join(&info).is_file()
        || home.is_some_and(|h| h.join("Applications").join(info).is_file())
}

#[derive(Serialize)]
pub struct Choice { pub key: &'static str, pub label: &'static str }

#[derive(Serialize)]
pub struct StoreLaunchers {
    pub options: Vec<Choice>,       // installed launchers
    pub chosen: Option<Choice>,     // what the buttons will use
}

fn choice(o: &Opt) -> Choice { Choice { key: o.key, label: o.label } }

/// `has_scheme` answers cached for this session. Each probe spawns a subprocess (in the
/// Flatpak every probe goes through `flatpak-spawn --host`), so "open in app" clicks must not
/// re-probe; `refresh_schemes` clears the cache (the `launchers` command does that when the UI
/// asks, e.g. at startup and on Settings → Launchers).
static SCHEMES: std::sync::Mutex<Option<HashMap<String, bool>>> = std::sync::Mutex::new(None);
/// Bumped by every refresh: a probe that started before a refresh must not write its (stale)
/// answer into the refreshed cache.
static SCHEMES_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn refresh_schemes() {
    SCHEMES_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    *SCHEMES.lock().unwrap() = None;
}

fn has_scheme_cached(scheme: &str) -> bool {
    if let Some(m) = SCHEMES.lock().unwrap().as_ref() {
        if let Some(v) = m.get(scheme) { return *v; }
    }
    let gen = SCHEMES_GEN.load(std::sync::atomic::Ordering::SeqCst);
    let v = has_scheme(scheme);
    let mut g = SCHEMES.lock().unwrap();
    if gen != SCHEMES_GEN.load(std::sync::atomic::Ordering::SeqCst) { return v; } // refreshed meanwhile: discard
    g.get_or_insert_with(HashMap::new).insert(scheme.to_string(), v);
    v
}

/// `pref`: "auto" | an option key | "browser".
pub fn resolve(store: &str, pref: &str) -> StoreLaunchers {
    resolve_with(store, pref, has_scheme_cached)
}

fn resolve_with<F>(store: &str, pref: &str, has_scheme: F) -> StoreLaunchers
where
    F: Fn(&str) -> bool,
{
    let installed: Vec<&Opt> = options(store).iter().filter(|o| has_scheme(o.scheme)).collect();
    let chosen = match pref {
        "browser" => None,
        p => installed.iter().find(|o| o.key == p).or(installed.first()).map(|o| choice(o)),
    };
    StoreLaunchers { options: installed.into_iter().map(choice).collect(), chosen }
}

fn numeric(id: Option<&str>) -> Option<&str> {
    id.map(|i| i.trim_start_matches("gog-")).filter(|i| !i.is_empty() && i.bytes().all(|b| b.is_ascii_digit()))
}

/// A plain URL slug (letters, digits, `-`, `_`) or nothing.
fn slug(s: &str) -> Option<&str> {
    Some(s.trim_end_matches('/')).filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
}

/// Deep link for one launcher, if we have the data it needs.
pub fn link(store: &str, key: &str, url: &Url, id: Option<&str>) -> Option<String> {
    // The URL comes from remote data: only act on the store's own domain and plain slugs.
    let domains: &[&str] = match store { "steam" => &["steampowered.com", "steamcommunity.com"], "epic" => &["epicgames.com"], "gog" => &["gog.com"], _ => return None };
    let host = url.host_str()?;
    if !domains.iter().any(|d| host == *d || host.ends_with(&format!(".{d}"))) { return None; }
    match (store, key) {
        ("steam", _) => Some(match url.path().split_once("/app/").and_then(|(_, r)| r.split('/').next()).filter(|a| !a.is_empty() && a.bytes().all(|b| b.is_ascii_digit())) {
            Some(app) => format!("steam://store/{app}"),
            None => format!("steam://openurl/{url}"),
        }),
        ("epic", _) => url.path().split_once("/p/").and_then(|(_, s)| slug(s)).map(|s| format!("com.epicgames.launcher://store/p/{s}")),
        ("gog", "native") => numeric(id).map(|i| format!("goggalaxy://openGameView/{i}")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    #[ignore = "uses a temporary registry class on the Windows runner"]
    fn windows_smoke_url_protocol_vs_class_description() {
        // Use a unique per-user class, never an actual store scheme.
        let scheme = format!("dealdrop-test-{}-{}", std::process::id(), crate::now_ms());
        let key = format!(r"HKCU\Software\Classes\{scheme}");
        let reg = |args: &[&str]| std::process::Command::new("reg").args(args).output().unwrap().status.success();
        assert!(!reg(&["query", &key]));
        assert!(!has_scheme(&scheme));
        assert!(reg(&["add", &key, "/ve", "/d", "Example class", "/f"]));
        let description = reg(&["query", &format!(r"HKCR\{scheme}"), "/ve"]);
        let class_only = has_scheme(&scheme);
        let added = reg(&["add", &key, "/v", "URL Protocol", "/t", "REG_SZ", "/d", "", "/f"]);
        let missing_command = has_scheme(&scheme);
        let command = reg(&["add", &format!(r"{key}\shell\open\command"), "/ve", "/d", "example.exe %1", "/f"]);
        let protocol = has_scheme(&scheme);
        let removed = reg(&["delete", &key, "/v", "URL Protocol", "/f"]);
        let command_only = has_scheme(&scheme);
        assert!(reg(&["delete", &key, "/f"]));
        assert!(description && !class_only);
        assert!(added && !missing_command);
        assert!(command && protocol);
        assert!(removed && !command_only);
        assert!(!has_scheme(&scheme));
    }

    #[test]
    fn mac_launchers_need_a_bundle_in_either_applications_folder() {
        let root = std::env::temp_dir().join(format!("dealdrop-bundles-{}-{}", std::process::id(), crate::now_ms()));
        std::fs::create_dir(&root).unwrap();
        let system = root.join("Applications");
        let home = root.join("User Name");
        for (store, name) in [("steam", "Steam.app"), ("epic", "Epic Games Launcher.app"), ("gog", "GOG Galaxy.app")] {
            let scheme = options(store)[0].scheme;
            for dir in [&system, &home.join("Applications")] {
                let bundle = dir.join(name);
                assert!(!mac_bundle(scheme, &system, Some(&home)));
                std::fs::create_dir_all(bundle.join("Contents")).unwrap();
                assert!(!mac_bundle(scheme, &system, Some(&home)), "incomplete {name}");
                std::fs::write(bundle.join("Contents/Info.plist"), "<plist/>").unwrap();
                assert!(mac_bundle(scheme, &system, Some(&home)), "{bundle:?}");
                assert_eq!(mac_bundle(scheme, &system, None), dir == &system);
                std::fs::remove_dir_all(bundle).unwrap();
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn resolve_preferences_use_option_order_without_checking_the_os() {
        let installed = |scheme: &str| scheme == "goggalaxy";

        let auto = resolve_with("gog", "auto", installed);
        assert_eq!(auto.options.iter().map(|o| o.key).collect::<Vec<_>>(), ["native"]);
        assert_eq!(auto.chosen.as_ref().map(|o| o.key), Some("native"));

        let saved_heroic = resolve_with("gog", "heroic", installed);
        assert_eq!(saved_heroic.chosen.as_ref().map(|o| o.key), Some("native"));
        let saved_lutris = resolve_with("gog", "lutris", installed);
        assert_eq!(saved_lutris.chosen.as_ref().map(|o| o.key), Some("native"));

        let browser = resolve_with("gog", "browser", installed);
        assert_eq!(browser.chosen.as_ref().map(|o| o.key), None);
        assert_eq!(browser.options.len(), 1);
    }

    #[test]
    fn gog_ids_and_slugs_reject_the_odd_shapes_remote_data_can_send() {
        for bad in ["", " ", "gog-", "gog- 1", "gog-1 2", "gog-1/2", "gog-1?2", "gog-1#2", "gog-..", "gog-1¾", "-5", "gog--", "gog-1+2"] {
            assert_eq!(numeric(Some(bad)), None, "{bad}");
        }
        assert_eq!(numeric(None), None);
        assert_eq!(numeric(Some("gog-99999999999999999999")), Some("99999999999999999999")); // huge: still a plain digit string
        assert_eq!(numeric(Some("gog-01234")), Some("01234")); // leading zeros are not the link's business
        for bad in ["", "/", "//", " ", "a b", "a/b", "a?b", "a#b", "..", "café", "bad%2Fslug", "a+b"] {
            assert_eq!(slug(bad), None, "{bad}");
        }
        assert_eq!(slug("ok_slug-123"), Some("ok_slug-123"));
        assert_eq!(slug("trailing/"), Some("trailing"));
    }

    #[test]
    fn link_values_cannot_change_the_scheme_or_add_query_parts() {
        let u = |s: &str| Url::parse(s).unwrap();
        let gog = u("https://www.gog.com/en/game/x");
        for id in ["gog-1?a=b", "gog-1#f", "steam://evil", "gog-1/2", "gog-1 2"] {
            assert!(link("gog", "native", &gog, Some(id)).is_none(), "{id}");
        }
        assert_eq!(link("gog", "native", &gog, Some("gog-1207664643")).unwrap(), "goggalaxy://openGameView/1207664643");
        // the URL's own query and fragment are dropped with the path
        let epic = u("https://store.epicgames.com/en-US/p/slug?injected=1#frag");
        assert_eq!(link("epic", "native", &epic, None).unwrap(), "com.epicgames.launcher://store/p/slug");
        assert_eq!(link("steam", "native", &u("https://store.steampowered.com/app/60/?utm=1"), None).unwrap(), "steam://store/60");
    }

    #[test]
    fn deep_links() {
        let gog = Url::parse("https://www.gog.com/en/game/the_witcher_3_wild_hunt").unwrap();
        assert_eq!(link("gog", "native", &gog, Some("gog-1207664643")).unwrap(), "goggalaxy://openGameView/1207664643");
        let epic = Url::parse("https://store.epicgames.com/en-US/p/bad-cheese-4256d9").unwrap();
        assert_eq!(link("epic", "native", &epic, None).unwrap(), "com.epicgames.launcher://store/p/bad-cheese-4256d9");
        let steam = Url::parse("https://store.steampowered.com/app/60/Ricochet/").unwrap();
        assert_eq!(link("steam", "native", &steam, None).unwrap(), "steam://store/60");
        let sale = Url::parse("https://store.steampowered.com/specials").unwrap();
        assert_eq!(link("steam", "native", &sale, None).unwrap(), "steam://openurl/https://store.steampowered.com/specials");
        let id = "76561197960265728";
        let profile = Url::parse(&format!("https://steamcommunity.com/profiles/{id}")).unwrap();
        assert_eq!(link("steam", "native", &profile, None).unwrap(), format!("steam://openurl/https://steamcommunity.com/profiles/{id}"));
        // remote data can't aim a launcher at another site or smuggle odd characters into a slug
        let evil = Url::parse("https://evil.example/app/60/").unwrap();
        assert!(link("steam", "native", &evil, None).is_none());
        let odd = Url::parse("https://store.epicgames.com/en-US/p/a%20b;c").unwrap();
        assert!(link("epic", "native", &odd, None).is_none());
    }

    #[test]
    fn gog_ids_and_slugs_reject_untrusted_characters() {
        assert_eq!(numeric(Some("gog-1207664643")), Some("1207664643"));
        assert_eq!(numeric(Some("gog-12/3")), None);
        assert_eq!(slug("the_witcher-3/"), Some("the_witcher-3"));
        assert_eq!(slug("bad%2fslug"), None);
    }

    #[test]
    fn launcher_links_only_follow_the_stores_own_domain() {
        let u = |s: &str| Url::parse(s).unwrap();
        // A look-alike host is not the store's domain
        for bad in ["https://notsteampowered.com/app/60", "https://steampowered.com.evil.example/app/60",
                    "https://store.epicgames.com.evil.example/en-US/p/x", "https://gog.com.evil.example/en/game/x"] {
            assert!(link("steam", "native", &u(bad), Some("gog-1")).is_none(), "{bad}");
        }
        assert!(link("steam", "native", &u("https://store.steampowered.com.evil.example/app/60"), None).is_none());
        assert!(link("epic", "native", &u("https://store.epicgames.com.evil.example/en-US/p/x"), None).is_none());
        assert!(link("gog", "native", &u("https://gog.com.evil.example/en/game/x"), Some("gog-1")).is_none());
        // An unknown store has no launcher at all
        assert!(link("humble", "native", &u("https://store.steampowered.com/app/60"), None).is_none());
        // GOG's deep link needs a numeric id and its native client
        let gog = u("https://www.gog.com/en/game/the_witcher_3_wild_hunt");
        assert!(link("gog", "native", &gog, None).is_none());
        assert!(link("gog", "native", &gog, Some("gog-")).is_none());
        assert!(link("gog", "browser", &gog, Some("gog-1207664643")).is_none());
    }

    #[test]
    fn steam_links_fall_back_to_the_url_for_a_missing_app_id() {
        let u = |s: &str| Url::parse(s).unwrap();
        assert_eq!(link("steam", "native", &u("https://store.steampowered.com/app/60abc"), None).unwrap(),
            "steam://openurl/https://store.steampowered.com/app/60abc");
        // The community domain is Steam's too
        assert_eq!(link("steam", "native", &u("https://steamcommunity.com/profiles/7656119"), None).unwrap(),
            "steam://openurl/https://steamcommunity.com/profiles/7656119");
        // An Epic offer without a product slug has no deep link
        assert!(link("epic", "native", &u("https://store.epicgames.com/en-US/browse"), None).is_none());
        assert!(link("epic", "native", &u("https://store.epicgames.com/en-US/p/"), None).is_none());
        assert_eq!(link("epic", "native", &u("https://store.epicgames.com/en-US/p/bad-cheese/"), None).unwrap(),
            "com.epicgames.launcher://store/p/bad-cheese");
    }

    #[test]
    fn steam_links_do_not_build_a_deep_link_without_an_app_id() {
        let u = |s: &str| Url::parse(s).unwrap();
        assert_eq!(link("steam", "native", &u("https://store.steampowered.com/app/"), None).unwrap(),
            "steam://openurl/https://store.steampowered.com/app/");
    }

    #[test]
    fn scheme_answers_are_cached_per_session_until_refreshed() {
        // The cache must return the same answer without re-probing, and refresh clears it.
        // (Whatever the OS answers here, both reads must agree.)
        super::refresh_schemes();
        let a = super::has_scheme_cached("steam");
        let b = super::has_scheme_cached("steam");
        assert_eq!(a, b);
        {
            let c = super::SCHEMES.lock().unwrap();
            assert_eq!(c.as_ref().and_then(|m| m.get("steam")), Some(&a));
        }
        super::refresh_schemes();
        assert!(super::SCHEMES.lock().unwrap().is_none());
        let c = super::has_scheme_cached("steam");
        assert_eq!(c, a);
    }

    #[test]
    fn a_store_without_an_installed_launcher_has_nothing_to_choose() {
        let none = |_: &str| false;
        let every = |_: &str| true;
        assert!(resolve_with("gog", "auto", none).options.is_empty());
        assert!(resolve_with("gog", "auto", none).chosen.is_none());
        assert!(resolve_with("gog", "native", none).chosen.is_none()); // the wanted launcher isn't installed
        assert!(resolve_with("humble", "auto", every).options.is_empty());
        assert!(resolve_with("humble", "auto", every).chosen.is_none());
        assert_eq!(resolve_with("steam", "auto", every).chosen.as_ref().map(|c| c.key), Some("native"));
    }
}
