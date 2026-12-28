//! Running as a Flatpak, and updating it in place from a GitHub release's `.flatpak` bundle.
//! The bundle is installed through the host's `flatpak` (`flatpak-spawn --host`, which needs
//! `--talk-name=org.freedesktop.Flatpak`); a host helper then waits for this copy to exit and starts
//! the new one (the running copy holds the single-instance name, so it has to go first).

pub const APP_ID: &str = "com.dealdrop.desktop";

#[cfg(target_os = "linux")]
fn info() -> Option<String> { std::fs::read_to_string("/.flatpak-info").ok() }

#[cfg(target_os = "linux")]
pub fn in_flatpak() -> bool { std::path::Path::new("/.flatpak-info").exists() }

#[cfg(not(target_os = "linux"))]
pub fn in_flatpak() -> bool { false }

/// The host folders `XDG_CONFIG_HOME` / `XDG_DATA_HOME` point at: the sandbox's `HOST_XDG_*`
/// override when set, else the home defaults. `env` is `std::env::var_os` in the caller.
#[cfg(any(target_os = "linux", test))]
fn host_dirs(home: &std::path::Path, env: impl Fn(&str) -> Option<std::ffi::OsString>) -> [(String, std::path::PathBuf); 2] {
    [("XDG_CONFIG_HOME", ".config"), ("XDG_DATA_HOME", ".local/share")].map(|(var, default)| {
        let host = env(&format!("HOST_{var}")).filter(|p| !p.is_empty()).map_or_else(|| home.join(default), Into::into);
        (var.to_string(), host)
    })
}

/// Flatpak points `XDG_CONFIG_HOME` / `XDG_DATA_HOME` into `~/.var/app/<id>`. Point them back at the
/// host's folders (the manifest grants `dealdrop/` and `com.dealdrop.desktop/` in them), so config.json,
/// the autostart entry and the webview's storage are the same files the AppImage used.
/// Call before any thread starts.
#[cfg(target_os = "linux")]
pub fn use_host_dirs() {
    if !in_flatpak() { return; }
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    for (var, host) in host_dirs(&home, |k| std::env::var_os(k)) {
        std::env::set_var(var, host);
    }
}

#[cfg(not(target_os = "linux"))]
pub fn use_host_dirs() {}

/// `--user` unless this copy was installed system-wide (`app-path=` outside `~/.local/share/flatpak`).
#[cfg(any(target_os = "linux", test))]
fn installation(info: &str) -> &'static str {
    installation_in(info, std::env::var("HOME").ok().as_deref())
}

#[cfg(any(target_os = "linux", test))]
fn installation_in(info: &str, home: Option<&str>) -> &'static str {
    let path = info.lines().find_map(|l| l.strip_prefix("app-path=")).map(str::trim).unwrap_or("");
    if path.is_empty() || path.starts_with("/var/lib/flatpak/") { return "--system"; }
    if path.contains("/.local/share/flatpak/") { return "--user"; }
    // Custom path: user only when it sits under this account's home. /opt/flatpak stays system.
    if home.is_some_and(|h| !h.is_empty() && path.starts_with(h)) { "--user" } else { "--system" }
}

/// `flatpak-spawn --host` uses the helper's environment, so a custom `FLATPAK_USER_DIR` must be passed through.
#[cfg(any(target_os = "linux", test))]
fn host_flatpak() -> std::process::Command {
    let mut cmd = std::process::Command::new("flatpak-spawn");
    cmd.arg("--host");
    if let Ok(dir) = std::env::var("FLATPAK_USER_DIR") {
        if !dir.is_empty() { cmd.arg(format!("--env=FLATPAK_USER_DIR={dir}")); }
    }
    cmd
}

/// Ask the host which default installation owns this copy. Path guesses miss a user install on `/mnt`.
#[cfg(target_os = "linux")]
fn installation_flag(info: &str) -> String {
    let path = info.lines().find_map(|l| l.strip_prefix("app-path=")).map(str::trim).unwrap_or("");
    if !path.is_empty() {
        for flag in ["--user", "--system"] {
            let mut cmd = std::process::Command::new("timeout");
            cmd.args(["-k", "1", "5"]);
            let host = host_flatpak();
            cmd.arg(host.get_program()).args(host.get_args());
            let out = cmd.args(["flatpak", "info", flag, "--show-location", APP_ID])
                .output().ok().filter(|o| o.status.success());
            let Some(out) = out else { continue };
            let loc = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !loc.is_empty() && (path == loc || path.starts_with(&format!("{loc}/"))) {
                return flag.into();
            }
        }
        // Host lookup missed: a path outside the default system tree is a user install.
        if !path.starts_with("/var/lib/flatpak/") { return "--user".into(); }
    }
    installation(info).into()
}

