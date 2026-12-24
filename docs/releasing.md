# Releases, the Flatpak repo and in-app updates

Read this before a release, and before you change `scripts/`, `release.yml`, `flatpak/` or `update.rs`. The rules you must never break are in [AGENTS.md](../AGENTS.md).

## What a release contains

| File | Made by |
|---|---|
| `DealDrop_<ver>_x86_64.flatpak` | `scripts/release-linux.sh`, on the maintainer's PC |
| `DealDrop_<ver>_x64_en-US.msi` | `release.yml`, on GitHub |
| `DealDrop_<ver>_universal.dmg` (Intel and Apple Silicon) | `release.yml`, on GitHub |

- **The names matter.** The app offers a release only once the file for its own platform is attached (`asset_for` in `sources.rs`).
- **Every file needs a `.sha256` next to it** (`sha256sum` format, bare file name). The script and the workflow make them. If you upload a file by hand, upload its `.sha256` too: the Flatpak refuses to install an update without a matching one.
- `.msi.sha256` has a `*` before the file name. `sha256sum -c` accepts it.
- Releases up to v0.10.3 have no checksums. That's fine: builds that check them only install newer versions.
- The Windows and macOS files are unsigned, so both systems warn on first start. [TESTING.md](../TESTING.md) §1 says what to click.

## Steps

1. On `dev`, bump the version in **all four places**: `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock`, `src-tauri/tauri.conf.json` and `UA` in `src-tauri/src/sources.rs`. CI and the Flatpak build use `--locked`, so a stale `Cargo.lock` fails them. The metainfo file needs no bump: `@VERSION@` and `@DATE@` are filled in at build time. Update `CHANGELOG.md` and the docs, commit and push.
2. Build and test the Flatpak without publishing it (next section). `main` and `v*` tags can't be moved back.
3. Fast-forward `main`: `git switch main && git merge --ff-only dev && git push`, then `git switch dev`.
4. **Linux first.** Publish the Flatpak in one of two ways:
   - `RELEASE_NOTES="…" scripts/release-linux.sh` builds it again, creates the release and signs the build into the Flatpak repo.
   - To publish the exact bundle you tested: run the script's own `gh release create … --target main` line by hand, then `scripts/publish-flatpak-repo.sh`. That signs the build already in `src-tauri/target/flatpak/repo`.
5. **Only when the maintainer has confirmed that the Linux build works:** `gh workflow run release.yml -f tag=vX.Y.Z`. Windows and macOS can't be built on Linux, so GitHub does it. It builds the code of that tag and adds the .msi and .dmg to the same release. The workflow file itself is taken from the default branch, `dev`.
6. Check that the release has all three files and all three `.sha256` files before you announce it.

`release-linux.sh` needs `flatpak`, `flatpak-builder` (or the `org.flatpak.Builder` Flatpak), `ostree`, `gpg` and `gh`. It installs the GNOME SDK and the Rust extension from Flathub, for this user only.

## Testing a build before publishing

- Build only: `NO_UPLOAD=1 scripts/release-linux.sh`. The bundle lands in `src-tauri/target/flatpak/`.
- To keep the PC usable meanwhile: `NO_UPLOAD=1 nice -n 10 taskset -c 0-5 scripts/release-linux.sh`. Cargo and flatpak-builder both stay on those cores.
- Test it next to an installed copy:

  ```bash
  export FLATPAK_USER_DIR=$(mktemp -d)
  flatpak install --user --noninteractive -y --bundle src-tauri/target/flatpak/DealDrop_<ver>_x86_64.flatpak
  DEALDROP_BIN=tools/e2e/flatpak.sh tools/e2e/run.sh tools/e2e/flatpak.mjs
  ```

  This also works on a locked desktop. It doesn't try a real update: that needs `flatpak-spawn --host`, which the test's private session doesn't have.
- The signed repo: `TMPDIR=<folder with enough space> tools/e2e/flatpak-repo.sh`, after a build. It uses throwaway keys unless `E2E_GPG_HOME` names a key folder.

## Flatpak repo

`https://susieethelinuxuser.github.io/dealdrop/` holds `repo/`, `dealdrop.flatpakrepo` and `com.dealdrop.desktop.flatpakref`. GitHub Pages serves it from the root of the `gh-pages` branch. The signing key and its rules are in [AGENTS.md](../AGENTS.md).

- `publish-flatpak-repo.sh` starts from what is live, adds the new build, keeps the last three and force-pushes one single commit. That way old files don't pile up in everyone's clone. No workflow and no CI secret is involved.
- The public key is `flatpak/dealdrop-repo.gpg`. The script puts it in both descriptor files and signs with the matching secret key.
- **`RuntimeRepo` only works in the `.flatpakref`.** Flatpak ignores it in a `.flatpakrepo`, so people without Flathub must install through the `.flatpakref`.
- Moving an existing install to the repo takes `flatpak remote-add` and `flatpak install --reinstall dealdrop …` (see the README). `--reinstall` with the `.flatpakref` address fails with "already installed".

## In-app updates

- The app checks at start and every 6 hours. It asks for `releases/latest` on github.com and reads the version from the redirect. **Never use the GitHub API for this:** 60 requests per hour per IP address are quickly gone on a shared one.
- **Only a Flatpak installed from a bundle updates itself** (`install_update`), and only from this repo's `releases/download/v<ver>/`. The UI never passes an address; the backend looks the release up again. Other builds open the release page.
- The checksum is fetched first. If it is missing, malformed or different, nothing is installed and the user sees the error. `update_client()` only follows redirects to `UPDATE_HOSTS`, GitHub's own download hosts.
- **Installs from the repo get no Update button.** The bundle isn't signed, so the signed repo would refuse it. `check_update` asks the host where this copy came from (`update::from_repo`). If the answer is `dealdrop`, `via_repo` is set, the button is hidden (`offeredUpdate`), About points to `flatpak update`, and `install_update` refuses.
- **No answer from the host within 5 seconds counts as a bundle install.** A bundle user must never silently lose updates. A repo user only sees an error until the next check.
- A system-wide install goes through `pkexec flatpak install`. With `-y` Flatpak doesn't ask for the password itself, and without `-y` it answers its own question with "no" when there is no terminal.
- After installing, a helper on the host waits up to 60 seconds for this copy to quit and then starts the new one. The old copy holds the single-instance name, so it has to go first.
