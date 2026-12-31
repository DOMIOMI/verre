# Desktop app (`apps/native`)

A native Rust application named Verre (`io.github.eveningstudy.verre`), drawn
with GPUI. It owns the window, the tray icon and single-instance behaviour, and
runs the Verre core in the same process. It has no WebView: browsers and remote
devices use the web UI that the core serves, and the native window follows the
same design. Releases up to 0.8.x shipped a Tauri shell (`apps/desktop`), whose
icons and Windows uninstaller hooks the packaging scripts still use.

## Data folder

Verre keeps what it writes in `~/.verre` (`%USERPROFILE%\.verre` on Windows).
The agents keep their own sessions in their own folders (`~/.claude`,
`~/.codex`, ...), which Verre never moves.

**Settings → Storage** lists the folders Verre uses and the space each takes.
Most of it usually goes to two of them, and both can be moved there:

- **Quick chats**: new quick chats are created in the folder you choose. Quick
  chats started earlier stay in their folder and can still be continued,
  because each agent continues a session in the folder it started in. Their
  folder is listed as **Earlier quick chats**.
- **Voice models**: the installed models move to the folder you choose.

Choose an empty or new folder. The reset button next to **Change…** returns to
the default folder inside `~/.verre`.

### Move the whole data folder (Windows)

The rest of the folder holds settings, the search index and logs. To move it
too, point the `VERRE_HOME` environment variable at another folder:

1. Quit Verre from its tray icon. Closing the window can leave it running in the tray.
2. Move the `.verre` folder from your user folder to a folder that only Verre
   uses, for example `D:\VerreData`. Skip this to start with empty settings and
   history. A folder inside the install location, such as
   `D:\Software\Verre\userdata`, also works: updates and the uninstaller only
   remove the files they installed.
3. Set the user environment variable `VERRE_HOME` to the full path of that
   folder: run `setx VERRE_HOME "D:\VerreData"`, or use **Edit environment
   variables for your account** in Windows search (type the path without quotes).
4. Start Verre and check **Verre data** in **Settings → Storage**.

The installed app keeps updating itself, showing notifications and starting at
sign-in, and `verre serve` uses the same folder.

Quick chats kept in the data folder can only be continued from their original
folder after such a move. To keep continuing them, leave a link at the old
place instead of setting `VERRE_HOME` in step 3:

```bat
mklink /J "%USERPROFILE%\.verre" "D:\VerreData"
```

### macOS and Linux

`VERRE_HOME` applies to `verre serve` and to the app when it is started from a
shell, but apps opened from the Dock, Finder or a desktop launcher do not see
shell variables. Move the folder and leave a symbolic link instead:

```sh
mv ~/.verre /Volumes/Data/Verre && ln -s /Volumes/Data/Verre ~/.verre
```

### Removing the data

On Windows, ticking **Delete the application data** in the uninstaller also
removes the data folder: the `VERRE_HOME` folder and `%USERPROFILE%\.verre`. A
folder is removed only when everything in it is something Verre creates;
otherwise the uninstaller leaves it and names it in a message. The default
quick chat folder (`scratch`) holds work the agents made for you, so it is
removed only when it is empty; otherwise the uninstaller keeps it and names it
in a message. Links inside removed folders are removed without touching what
they point to. Updates never remove data. Folders chosen in
**Settings → Storage** are left in place; delete them yourself. On macOS and
Linux, delete the data folder yourself after removing the app.

## Run in development

Build the web UI once (`pnpm --dir apps/web build`), then run
`cargo run -p verre-native` from the workspace root. Give a development build its
own `VERRE_HOME` while the installed app is running.

Turn on **Keep running when the window closes** under **Settings → General →
Running in the background**. The setting takes effect immediately and is saved as
`closeToTray` in the Verre data directory's `config.json`. **Start at sign-in**
next to it registers a login entry for the current user that launches the binary
with `--autostart` (Windows `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`,
macOS `~/Library/LaunchAgents/Verre.plist`, Linux `~/.config/autostart/Verre.desktop`;
the entry is named `Verre`, which the Windows uninstaller also removes). Such a
launch creates the window hidden, so Verre waits in the tray. The switch reads the
system's entry each time, so removing it in Task Manager or System Settings shows
up as off. The tray's **Open Verre** action restores the window, and **Quit** stops
the core and exits the application. On macOS, opening Verre again from the Dock
also restores its window while the core continues running.

The main window opens where it was last, at the same size and maximized if it was.
When no connected screen can show it any more, it is centered on the main one. The
place is kept in `state.json` (see `apps/native/src/placement.rs`).

Useful knobs while developing:

- A second launch of the binary focuses the existing window (single instance).
- `--new-instance`, `VERRE_MULTI_INSTANCE=1`, or a different executable name
  allows a separate window. Use a different `VERRE_HOME` for each.

