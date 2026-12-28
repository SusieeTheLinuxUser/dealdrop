//! "Start DealDrop when I log in". The OS entry is the only record of the choice (nothing in
//! Settings): an XDG autostart file on Linux, a `Run` registry value on Windows, a LaunchAgent on
//! macOS. Each starts the app with `--hidden`, so it comes up in the tray.

#[cfg(any(target_os = "linux", target_os = "macos", test))]
use std::path::{Path, PathBuf};

pub const HIDDEN: &str = "--hidden";

/// The path to start.
fn exe() -> Result<String, String> {
    std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).map_err(|e| format!("Couldn't find DealDrop's own path: {e}"))
}

/// `dir/autostart/dealdrop.desktop`, `dir` being `$XDG_CONFIG_HOME` (or `~/.config`).
#[cfg(any(target_os = "linux", test))]
fn desktop_path(config: &Path) -> PathBuf { config.join("autostart").join("dealdrop.desktop") }

/// Desktop-entry `Exec` argument: quoted, with the spec's escapes (backslashes are doubled once
/// for the quoting rule and again for the string-value rule; `%` is a field code otherwise).
#[cfg(any(target_os = "linux", test))]
fn exec_arg(path: &str) -> String {
    let mut s = String::from("\"");
    for c in path.chars() {
        match c {
            '"' | '`' | '$' => { s.push_str("\\\\"); s.push(c); }
            '\\' => s.push_str("\\\\\\\\"),
            '%' => s.push_str("%%"),
            c => s.push(c),
        }
    }
    s.push('"');
    s
}

/// The `Exec=` line: the Flatpak through `flatpak run`, anything else (a source build) by its path.
#[cfg(target_os = "linux")]
fn exec_line() -> Result<String, String> {
    if crate::update::in_flatpak() { return Ok(format!("Exec=flatpak run {} {HIDDEN}", crate::update::APP_ID)); }
    Ok(format!("Exec={} {HIDDEN}", exec_arg(&exe()?)))
}

/// `Icon` is a file path: a source build installs no themed `dealdrop` icon, so `set` copies the
/// icon next to config.json.
#[cfg(any(target_os = "linux", test))]
fn desktop_entry(exec: &str, icon: &Path) -> String {
    // Icon is a desktop-file string value: a backslash must be doubled and a newline written as
    // `\n`, or the desktop eats the backslash / breaks the entry when it reads the file back.
    let icon = icon.display().to_string().replace('\\', "\\\\").replace('\n', "\\n");
    format!("[Desktop Entry]\nType=Application\nName=DealDrop\n{exec}\nIcon={icon}\nX-GNOME-Autostart-enabled=true\n")
}

#[cfg(target_os = "linux")]
const ICON: &[u8] = include_bytes!("../icons/128x128.png");

/// Matches `identifier` in tauri.conf.json.
#[cfg(any(target_os = "macos", test))]
const AGENT_LABEL: &str = "com.dealdrop.desktop";

#[cfg(any(target_os = "macos", test))]
fn launch_agent(exe: &str) -> String {
    let exe = exe.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{AGENT_LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{exe}</string>
    <string>{HIDDEN}</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
</dict>
</plist>
"#)
}

/// `$XDG_CONFIG_HOME` or `~/.config`: holds both `autostart/` and DealDrop's own `dealdrop/`.
#[cfg(target_os = "linux")]
fn config_home() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
}

#[cfg(target_os = "macos")]
fn entry() -> Option<(PathBuf, fn(&str) -> String)> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    Some((home.join("Library/LaunchAgents").join(format!("{AGENT_LABEL}.plist")), launch_agent))
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn write(path: &Path, text: impl AsRef<[u8]>) -> Result<(), String> {
    if std::fs::read(path).is_ok_and(|old| old == text.as_ref()) { return Ok(()); } // unchanged: leave it alone
    if let Some(dir) = path.parent() { std::fs::create_dir_all(dir).map_err(|e| format!("Couldn't create {}: {e}", dir.display()))?; }
    std::fs::write(path, text).map_err(|e| format!("Couldn't write {}: {e}", path.display()))
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn remove(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("Couldn't remove {}: {e}", path.display())),
        _ => Ok(()),
    }
}