#[cfg(any(target_os = "linux", test))]
fn instance_id(info: &str) -> Option<&str> {
    info.lines().find_map(|l| l.strip_prefix("instance-id=")).map(str::trim).filter(|id| !id.is_empty())
}

/// The host command that installs `bundle` over this copy (`installation` is `--user`/`--system`).
#[cfg(any(target_os = "linux", test))]
fn install_command(installation: &str, bundle: &std::path::Path) -> std::process::Command {
    let mut cmd = host_flatpak();
    // A system-wide install needs the password, but `-y` stops polkit asking, and without `-y`
    // flatpak answers its own "Proceed?" with no when there's no terminal. pkexec asks first.
    if installation == "--system" { cmd.arg("pkexec"); }
    cmd.args(["flatpak", "install", installation, "-y", "--reinstall", "--bundle"]).arg(bundle);
    cmd
}

/// The host helper that waits for this instance to exit and starts the new copy. Backgrounded on
/// the host so it outlives this sandbox; gives up after 60 s rather than start a second copy.
#[cfg(any(target_os = "linux", test))]
fn restart_command(id: &str) -> std::process::Command {
    use std::process::Stdio;
    const SCRIPT: &str = r#"(i=0; while flatpak ps --columns=instance | grep -qx "$1"; do [ $i -ge 300 ] && exit 1; sleep 0.2; i=$((i+1)); done; exec flatpak run "$2") >/dev/null 2>&1 &"#;
    let mut cmd = host_flatpak();
    cmd.args(["sh", "-c", SCRIPT, "sh", id, APP_ID])
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    cmd
}

/// The remote name the README and the `.flatpakref` give the signed repo. A `.flatpak` bundle gets `*-origin`.
#[cfg(any(target_os = "linux", test))]
const REPO_REMOTE: &str = "dealdrop";

/// The host's `flatpak info --show-origin` for this copy. `timeout`: a hung host call must not hold up the update check.
#[cfg(any(target_os = "linux", test))]
fn origin_command(installation: &str) -> std::process::Command {
    let mut cmd = std::process::Command::new("timeout");
    cmd.args(["-k", "1", "5"]);
    let host = host_flatpak();
    cmd.arg(host.get_program()).args(host.get_args());
    cmd.args(["flatpak", "info", installation, "--show-origin", APP_ID]);
    cmd
}

/// `origin` is the host's answer, `None` when it couldn't give one. No answer counts as a bundle:
/// a bundle user wrongly told "not for you" would silently never update again, while a repo user
/// wrongly shown the button only gets the old error, and the next check (or the click) asks again.
#[cfg(any(target_os = "linux", test))]
fn is_repo_origin(origin: Option<&str>) -> bool { origin.is_some_and(|o| o.trim() == REPO_REMOTE) }

/// This copy came from the signed repo, so `flatpak update` updates it and the unsigned bundle can't.
/// Blocks on the host; not cached, so a failed answer is retried on the next check.
#[cfg(target_os = "linux")]
pub fn from_repo() -> bool {
    let Some(info) = info() else { return false };
    let out = origin_command(&installation_flag(&info)).output().ok().filter(|o| o.status.success());
    is_repo_origin(out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).as_deref())
}

#[cfg(not(target_os = "linux"))]
pub fn from_repo() -> bool { false }