## Build

```sh
pnpm --dir apps/web install --frozen-lockfile
pnpm --dir apps/web build
cargo build --profile native -p verre-native
```

The `native` profile is `release` with unwinding panics. The scripts in
`apps/native/packaging/` make the installers; see
[native/packaging.md](native/packaging.md).

### Windows

- MSVC toolchain (`rustup target add x86_64-pc-windows-msvc`), and NSIS for the
  installer.
- `./apps/native/packaging/windows/package.ps1` builds the app and the installer
  into `target/native/package/`.

### macOS

- `xcode-select --install` for the toolchain. The app needs macOS 10.15.7 or newer.
- `bash apps/native/packaging/macos/package.sh target/native/verre-native <out>`
  writes `Verre.app`, the updater archive and the DMG.

### Linux

Debian/Ubuntu packages needed before building:

```sh
sudo apt update
sudo apt install -y \
  build-essential curl file pkg-config libssl-dev libasound2-dev libfontconfig-dev \
  libfreetype-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev \
  libxcb1-dev libvulkan-dev libzstd-dev patchelf desktop-file-utils
```

The app draws with Vulkan, so running it needs a working Vulkan driver. With
[linuxdeploy](https://github.com/linuxdeploy/linuxdeploy) downloaded,
`LINUXDEPLOY=/path/to/linuxdeploy bash apps/native/packaging/linux/package.sh
target/native/verre-native <out>` writes the AppImage and the `.deb`. The release
workflow builds on Ubuntu 24.04 and starts the AppImage under Xvfb with a software
Vulkan driver before uploading it.

## GitHub release

After pushing a version tag, start the release workflow from `main` with
`gh workflow run release.yml --ref main -f tag=<tag>`. It checks out that tag
for verification and packaging. The platform jobs reuse dependency caches
across releases. The workflow attaches the installers only after verification
and every package job pass, then leaves the release as a draft for publication.
Before publishing, fill in the draft's **What's changed** section: Settings →
About shows it, without the download table, when the update is offered.

### macOS signature

macOS remembers a permission, such as access to **Documents** or the
microphone, for the signature it was given to. An ad hoc signature is different
in every build, so each update asks again. A signature from one fixed
certificate keeps the permissions, even if the certificate is self-signed.

The workflow uses the first of these it finds in the repository secrets:

1. `APPLE_CERTIFICATE` and `APPLE_SIGNING_IDENTITY`: a Developer ID, which can
   also be notarized so that Gatekeeper opens a downloaded copy.
2. `MACOS_SELF_SIGNED_CERTIFICATE` (a base64-encoded `.p12`) and
   `MACOS_SELF_SIGNED_CERTIFICATE_PASSWORD`: Gatekeeper still blocks the first
   start of a downloaded copy.
3. Neither: an ad hoc signature, with a warning in the workflow run.

Changing from one to another, or replacing the self-signed certificate, makes
macOS ask everyone once more, so make it long-lived and keep a backup:

```sh
openssl req -x509 -newkey rsa:2048 -sha256 -days 10950 -keyout key.pem -out cert.pem \
  -subj "/CN=Verre self-signed" -addext "basicConstraints=critical,CA:false" \
  -addext "keyUsage=critical,digitalSignature" -addext "extendedKeyUsage=critical,codeSigning"
openssl pkcs12 -export -inkey key.pem -in cert.pem -out verre.p12 \
  -keypbe PBE-SHA1-3DES -certpbe PBE-SHA1-3DES -macalg sha1
```

## Icons

Two SVG sources preserve platform-native proportions:

- `apps/desktop/icon.svg` keeps the 80 px macOS Dock padding (`icon.png` + `src-tauri/icons/icon.icns`).
- `apps/desktop/icon-square.svg` is full-bleed square for Windows and Linux (`src-tauri/icons/icon.ico`, `icon.png`, `32x32.png`, `64x64.png`, `128x128.png`, `128x128@2x.png`, and Windows `Square*Logo.png` / `StoreLogo.png`).

Regenerate macOS `icon.icns` from `icon.svg` and Windows/Linux PNGs + `icon.ico` from `icon-square.svg` so neither overwrites the other:

```sh
pnpm dlx @resvg/resvg-js-cli --fit-width 1024 icon.svg icon.png
pnpm dlx @tauri-apps/cli icon icon.png -o /tmp/verre-macos-icons
cp /tmp/verre-macos-icons/icon.icns src-tauri/icons/icon.icns

pnpm dlx @resvg/resvg-js-cli --fit-width 1024 icon-square.svg /tmp/verre-icon-square.png
pnpm dlx @tauri-apps/cli icon /tmp/verre-icon-square.png -o /tmp/verre-square-icons
cp /tmp/verre-square-icons/*.png /tmp/verre-square-icons/icon.ico src-tauri/icons/
```