/// Desktop-entry `Exec=` line back to the path `exec_arg` quoted; None if it isn't one of ours.
#[cfg(any(target_os = "linux", test))]
fn exec_path(line: &str) -> Option<String> {
    let mut rest = line.strip_prefix("Exec=\"")?;
    let mut out = String::new();
    loop {
        if let Some(r) = rest.strip_prefix(r"\\\\") { out.push('\\'); rest = r; }
        else if let Some(r) = rest.strip_prefix(r"\\").or_else(|| rest.strip_prefix("%")) {
            let c = r.chars().next()?;
            out.push(c); rest = &r[c.len_utf8()..];
        } else {
            let c = rest.chars().next()?;
            if c == '"' { return Some(out); }
            out.push(c); rest = &rest[c.len_utf8()..];
        }
    }
}

/// The entry with only its `Exec=` line replaced by `exec`, when the app its quoted path records is
/// gone. Everything else is kept, e.g. `Hidden=true` or `X-GNOME-Autostart-enabled=false` from the
/// desktop's own autostart settings — and so is every other `Exec=` line: only the first quoted one
/// (the one `exec_path` parses, the main entry's) is ours to repoint, so a `[Desktop Action …]` group
/// keeps launching what it launched. A recorded app that still exists is left alone, so trying another
/// copy doesn't take the entry over. The Flatpak passes `exists = |_| false`: it takes over an entry
/// left by an AppImage (which it can't see from the sandbox), and its own unquoted line is never repointed.
#[cfg(any(target_os = "linux", test))]
fn repaired_entry(text: &str, exec: &str, exists: impl Fn(&str) -> bool) -> Option<String> {
    let mut parsed = None;
    for (i, l) in text.lines().enumerate() {
        if let Some(path) = exec_path(l) { parsed = Some((i, path)); break; }
    }
    let (idx, old) = parsed?;
    if exists(&old) || text.lines().any(|l| l == exec) { return None; }
    let mut lines: Vec<&str> = text.lines().collect();
    lines[idx] = exec;
    Some(lines.join("\n") + "\n")
}

/// False when the desktop's own autostart settings switched our entry off: those keep the file and add
/// `Hidden=true` / `X-GNOME-Autostart-enabled=false`, so the file existing is not "on". Turning it on
/// again rewrites the whole entry, which drops them.
#[cfg(any(target_os = "linux", test))]
fn entry_enabled(text: &str) -> bool {
    // Only `[Desktop Entry]` keys count (an action group may say Hidden=true), and the spec
    // allows spaces around `=`.
    let mut in_entry = true;
    !text.lines().map(str::trim).any(|l| {
        if l.starts_with('[') { in_entry = l == "[Desktop Entry]"; return false; }
        let Some((key, value)) = l.split_once('=') else { return false };
        in_entry && matches!((key.trim(), value.trim()), ("Hidden", "true") | ("X-GNOME-Autostart-enabled", "false"))
    })
}

/// Held across reading and writing the entry, so the startup repair and the Settings toggle can't interleave.
#[cfg(target_os = "linux")]
static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// At startup, repair an entry whose app is gone (or, in the Flatpak, left by the old AppImage), which
/// would otherwise start nothing while the toggle still shows On. Release builds only, so
/// `cargo tauri dev` never points it at a dev binary. Windows (MSI) and macOS (/Applications) install
/// to a fixed path, and a Mac app run from the DMG or a translocated path must not take it over.
#[cfg(target_os = "linux")]
pub fn refresh() {
    if cfg!(debug_assertions) { return; }
    let _lock = LOCK.lock();
    let Some(path) = config_home().map(|c| desktop_path(&c)) else { return };
    let (Ok(text), Ok(exec)) = (std::fs::read_to_string(&path), exec_line()) else { return };
    let flatpak = crate::update::in_flatpak();
    if let Some(fixed) = repaired_entry(&text, &exec, |p| !flatpak && Path::new(p).exists()) {
        if let Err(e) = write(&path, fixed) { eprintln!("autostart refresh failed: {e}"); }
    }
}

