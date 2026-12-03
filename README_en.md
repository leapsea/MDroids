# MDroids

English | [简体中文](README.md)

A desktop app for managing many Android devices at once, built with Rust + Tauri 2 + Vue 3. One computer can monitor and control dozens to hundreds of phones: live thumbnail wall, screen mirroring with remote control, batch operations, scheduled tasks and file backup.

![Device wall](docs/screenshots/devices.png)

## Features

| Module | What it does |
| --- | --- |
| Device wall | USB / WiFi devices appear automatically (pushed by `track-devices`, no polling); periodic screenshot thumbnails; online / unauthorized / offline states; search by name, serial or note; aliases and notes keyed by hardware serial, so they survive switching between USB and WiFi |
| Groups | Tag-style groups (a device can belong to several), filter by group, assign groups in bulk |
| Batch operations | Run shell commands, launch / stop apps, install APKs, back up, reboot or power off all selected devices |
| Mirroring & control | Separate control window powered by scrcpy-server; H.264 decoded in hardware via WebCodecs; touch, scroll, keys, text input, notification panel, rotation, screen off |
| Per-device actions | Save screenshot, enable wireless debugging (USB → WiFi), reboot / power off, per-device schedules |
| App management | List user / system apps; launch (auto-detects the launcher activity or uses a given one), force-stop, freeze / unfreeze, export APK, uninstall; install an APK to many devices |
| File management | Browse the device file system; upload, download, create folders, delete; back up whole directories to the computer |
| WiFi-accelerated backup | Optionally pushes a small agent (started with `app_process`, random-token auth, exits when idle) so large backups bypass the adb server |
| Scheduled tasks | Cron expressions (second precision) + action (launch / stop app, shell, install APK, reboot, power off) + targets (all / specific devices / groups); run now; run history |
| Discovery | Finds wireless-debugging devices on the LAN via mDNS; one-click connect or pairing-code pairing (Android 11+) |
| Toolchain | Downloads and version-checks a bundled platform-tools, or uses the system adb; downloads scrcpy-server; download URLs can be overridden by a remote config file |
| Misc | Light / dark / system theme; macOS and Windows (including a portable zip) |

## Screenshots

> Devices, apps and tasks shown in the screenshots are demo data.

| Dashboard | App management |
| --- | --- |
| ![Dashboard](docs/screenshots/dashboard.png) | ![App management](docs/screenshots/apps.png) |
| **File management** | **Scheduled tasks** |
| ![File management](docs/screenshots/files.png) | ![Scheduled tasks](docs/screenshots/tasks.png) |

The UI is currently in Chinese.

## Tech stack

| Layer | Choice | Notes |
| --- | --- | --- |
| Desktop shell | Tauri 2 | Custom `thumb://` protocol for thumbnails, Channels for binary video frames |
| Backend | Rust 2021 + tokio | Speaks the adb smart-socket / sync protocols directly; never spawns adb subprocesses |
| Storage | SQLite (bundled rusqlite) | Device notes, groups, scheduled tasks and run history |
| Scheduling / discovery | cron, mdns-sd | Second-precision cron scheduler; wireless-debugging discovery |
| Network / images | reqwest + rustls, image, zip | Toolchain download and unpacking; screenshots scaled to JPEG |
| Frontend | Vue 3 (Composition API) + Pinia + Vue Router + TypeScript | Event-driven, passive state sync |
| Styling | Tailwind CSS v4 | Light / dark palettes |
| Build | Vite 6, vue-tsc | |
| Mirroring | scrcpy-server v5 + WebCodecs | No ffmpeg dependency |
| Backup agent | Java (only `java.*`, converted to dex with d8) | See [AGENT_PERMISSIONS.md](docs/AGENT_PERMISSIONS.md) (Chinese) |

Layering and data flow: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) (Chinese).

## Requirements

| Dependency | Notes |
| --- | --- |
| Rust ≥ 1.77 | Install with `rustup` |
| Node.js ≥ 18 | Frontend build |
| Tauri 2 system deps | macOS: Xcode Command Line Tools; Windows: WebView2 + MSVC |
| (Optional) Android SDK build-tools | `d8` is only needed to build the WiFi backup agent |

Mirroring relies on WebCodecs: supported by macOS 13+ (WKWebView) and Windows 10/11 WebView2.

## Run

```bash
npm install
npm run tauri dev        # development
npm run tauri build      # package
```

On first launch, download the bundled platform-tools from the Dashboard, or switch to the system adb (from PATH / ANDROID_HOME).

## Release (GitHub Actions)

Pushing a version tag makes [release.yml](.github/workflows/release.yml) build the packages and create a **draft release**. Check the packages, then publish it manually on GitHub:

```bash
git tag v0.2.0
git push origin v0.2.0
```

- The version comes from the tag, so `tauri.conf.json` and other files need no changes. Tags with a suffix, such as `v0.2.0-beta.1`, are marked as pre-releases.
- Output: macOS `.dmg` (Apple silicon / Intel), a Windows x64 installer and portable zip, and `SHA256SUMS.txt`. All packages include the WiFi backup agent.
- Failed runs can be re-run from the Actions page; files with the same name in the draft are replaced. Published releases are never overwritten.
- Packages are not signed with a developer certificate: on macOS, allow the first launch in System Settings → Privacy & Security; Windows may show a SmartScreen prompt.

## Cross-compile a portable Windows x64 build (macOS / Linux)

```bash
./scripts/build-windows-zip.sh
```

Output: `release/MDroids_<version>_windows_x64.zip` (unzip and run: `MDroids.exe` + `resources/`).
Requires `llvm`, `cargo-xwin` and the `x86_64-pc-windows-msvc` target; the script prints install commands for anything missing.
Target machines need Windows 10/11 x64 with the WebView2 Runtime. Cross-compiling is experimental in Tauri, so test on Windows before release.

## Build the WiFi backup agent (optional)

```bash
./agent/build.sh          # macOS / Linux
./agent/build.ps1         # Windows PowerShell
```

This produces `src-tauri/resources/mdroids-agent.jar`. Re-run or re-package the app and the "WiFi 加速" (WiFi acceleration) option becomes available in the backup dialog.

## Remote download configuration

Defaults live in `src-tauri/resources/remote-config.json` (embedded at compile time, not shown in Settings).
To override without a new release, place a file with the same name in the app config directory:

- macOS: `~/Library/Application Support/com.mdroids.app/remote-config.json`
- Windows: `%APPDATA%\com.mdroids.app\remote-config.json`

It configures platform-tools download URLs per platform, the version manifest URL, and the scrcpy-server version and URL.
The scrcpy-server version must match the `version` field (it is checked during the protocol handshake).

## Data locations

Under the app data directory (macOS `~/Library/Application Support/com.mdroids.app/`):

- `mdroids.db`: device notes, scheduled tasks and run history (SQLite)
- `platform-tools/`: bundled platform-tools (development builds download into `platform-tools/` at the project root)
- `scrcpy/`: scrcpy-server
