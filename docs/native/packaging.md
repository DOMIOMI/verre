# Packaging the native app and upgrading from the WebView shell

Installed copies of the WebView shell perform the upgrade, so the native app keeps their contract:
the six `latest.json` keys signed with the same minisign key, the same names on disk, and an
installer that accepts the old updater's arguments.

## Build

- `[profile.native]` is `release` with `panic = "unwind"`. A panic in RaTeX or merman becomes the
  renderer's error instead of ending the app. Elsewhere, a panic now ends only its thread or task
  instead of the process.
- `opt-level = "s"`, chosen by size. Windows x64, October 2026 (`native` branch):

  | opt-level | exe | installer |
  |---|---|---|
  | `s` | 75.2 MB | 19.9 MB |
  | `3` | 107.6 MB | 27.4 MB |

  The 0.8.9 WebView shell's exe is 17.8 MB (it uses the system WebView). Speed, memory and the two
  `opt-level` settings at run time are compared in [performance.md](performance.md).
- Packaged builds rename `verre-native` to `verre-desktop`. Any other name is a side-by-side copy
  (`apps/native/src/instance.rs`).
- `VERRE_UPDATER_PUBKEY` is compiled in, as in the Tauri build. Without it the app only links to
  the release page.

## Packages

| System | Script | Output |
|---|---|---|
| Windows | `apps/native/packaging/windows/package.ps1` (builds too) | NSIS installer |
| macOS | `apps/native/packaging/macos/package.sh` | `Verre.app`, updater `.app.tar.gz`, DMG |
| Linux | `apps/native/packaging/linux/package.sh` | AppImage, `.deb` |

The Windows installer reuses the folder in `HKCU\Software\github\Verre`, the uninstall key,
publisher, AUMID, shortcuts and `Run` value. It closes only processes running from the install
folder. Its uninstaller includes the shell's `windows/hooks.nsh`, so data removal follows the same
rules; the `home.rs` test still reads that file. The WebView2 step is gone.

## Testing an installer

Never run a `Verre` installer on a machine with an installed Verre. Build a test identity:

```powershell
$env:VERRE_UPDATER_PUBKEY = (Get-Content test.key.pub -Raw).Trim()   # tauri signer generate
$env:VERRE_UPDATER_ENDPOINT = "http://127.0.0.1:47813/latest.json"   # test builds only
./apps/native/packaging/windows/package.ps1 -Identity VerreNativeTest -TestDeleteData -OutDir <dir>
./apps/native/packaging/windows/package.ps1 -Identity VerreNativeTest -Version 99.0.0 -SkipBuild -TestDeleteData -OutDir <dir>
```

The identity changes the product name, identifier, registry keys, program name,
single-instance names and login entry. A test build exits unless `VERRE_HOME` is set. Run the
installer and the app with the isolated environment of [porting-notes.md](porting-notes.md).
Before an uninstall that removes data, check that `HKCU\Environment` has no `VERRE_HOME`.

## Going back to 0.8.9

Run the 0.8.9 installer by hand (updaters never offer an older version). It installs over the
native app and keeps the data.

- `config.json`, `state.json` and the protocol types are unchanged since 0.8.9
  (`crates/verre-proto`, `crates/verre-core/src/home.rs`), and the index stays at schema 6.
- Checked: `verre serve` 0.8.9 opened a home written by the native app and answered
  `settings.get`, `prefs.get` and `projects.list`. Recheck before releasing: a new enum value in
  `config.json` or `state.json` stops the old app from starting.

## Not verified

- macOS and Linux: the packaging scripts, the workflow steps and replacing the app in place have
  never run there. The Unix updater code is only type-checked.
- macOS needs 10.15.7 or newer; the WebView shell allowed 10.13. Unlike Tauri's updater, there is
  no administrator prompt when the app's folder is not writable.
- Authenticode, Developer ID, notarization and the real updater key.
- An upgrade from a released 0.8.9 app. The Windows test used an installer generated from Tauri's
  template and passed the old updater's arguments by hand.
- The Linux AppImage release step runs a headless `xvfb-run` + Mesa software Vulkan startup smoke
  check; real desktop tray, portal and self-update replacement remain to be tested on a Linux desktop.

## Beta releases

Use a tag such as v1.0.0-beta.1 on the native revision and run the release workflow from that tag. Verify the draft is marked as a pre-release, check all six signatures, and leave the latest stable release unchanged. The default updater reads the stable feed. Users can opt in under Settings → About, independently of automatic installation. Turning off beta updates does not downgrade an existing installation.

The macOS bundle uses the numeric part of the version. The About page and the updater compare the complete version. Debian package versions use a tilde before beta so the final version sorts later.