#[cfg(not(target_os = "linux"))]
pub fn refresh() {}

#[cfg(target_os = "linux")]
pub fn get() -> bool {
    let _lock = LOCK.lock();
    config_home().and_then(|c| std::fs::read_to_string(desktop_path(&c)).ok()).is_some_and(|text| entry_enabled(&text))
}

#[cfg(target_os = "linux")]
pub fn set(on: bool) -> Result<(), String> {
    let _lock = LOCK.lock();
    let config = config_home().ok_or("Couldn't find your home folder")?;
    let icon = config.join("dealdrop").join("autostart-icon.png");
    if !on { return remove(&desktop_path(&config)).and(remove(&icon)); }
    write(&icon, ICON)?;
    write(&desktop_path(&config), desktop_entry(&exec_line()?, &icon))
}

#[cfg(target_os = "macos")]
pub fn get() -> bool { entry().is_some_and(|(p, _)| p.exists()) }

/// True when the app runs from a mounted DMG or a Gatekeeper-translocated copy: that path is gone
/// after eject/reboot, so a LaunchAgent written from it would silently stop working.
#[cfg(any(target_os = "macos", test))]
fn transient_mac_path(p: &str) -> bool { p.starts_with("/Volumes/") || p.contains("/AppTranslocation/") }

#[cfg(target_os = "macos")]
pub fn set(on: bool) -> Result<(), String> {
    let (path, text) = entry().ok_or("Couldn't find your home folder")?;
    if on {
        let exe = exe()?;
        if transient_mac_path(&exe) { return Err("Quit DealDrop from the tray menu, move it to your Applications folder, open it from there, then turn this on".into()); }
        write(&path, &text(&exe))
    } else { remove(&path) }
}

#[cfg(target_os = "windows")]
const RUN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

#[cfg(target_os = "windows")]
fn reg(args: &[&str]) -> std::io::Result<std::process::Output> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("reg")
        .args(args)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW: no console flash
        .output()
}

#[cfg(target_os = "windows")]
pub fn get() -> bool { has_run_value(RUN) && !startup_disabled() }