/// Installs the downloaded bundle over this copy and schedules the restart. The caller exits next.
#[cfg(target_os = "linux")]
pub fn install(bundle: &[u8]) -> Result<(), String> {
    let info = info().ok_or("DealDrop isn't running as a Flatpak")?;
    // The sandbox's cache folder (~/.var/app/<id>/cache) has the same path on the host.
    let dir = std::env::var_os("XDG_CACHE_HOME").map(std::path::PathBuf::from).ok_or("No cache folder to download into")?;
    let file = dir.join("dealdrop-update.flatpak");
    std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&file, bundle)).map_err(|e| {
        let _ = std::fs::remove_file(&file); // a half-written bundle
        format!("Couldn't save the update to {}: {e}", file.display())
    })?;
    let out = install_command(&installation_flag(&info), &file).output()
        .map_err(|e| format!("Couldn't start Flatpak: {e}"));
    let _ = std::fs::remove_file(&file);
    let out = out?;
    // pkexec: prompt dismissed, or not authorized (what KDE's Cancel button gives).
    if matches!(out.status.code(), Some(126 | 127)) { return Err("Cancelled at the password prompt".into()); }
    if !out.status.success() {
        let err = String::from_utf8_lossy(if out.stderr.is_empty() { &out.stdout } else { &out.stderr }).trim().to_string();
        return Err(format!("Flatpak couldn't install the update: {err}"));
    }
    let id = instance_id(&info).ok_or("Updated. Quit DealDrop from the tray and start it again to use the new version")?;
    restart_command(id).status()
        .map_err(|e| format!("Updated, but couldn't restart DealDrop ({e}). Quit it from the tray and start it again"))?;
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn install(_: &[u8]) -> Result<(), String> { Err("Only the Flatpak build updates itself".into()) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flatpak_info_picks_the_installation_and_instance() {
        let user = "[Application]\nname=com.dealdrop.desktop\n\n[Instance]\ninstance-id=1234567\napp-path=/home/me/.local/share/flatpak/app/com.dealdrop.desktop/x86_64/master/abc/files\n";
        assert_eq!(installation(user), "--user");
        assert_eq!(instance_id(user), Some("1234567"));
        let system = "[Instance]\ninstance-id=\napp-path=/var/lib/flatpak/app/com.dealdrop.desktop/x86_64/master/abc/files\n";
        assert_eq!(installation(system), "--system");
        assert_eq!(instance_id(system), None);
        // No app-path at all (an older runtime): not provably in the user's home, so --system asks for the password
        assert_eq!(installation("[Instance]\ninstance-id=x\n"), "--system");
    }

    #[test]
    fn flatpak_info_parsing_survives_odd_but_legal_text() {
        // Windows line endings: the \r is stripped with the line ending, both keys still read
        let crlf = "[Instance]\r\ninstance-id=abc123\r\napp-path=/home/me/.local/share/flatpak/app/com.dealdrop.desktop/x86_64/stable/files\r\n";
        assert_eq!(installation(crlf), "--user");
        assert_eq!(instance_id(crlf), Some("abc123"));
        // Extra spaces around a value
        let spaced = "[Instance]\ninstance-id= 777 \napp-path= /home/me/.local/share/flatpak/app/x/files\n";
        assert_eq!(installation(spaced), "--user");
        assert_eq!(instance_id(spaced), Some("777"));
        // The [Instance] section coming after other sections, with a system app-path
        let later = "[Application]\nname=com.dealdrop.desktop\n\n[Context]\nfilesystems=host\n\n[Instance]\ninstance-id=late\napp-path=/var/lib/flatpak/app/com.dealdrop.desktop/files\n";
        assert_eq!(installation(later), "--system");
        let custom_user = "[Instance]\napp-path=/home/me/flatpaks/app/com.dealdrop.desktop/files\n";
        assert_eq!(installation_in(custom_user, Some("/home/me")), "--user");
        let custom_system = "[Instance]\napp-path=/opt/flatpak/app/com.dealdrop.desktop/files\n";
        assert_eq!(installation_in(custom_system, Some("/home/me")), "--system");
        let custom_mnt = "[Instance]\napp-path=/mnt/games/flatpak/app/com.dealdrop.desktop/files\n";
        assert_eq!(installation_in(custom_mnt, Some("/home/me")), "--system"); // host lookup decides at runtime
        assert_eq!(instance_id(later), Some("late"));
        // Only a value that trims to empty is no id
        assert_eq!(instance_id("[Instance]\ninstance-id=   \n"), None);
    }

    #[test]
    fn update_commands_keep_odd_paths_and_ids_as_single_arguments() {
        // A bundle path with spaces stays one argument after --bundle
        let args: Vec<_> = install_command("--user", std::path::Path::new("/cache/My Updates/dealdrop-update.flatpak"))
            .get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(host_args(&args), ["flatpak", "install", "--user", "-y", "--reinstall", "--bundle", "/cache/My Updates/dealdrop-update.flatpak"]);
        // The instance id travels as $1, never spliced into the script text
        let cmd = restart_command("0cf9 weird -id");
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        let rest = host_args(&args);
        assert_eq!(&rest[..2], &["sh", "-c"]);
        assert!(!rest[2].contains("0cf9"), "the id must not be inside the script: {}", rest[2]);
        assert_eq!(&rest[3..], &["sh", "0cf9 weird -id", APP_ID]);
    }

    #[test]
    fn host_dirs_follow_the_host_overrides_and_fall_back_to_home() {
        let home = std::path::Path::new("/home/me");
        let get = |k: &str| match k {
            "HOST_XDG_CONFIG_HOME" => Some("/host/cfg".into()),
            _ => None,
        };
        let dirs = host_dirs(home, get);
        assert_eq!(dirs[0].0, "XDG_CONFIG_HOME");
        assert_eq!(dirs[0].1, std::path::Path::new("/host/cfg"));
        assert_eq!(dirs[1].1, home.join(".local/share")); // no override: the home default
        // An empty override is no override
        let both = host_dirs(home, |k| Some(if k == "HOST_XDG_DATA_HOME" { "".into() } else { "/h".into() }));
        assert_eq!(both[0].1, std::path::Path::new("/h"));
        assert_eq!(both[1].1, home.join(".local/share"));
    }

    #[test]
    fn install_command_goes_through_pkexec_only_for_a_system_install() {
        let bundle = std::path::Path::new("/cache/dealdrop-update.flatpak");
        let args = |flag| -> Vec<String> {
            let cmd = install_command(flag, bundle);
            assert_eq!(cmd.get_program(), "flatpak-spawn");
            cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect()
        };
        let install = |flag: &'static str| ["flatpak", "install", flag, "-y", "--reinstall", "--bundle", "/cache/dealdrop-update.flatpak"];
        assert_eq!(host_args(&args("--user")), install("--user"));
        let system = args("--system");
        let rest = host_args(&system);
        assert_eq!(rest[0], "pkexec");
        assert_eq!(rest[1..], install("--system"));
    }

    #[test]
    fn only_the_signed_repo_counts_as_a_repo_install() {
        assert!(is_repo_origin(Some("dealdrop\n")));
        assert!(!is_repo_origin(Some("dealdrop-origin\n"))); // only the exact name
        assert!(!is_repo_origin(Some("desktop-origin\n"))); // what flatpak really names it
        assert!(!is_repo_origin(Some("")));
        assert!(!is_repo_origin(None)); // the host didn't answer: keep the bundle's update
    }

    #[test]
    fn origin_command_asks_the_host_about_this_installation() {
        let cmd = origin_command("--user");
        assert_eq!(cmd.get_program(), "timeout");
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args[3], "flatpak-spawn");
        assert_eq!(host_args(&args[4..]), ["flatpak", "info", "--user", "--show-origin", APP_ID]);
    }

    #[test]
    fn restart_command_waits_for_this_instance_then_runs_the_app() {
        let cmd = restart_command("1234567");
        assert_eq!(cmd.get_program(), "flatpak-spawn");
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        let rest = host_args(&args);
        assert_eq!(&rest[..2], &["sh", "-c"]);
        let script = &rest[2];
        assert!(script.contains("flatpak ps") && script.contains("flatpak run"), "{script}");
        assert_eq!(&rest[3..], &["sh", "1234567", APP_ID]); // $1 = instance to wait for, $2 = the app
    }

    fn host_args(args: &[String]) -> &[String] {
        assert_eq!(args.first().map(String::as_str), Some("--host"));
        if args.get(1).is_some_and(|a| a.starts_with("--env=FLATPAK_USER_DIR=")) { &args[2..] } else { &args[1..] }
    }

    #[test]
    fn restart_command_forwards_the_same_host_env_as_other_flatpak_calls() {
        let host: Vec<_> = host_flatpak().get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        let restart: Vec<_> = restart_command("1").get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(&restart[..host.len()], host.as_slice());
    }
}