#[cfg(target_os = "windows")]
fn startup_disabled() -> bool {
    // Task Manager writes StartupApproved\Run; a leading 03 means the user turned it off.
    let Ok(out) = reg(&["query", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run", "/v", "DealDrop"]) else { return false };
    if !out.status.success() { return false; }
    // `reg query` prints REG_BINARY without spaces, e.g. 03000000...
    String::from_utf8_lossy(&out.stdout).split("REG_BINARY").nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .is_some_and(|hex| hex.to_ascii_lowercase().starts_with("03"))
}

#[cfg(target_os = "windows")]
fn has_run_value(key: &str) -> bool { reg(&["query", key, "/v", "DealDrop"]).is_ok_and(|o| o.status.success()) }

#[cfg(target_os = "windows")]
pub fn set(on: bool) -> Result<(), String> {
    let path = if on { Some(exe()?) } else { None };
    set_run_value(RUN, path.as_deref())?;
    // Turning it back on must clear Task Manager's disabled flag, or get() stays false.
    if on {
        let _ = reg(&["delete", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run", "/v", "DealDrop", "/f"]);
        if startup_disabled() { return Err("Windows still has start at login turned off".into()); }
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn set_run_value(key: &str, path: Option<&str>) -> Result<(), String> {
    let out = if let Some(path) = path {
        let cmd = format!("\"{path}\" {HIDDEN}");
        reg(&["add", key, "/v", "DealDrop", "/t", "REG_SZ", "/d", &cmd, "/f"])
    } else {
        reg(&["delete", key, "/v", "DealDrop", "/f"])
    }
    .map_err(|e| format!("Couldn't run reg: {e}"))?;
    // `reg delete` fails when the value is already gone; only the end state matters.
    if has_run_value(key) == path.is_some() { Ok(()) } else { Err(format!("reg failed: {}", String::from_utf8_lossy(&out.stderr).trim())) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    #[ignore = "uses a temporary registry key on the Windows runner"]
    fn windows_smoke_login_command_round_trip() {
        // Never write to Run, even on CI.
        let key = format!(r"HKCU\Software\DealDropTest-{}-{}", std::process::id(), crate::now_ms());
        assert!(!reg(&["query", &key]).unwrap().status.success());
        let enabled = set_run_value(&key, Some(r"C:\Program Files\DealDrop\dealdrop.exe"));
        let saved = reg(&["query", &key, "/v", "DealDrop"]).unwrap();
        let disabled = set_run_value(&key, None);
        assert!(reg(&["delete", &key, "/f"]).unwrap().status.success());
        enabled.unwrap();
        let text = String::from_utf8_lossy(&saved.stdout);
        assert!(text.trim_end().ends_with(r#""C:\Program Files\DealDrop\dealdrop.exe" --hidden"#), "{text}");
        disabled.unwrap();
    }

    fn quoted(path: &str) -> String { format!("Exec={} {HIDDEN}", exec_arg(path)) }

    #[test]
    fn desktop_entry_quotes_the_path() {
        let text = desktop_entry(&quoted("/home/me/My Apps/dealdrop"), Path::new("/home/me/.config/dealdrop/autostart-icon.png"));
        assert!(text.starts_with("[Desktop Entry]\n"));
        assert!(text.contains("\nExec=\"/home/me/My Apps/dealdrop\" --hidden\n"));
        for line in ["Type=Application", "Name=DealDrop", "Icon=/home/me/.config/dealdrop/autostart-icon.png", "X-GNOME-Autostart-enabled=true"] {
            assert!(text.lines().any(|l| l == line), "missing {line}");
        }
        assert_eq!(exec_arg(r#"/a "b" $c `d` \e 100%"#), r#""/a \\"b\\" \\$c \\`d\\` \\\\e 100%%""#);
    }

    #[test]
    fn a_missing_app_is_repaired_and_desktop_settings_are_kept() {
        for p in ["/home/me/Apps/DealDrop_0.8.0_amd64.AppImage", r#"/a "b" $c `d` \e 100%"#, "/ünï/çødé"] {
            assert_eq!(exec_path(&quoted(p)).as_deref(), Some(p));
        }
        let old = desktop_entry(&quoted("/apps/DealDrop_0.8.0_amd64.AppImage"), Path::new("/i.png")).replace("enabled=true", "enabled=false") + "Hidden=true\n";
        let new = quoted("/opt/dealdrop");
        assert_eq!(repaired_entry(&old, &new, |_| false).unwrap(), old.replace("\"/apps/DealDrop_0.8.0_amd64.AppImage\"", "\"/opt/dealdrop\"")); // only Exec= changed; the user's "off" stays
        assert!(repaired_entry(&old, &new, |_| true).is_none()); // another copy that still exists keeps it
        assert!(repaired_entry("[Desktop Entry]\nExec=other\n", &new, |_| false).is_none()); // not ours
    }

    #[test]
    fn the_flatpak_takes_over_the_appimage_entry_once() {
        let flatpak = format!("Exec=flatpak run {} {HIDDEN}", crate::update::APP_ID);
        assert_eq!(flatpak, "Exec=flatpak run com.dealdrop.desktop --hidden");
        let old = desktop_entry(&quoted("/apps/DealDrop_0.9.2_amd64.AppImage"), Path::new("/i.png")) + "Hidden=true\n";
        let fixed = repaired_entry(&old, &flatpak, |_| false).unwrap();
        assert!(fixed.lines().any(|l| l == flatpak) && fixed.contains("Hidden=true\n") && fixed.contains("Icon=/i.png"));
        assert!(repaired_entry(&fixed, &flatpak, |_| false).is_none()); // already the Flatpak's
        assert!(repaired_entry(&fixed, &quoted("/opt/dealdrop"), |_| false).is_none()); // a source build doesn't take it back
    }

    #[test]
    fn repair_repoints_only_the_main_exec_line() {
        let old = desktop_entry(&quoted("/gone/DealDrop_0.8.0_amd64.AppImage"), Path::new("/i.png"))
            + "\n[Desktop Action new-window]\nName=New Window\nExec=\"/usr/bin/other\" --flag\n";
        let new = quoted("/opt/dealdrop");
        let fixed = repaired_entry(&old, &new, |_| false).unwrap();
        assert!(fixed.lines().any(|l| l == new), "the main Exec= is repointed");
        assert!(fixed.contains("Exec=\"/usr/bin/other\" --flag"), "the action group's own Exec= is untouched");
        assert!(!fixed.contains("/gone/DealDrop_0.8.0_amd64.AppImage"));
        // already repaired: nothing to do
        assert!(repaired_entry(&fixed, &new, |_| false).is_none());
    }

    #[test]
    fn the_icon_path_is_escaped_for_the_desktop_file() {
        // Icon is a string value: the desktop reads `\\` back as one `\`, so a raw backslash in the
        // path would be eaten (and a raw newline would break the entry into two lines)
        let text = desktop_entry(&quoted("/opt/dealdrop"), Path::new(r#"/ünï/back\slash/i.png"#));
        assert!(text.contains(r#"Icon=/ünï/back\\slash/i.png"#), "{text}");
        assert_eq!(text.lines().count(), 6, "one line per key: {text}");
        let text = desktop_entry(&quoted("/opt/dealdrop"), Path::new("/a\nb/icon.png"));
        assert!(text.contains("Icon=/a\\nb/icon.png"), "{text}");
        assert_eq!(text.lines().count(), 6, "one line per key: {text}");
    }

    #[test]
    fn exec_quoting_round_trips_nasty_paths() {
        for p in [
            "/opt/Deal Drop (2026)/dealdrop", // spaces and parentheses
            r#"/a "q" $b `c` \d 100%% /e"#,   // every escaped character, and a doubled field code
            "/ünï/çøDE/DealDrop",             // unicode
            "%leading", "trailing%", "%%",    // field codes at the edges
            "\"", "$", "`", "\\", "\\%$`\"",  // bare escape characters, and all of them in a row
        ] {
            assert_eq!(exec_path(&quoted(p)).as_deref(), Some(p), "{p}");
        }
    }

    #[test]
    fn launch_agent_quotes_are_legal_xml_text() {
        // Only & < > need escaping in element text; " and ' pass through (launchd parses it as XML)
        let text = launch_agent(r#"/Applications/Deal"Drop 'X'.app/Contents/MacOS/dealdrop"#);
        assert!(text.contains(r#"<string>/Applications/Deal"Drop 'X'.app/Contents/MacOS/dealdrop</string>"#), "{text}");
    }

    #[test]
    fn launch_agent_runs_hidden_at_login() {
        let text = launch_agent("/Applications/Deal & Drop.app/Contents/MacOS/DealDrop");
        assert!(text.contains("<string>com.dealdrop.desktop</string>"));
        assert!(text.contains("<array>\n    <string>/Applications/Deal &amp; Drop.app/Contents/MacOS/DealDrop</string>\n    <string>--hidden</string>\n  </array>"));
        assert!(text.contains("<key>RunAtLoad</key>\n  <true/>"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_reads_the_launch_agent_arguments() {
        use std::io::Write;
        use std::process::{Command, Stdio};

        // Ask Apple's parser without installing a LaunchAgent.
        let exe = "/Applications/Deal & Drop.app/Contents/MacOS/DealDrop";
        let mut parser = Command::new("/usr/bin/plutil").args(["-convert", "json", "-o", "-", "--", "-"])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        parser.stdin.take().unwrap().write_all(launch_agent(exe).as_bytes()).unwrap();
        let output = parser.wait_with_output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stdout));
        let plist: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(plist["Label"], "com.dealdrop.desktop");
        assert_eq!(plist["ProgramArguments"], serde_json::json!([exe, "--hidden"]));
        assert_eq!(plist["RunAtLoad"], true);
    }

    #[test]
    fn the_launch_agent_escapes_the_app_path() {
        let text = launch_agent("/Applications/Deal & <Drop>.app/Contents/MacOS/DealDrop");
        assert!(text.contains("/Applications/Deal &amp; &lt;Drop&gt;.app/Contents/MacOS/DealDrop"));
        assert!(!text.contains("<Drop>"));
    }

    #[test]
    fn a_dmg_or_translocated_path_cannot_autostart() {
        assert!(transient_mac_path("/Volumes/DealDrop/DealDrop.app/Contents/MacOS/dealdrop"));
        assert!(transient_mac_path("/private/var/folders/xy/T/AppTranslocation/ABC/d/DealDrop.app/Contents/MacOS/dealdrop"));
        assert!(!transient_mac_path("/Applications/DealDrop.app/Contents/MacOS/dealdrop"));
    }

    #[test]
    fn only_our_own_exec_line_is_read_back() {
        assert_eq!(exec_path(r#"Exec="/apps/dealdrop" --hidden"#).as_deref(), Some("/apps/dealdrop"));
        assert!(exec_path("Exec=/apps/dealdrop").is_none()); // not quoted
        assert!(exec_path("Exec=").is_none());
        assert!(exec_path("Exec").is_none());
        assert!(exec_path(" X-Exec=\"/apps/x\"").is_none());
    }

    #[test]
    fn a_desktop_entry_switched_off_by_the_desktop_is_not_on() {
        let text = desktop_entry(&quoted("/opt/dealdrop"), Path::new("/i.png"));
        assert!(entry_enabled(&text));
        assert!(!entry_enabled(&(text.clone() + "Hidden=true\n")));
        assert!(!entry_enabled(&text.replace("enabled=true", "enabled=false")));
        assert!(entry_enabled("Hidden=false\nX-GNOME-Autostart-enabled=true\n"));
        assert!(!entry_enabled(&(text.clone() + "Hidden = true\n")));
        assert!(!entry_enabled(&text.replace("enabled=true", "enabled = false")));
        assert!(entry_enabled(&(text.clone() + "\n[Desktop Action Quit]\nHidden=true\n")));
    }

    #[test]
    fn autostart_file_is_written_and_removed() {
        let base = std::env::temp_dir().join(format!("dealdrop-autostart-test-{}", std::process::id()));
        let path = desktop_path(&base);
        assert_eq!(path, base.join("autostart/dealdrop.desktop"));
        write(&path, desktop_entry(&quoted("/opt/Deal Drop/dealdrop"), &base.join("dealdrop/autostart-icon.png"))).unwrap();
        assert!(std::fs::read_to_string(&path).unwrap().contains("Exec=\"/opt/Deal Drop/dealdrop\" --hidden"));
        // Writing the same text again (turning it on twice) does not touch the file: it works even read-only.
        let text = std::fs::read(&path).unwrap();
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&path, perms.clone()).unwrap();
        write(&path, &text).unwrap();
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        std::fs::set_permissions(&path, perms).unwrap();
        write(&path, desktop_entry(&quoted("/opt/dealdrop-9"), &base.join("i.png"))).unwrap();
        assert!(std::fs::read_to_string(&path).unwrap().contains("Exec=\"/opt/dealdrop-9\" --hidden"));
        remove(&path).unwrap();
        assert!(!path.exists());
        remove(&path).unwrap(); // already gone is fine
        std::fs::remove_dir_all(&base).unwrap();
    }
}
