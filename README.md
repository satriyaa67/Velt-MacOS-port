<div align="center">

<img src="assets/velt-icon.svg" alt="Velt icon" width="104" height="104">

# Velt MacOS Port

**The original Velt task manager, running natively on macOS — written in Rust, with the exact same Rust-painted UI, themes and Velt+ features.**

**English** | [Türkçe](README.tr.md) | [简体中文](README.zh-CN.md)

[![Platform](https://img.shields.io/badge/macOS-13%2B%20(Apple%20Silicon%20%26%20Intel)-000000?style=flat-square&logo=apple)](https://github.com/satriyaa67/Velt-MacOS-port/releases/latest)
[![Rust](https://img.shields.io/badge/Rust-2024%20Edition-DEA584?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-Original%20CoreGraphics%20%2B%20CoreText%20Painter-007AFF?style=flat-square)](#how-the-ui-stays-11)
[![License](https://img.shields.io/badge/License-MIT-16A34A?style=flat-square)](LICENSE)
[![Upstream](https://img.shields.io/badge/Original-XingLingQAQ%2FVelt%20v0.4.1-blueviolet?style=flat-square)](https://github.com/XingLingQAQ/Velt)

[**Download for macOS (.dmg)**](https://github.com/satriyaa67/Velt-MacOS-port/releases/latest) · [Screenshots](#screenshots) · [Native Mapping](#native-macos-architecture) · [Build from Source](#build-from-source) · [Credits](#credits--acknowledgements)

<img src="docs/showcase/macos/processes-paper-light.png" alt="Velt MacOS Port — Processes page running with live Mac telemetry" width="100%">

</div>

---

## Overview

**Velt MacOS Port** brings [Velt](https://github.com/XingLingQAQ/Velt) (`v0.4.1`) — originally a pure-Rust, Direct2D-painted Windows task manager — to **macOS as a native Rust application**.

This is **not** an Electron wrapper, **not** a WebView rewrite, and **not** a UI redesign. The original Velt frontend (`crates/velt-ui`) — every page, card, table, three themes, animation curve, hit-test region, keyboard handler and icon — compiles unchanged. Only the Windows platform layer underneath was reimplemented with native macOS technologies.

| Layer | How it runs on macOS |
| :--- | :--- |
| **Language** | 100% Rust (edition 2024), same Cargo workspace |
| **UI rendering** | Original `painter.rs` drawing commands executed through **CoreGraphics**, **CoreText**, **ImageIO** and presented to an AppKit `CALayer` |
| **Window & shell** | Native **AppKit** borderless `NSWindow`, custom `NSView`, `NSStatusItem` tray icon with live metrics, native popups, dialogs, open/save panels |
| **System telemetry** | **Mach** (`host_processor_info`, `host_statistics64`), **libproc** (`proc_pidinfo`, `proc_pid_rusage`, `proc_pidlistfds`), **IOKit** (`IOAccelerator`, storage statistics), **IOHID** Apple Silicon temperature sensors, Metal `MTLDevice`, SystemConfiguration & `nettop` CSV stream |
| **Services & startup** | **launchd** (`LaunchDaemon` / `LaunchAgent` + `launchctl`) |
| **Code signing trust** | **Security.framework** `SecStaticCode` (replaces Authenticode badges) |

No WebView, no .NET, no Python runtime — just a native macOS binary (`Velt.app`).

---

## Download & Install

Ready-to-run Apple Silicon builds are published on the **[Releases page](https://github.com/satriyaa67/Velt-MacOS-port/releases/latest)**:

| Edition | What's inside | Direct Download |
| :--- | :--- | :--- |
| **Velt+ (Recommended)** | All three themes (**Velt Paper**, **Fluent**, **Neutral**) + live theme switcher + all **Velt+** capabilities (Kernel audit, rules, webhooks, privileged service) | **[Velt-0.4.1-plus-macos.dmg](https://github.com/satriyaa67/Velt-MacOS-port/releases/download/v0.4.1-macos.1/Velt-0.4.1-plus-macos.dmg)** |
| **Standard (Velt Paper)** | Minimal white/dark + Cobalt Blue Velt Paper theme, smallest binary | **[Velt-0.4.1-standard-macos.dmg](https://github.com/satriyaa67/Velt-MacOS-port/releases/download/v0.4.1-macos.1/Velt-0.4.1-standard-macos.dmg)** |

> **Architecture note**: Prebuilt `.dmg` files are compiled for **Apple Silicon (arm64)**. On Intel Macs, build from source with `./scripts/build-macos.sh` (one command).

### Install steps

1. Download and open the `.dmg` file.
2. Drag **`Velt.app`** into the **`Applications`** folder shortcut inside the disk image.
3. Launch **Velt** from Launchpad, Spotlight or Applications (`open /Applications/Velt.app`).

> **Gatekeeper / local signature note**: Release bundles are **ad-hoc code-signed** for local macOS execution (no paid Apple Developer certificate is bundled). If macOS Gatekeeper shows a warning on first launch, **right-click `Velt.app` → Open** once, or run:
> ```bash
> xattr -cr /Applications/Velt.app
> ```

### Optional macOS permissions (requested by macOS only when needed)

| Permission / Privilege | Why Velt uses it | Required? |
| :--- | :--- | :--- |
| **None** | Process list, CPU/RAM/GPU/disk/network telemetry, temperatures, ports, services, startup items, tray icon, floating pill, global hotkeys (`Carbon RegisterEventHotKey`) | **Core monitoring works out of the box** |
| **Accessibility** (`System Settings → Privacy & Security → Accessibility`) | Inspecting/activating/moving windows of other apps (Window Spy, cross-app window controls) | Only for cross-app window control |
| **Screen Recording** | Reading some other apps' window titles via Quartz window info | Optional, for window titles |
| **Administrator / Root** | Installing the Velt+ privileged helper (`launchd` LaunchDaemon `com.velt.service`), full cache purge (`/usr/sbin/purge`), GPU Watt power readings (`powermetrics`) | Only for privileged Velt+ features |

---

## What Works on macOS

- **Processes**: Real live process list (`libproc` + Mach) with native `.app` icons (`NSWorkspace`), app/background/system grouping, CPU, memory footprint (`ri_phys_footprint`), disk I/O, per-process network speed (`nettop -L 0` CSV stream), command lines & environment (`KERN_PROCARGS2`), working directory, parent tree, threads (real nanosecond CPU times, suspend/resume), priority (`setpriority`/`renice`), code-signing trust badges and uptime (PID-reuse safe).
- **Performance**: Overall & per-core CPU load curves, Activity Monitor-style memory pressure/composition, per-disk I/O throughput (`IOBlockStorageDriver`), per-interface network throughput (`getifaddrs` + SystemConfiguration localized adapter names), Metal/IOKit GPU utilization (`Device Utilization %`, `Renderer Utilization %`, in-use memory), Apple Silicon GPU temperature and NPU/GPU engine overview, plus 30-day heatmaps & process watch rules.
- **Startup Apps & Services**: Native **LaunchAgents / LaunchDaemons** startup management (enable, disable, delete to Trash, add new startup item) and **launchd services** page (list, start, stop, restart, enable/disable via `launchctl`).
- **Memory Cleaner**: Real macOS memory statistics and cleanup targets (`malloc_zone_pressure_relief`, `sync`, privileged `/usr/sbin/purge`) with the original scan animation and clean logs.
- **Hunters (File Locks & Ports)**: Listening TCP/UDP ports via native `libproc` socket descriptors (no `lsof` subprocesses), processes holding open file paths via vnode descriptors, DNS cache flush (`dscacheutil`).
- **Widgets & Tray**: Floating desktop telemetry pill (click-through, opacity, drag/snap, styles), macOS menu-bar status item with live rendered CPU/memory icon & readouts, native popup menus.
- **Hotkeys & Task Manager Shortcut**: Global hotkeys via **Carbon `RegisterEventHotKey`** (no Accessibility permission needed), `Ctrl+Shift+Esc` task-manager shortcut hook, `Ctrl`/`Cmd` keyboard shortcuts and native IME text input (`NSTextInputClient`).
- **Velt+**:
  - Live switching between all 3 themes with curtain animation.
  - **Kernel page**: loaded kernel extensions via `kmutil` with optional `SecStaticCode` verification, real **XNU kernel zone memory** statistics via `zprint` and allocation deltas, and windowed process/kernel activity diagnostics with watchdog.
  - **Protection & privilege inspection**: macOS code-signing/SIP status (`csops` `CS_PLATFORM_BINARY` / `CS_RESTRICT`), real code-signing entitlements per process, open file descriptors.
  - **Alerts & Webhooks**: Away-mode idle detection (`CGEventSource`), process-exit / CPU / memory / temperature rules, 8 webhook presets delivered via native `NSURLSession`, AES-256-CBC + HMAC-SHA256 secret protection, post-alert power actions (lock, sleep, shutdown).
  - **Privileged Service**: `VeltService` built into the same binary, installed as `launchd` daemon `com.velt.service`, serving RPC over **Unix domain sockets** (`/var/run/velt-plus-admin.sock` and policy-filtered read-only `/var/run/velt-plus-readonly.sock`) with the exact same wire protocol.

---

## Screenshots

All screenshots below are rendered by the **actual Velt frontend** on macOS — from a live running window or fed by real `SystemCollector` telemetry captured on Apple Silicon (`Apple A18 Pro`).

### Three original themes on macOS

| Velt Paper (Light) | Fluent | Neutral |
| :---: | :---: | :---: |
| <img src="docs/showcase/macos/processes-paper-light.png" alt="Velt Paper theme on macOS" width="360"> | <img src="docs/showcase/macos/processes-fluent-light.png" alt="Fluent theme on macOS" width="360"> | <img src="docs/showcase/macos/processes-neutral-light.png" alt="Neutral theme on macOS" width="360"> |
| **Velt Paper** — minimal light/dark + Cobalt | **Fluent** — left navigation, layered surfaces | **Neutral** — greyscale flat cards |

### Apple Silicon Performance, Memory & Dark Mode

| Performance (Apple A18 Pro, live cores) | Dark Mode Processes |
| :---: | :---: |
| <img src="docs/showcase/macos/performance-paper-light.png" alt="Performance page on Apple Silicon" width="480"> | <img src="docs/showcase/macos/processes-paper-dark.png" alt="Dark mode processes" width="480"> |

| Memory Cleaner | Theme Switcher (Velt+) |
| :---: | :---: |
| <img src="docs/showcase/macos/memory-paper-light.png" alt="Memory cleaner on macOS" width="480"> | <img src="docs/showcase/macos/settings-appearance-dark.png" alt="Theme switcher and dark settings on macOS" width="480"> |

### Velt+ Kernel Audit on macOS (real `kmutil` & `zprint` data)

| Drivers (loaded kexts) | Kernel memory (XNU zones & trends) |
| :---: | :---: |
| <img src="docs/showcase/macos/plus-drivers.png" alt="Velt+ loaded kernel extensions on macOS" width="480"> | <img src="docs/showcase/macos/plus-pools.png" alt="Velt+ XNU kernel zone memory on macOS" width="480"> |

### Real macOS window & Mac OS integration labels

| Live macOS `NSWindow` surface with first-run setup wizard | Settings using `Mac OS` integration labels |
| :---: | :---: |
| <img src="docs/showcase/macos/live-window-onboarding.png" alt="Live Velt window on macOS with onboarding" width="480"> | <img src="docs/showcase/macos/settings-system-mac-os.png" alt="Mac OS Integration settings" width="480"> |

---

## Native macOS Architecture

### How the UI stays 1:1

Velt never used WebView — its UI is custom-painted in Rust through a Direct2D/DirectWrite drawing surface (`painter.rs`) plus `taffy` layout.

Instead of rewriting 89,000 lines of UI code into SwiftUI/AppKit views (which would inevitably break pixel parity and animations), this port provides **small local Rust compatibility crates** (`platform/macos/shims/`) that expose the exact `windows` / `windows-core` / `windows-numerics` drawing types used by Velt, and execute them on top of **CoreGraphics + CoreText + ImageIO**:

- Brushes, gradients (linear & radial), rounded geometry paths, SVG arcs, dashed strokes, axis-aligned clips and opacity layers map to `CGContext` / `CGPath` primitives.
- Text layouts (`IDWriteTextFormat` / `IDWriteTextLayout`) map to `CTFramesetter` / `CTLine` with font weights, sizes, alignment, word wrapping and ellipsis trimming preserved.
- Window bitmap surfaces are uploaded as premultiplied BGRA `CGImage` contents on the view's `CALayer` at the native Retina `backingScaleFactor` (physical pixels = points × scale factor).
- macOS dependencies use the crate keys `velt-win-shim` / `velt-win-shim-core` / `velt-win-shim-numerics` aliased back to `windows` via `extern crate ... as windows;` so Cargo never sees two sources for the same dependency name.

Because of this bridge, `painter.rs` and the theme/page code are **byte-for-byte upstream**.

### Platform mapping

| Original Windows implementation | Native macOS replacement |
| :--- | :--- |
| Direct2D / DirectWrite | CoreGraphics, CoreText, ImageIO → `CALayer.contents` |
| Win32 `HWND`, WndProc, message loop, `NotifyIcon` | AppKit `NSWindow`, custom `NSView` (`isFlipped = true`), `NSApplication` run loop, `NSStatusItem` |
| Global hotkeys | Carbon `RegisterEventHotKey` |
| `NtQuerySystemInformation` / Toolhelp / PDH | Mach `host_processor_info`, `host_statistics64`, `sysctl` (`kern.proc.all`), `libproc` |
| Per-process network counters | `nettop -L 0 -P -s 1 -J bytes_in,bytes_out` CSV stream on a PTY (line-buffered) |
| GPU counters (DXGI / PDH / NVML) | IOKit `IOAccelerator` `PerformanceStatistics` + Metal `MTLCreateSystemDefaultDevice` |
| Disk I/O & SMART | IOKit `IOBlockStorageDriver` statistics + `diskutil -plist` + IOKit `SMARTStatus` |
| Registry `Run` key / Startup folder / Task Scheduler | `launchd` `LaunchAgent` (`~/Library/LaunchAgents`) / `LaunchDaemon` |
| SCM (`EnumServicesStatusEx`, etc.) | `launchd` plist scan + `launchctl print` / `bootstrap` / `bootout` / `kickstart` / `print-disabled` |
| Authenticode (`WinVerifyTrust`) | Security.framework `SecStaticCodeCreateWithPath` & `SecStaticCodeCheckValidityWithErrors` |
| DPAPI secret protection | Per-user 256-bit secret in `0600` Application Support key file + CommonCrypto AES-256-CBC & HMAC-SHA256 |
| Named Pipes IPC (`PlusClient` / `PlusPipeServer`) | Unix domain sockets (`UnixListener`/`UnixStream`) with `getpeereid` and file DAC, identical binary protocol |
| Windows Service (`velt` SCM integration) | `launchd` LaunchDaemon `com.velt.service` (`/Library/LaunchDaemons/com.velt.service.plist`) |
| `.exe` installer (custom `velt-setup`) | Native `Velt.app` bundle + `.dmg` disk image (`scripts/build-macos.sh`, `iconutil`, `codesign`, `hdiutil`) |
| Segoe UI / Cascadia Mono fonts | Native SF Pro (`NSFont systemFontOfSize:weight:`) / SF Mono (`monospacedSystemFontOfSize:weight:`) |

### Honest OS boundaries (no fabricated numbers)

macOS/XNU does not have several Windows NT kernel internals. Where no native equivalent exists, Velt's macOS backend reports honest values rather than inventing data:

- **OS labels**: User-facing `"Windows"` labels in the UI and installer are shown as `"Mac OS"` (OS-agnostic strings like `time windows` or `(+n windows)` are untouched). Some technical captions that don't contain the word "Windows" (e.g. `IFEO` or `Task Scheduler` strings in the original label catalog) still carry their upstream wording.
- **DPC/ISR & registry counters**: Windows DPC/ISR latencies and registry operation counters do not exist on XNU and remain `0` / empty.
- **Pool tags**: Mapped to real XNU kernel memory zones (`zprint`), not Windows 4-character pool tags.
- **PPL / TrustedInstaller / PawnIO / ADL2 / IGCL**: Windows-specific protection levels, identities and vendor driver DLLs do not apply. Apple platform binaries (`CS_PLATFORM_BINARY`) show native code-signing protection (`PP·App`); PawnIO card reports not installed; AMD/Intel vendor API lists stay empty so Apple GPUs are never mislabeled (GPU temperature/utilization is fed through native `GpuAdapterSample`).
- **Cross-process handle close & privilege toggling**: XNU and SIP do not allow injecting into another process to close its file descriptors or rewrite its credentials at runtime; these actions return honest `AccessDenied` after verifying PID creation time.
- **In-app updater**: Selects only trusted macOS `.dmg`/`.zip` release assets (never `.exe` files) with SHA-256 verification and `ditto`/`hdiutil` staging.

---

## Build from Source

### Requirements

- macOS 13 or newer (tested on macOS 27, Apple Silicon `arm64`)
- Rust stable toolchain (edition 2024)
- Xcode Command Line Tools (`xcode-select --install`) — full Xcode IDE is **not** required

### One-command build & `.app` / `.dmg` packaging

Clone **this** repository and run the packaging script. It compiles the release binary, renders `Velt.icns` from the original `assets/velt-icon.svg`, writes `Info.plist`, ad-hoc code-signs `Velt.app` and optionally produces a `.dmg`:

```bash
git clone https://github.com/satriyaa67/Velt-MacOS-port.git
cd Velt-MacOS-port

# Build Velt+ (all themes + Plus) and create DMG -> dist/macos/plus/
./scripts/build-macos.sh --edition plus --dmg

# Build Standard Velt Paper edition and create DMG -> dist/macos/standard/
./scripts/build-macos.sh --edition standard --dmg

# Build and immediately open
./scripts/build-macos.sh --edition plus --open
```

| Flag | Options | Default |
| :--- | :--- | :--- |
| `--edition` | `standard`, `fluent`, `neutral`, `theme-all`, `plus` | `plus` |
| `--profile` | `release`, `debug` | `release` |
| `--out` | Output directory | `dist/macos/<edition>` |
| `--dmg` | Also produce a distributable `.dmg` | off |
| `--open` | Open `Velt.app` after packaging | off |

Plain Cargo builds also work:

```bash
cargo build --release -p velt-app                    # Standard (Velt Paper)
cargo build --release -p velt-app --features plus    # Velt+ (3 themes + Plus)
```

### Running tests

Upstream CI runs tests single-threaded because language and theme settings are process-global:

```bash
cargo test --workspace -- --test-threads=1
cargo test -p velt-core --features plus --lib -- --test-threads=1
cargo test -p velt-app --features plus --bin velt -- --test-threads=1
cargo test -p velt-ui --lib --features plus,theme-all -- --test-threads=1
```

### Repository layout for the port

```text
Velt-MacOS-port/
├── platform/macos/shims/         # Local Rust crates implementing windows, windows-core, windows-numerics on CoreGraphics/CoreText
│   ├── core/                     #   -> velt-win-shim-core    (HRESULT, PCWSTR, BOOL, w! macro)
│   ├── numerics/                 #   -> velt-win-shim-numerics (Vector2, Matrix3x2)
│   └── win/                      #   -> velt-win-shim         (Direct2D, DirectWrite, WindowAndMessaging on CoreGraphics)
├── crates/velt-core/src/macos/   # Native macOS telemetry/services/process/disk/network/trust/plus backends
├── crates/velt-core/src/collector_mac.rs # macOS SystemCollector implementation
├── crates/velt-win32/src/mac/    # Native AppKit shell (window, input, IME, hotkeys, tray, pill, popup menus)
├── crates/velt-ui/               # Original upstream UI (painter.rs and pages unchanged) + macOS render tests
├── packaging/macos/Info.plist.in # App bundle metadata template
├── scripts/build-macos.sh        # Reproducible .app / .icns / DMG build & ad-hoc codesign script
└── docs/macos.md                 # Technical macOS backend notes
```

---

## Credits & Acknowledgements

> **Original project credit — please keep this attribution if you fork or redistribute.**

This project is a **native macOS port** of **Velt**, created and open-sourced by:

- **Original repository**: **[github.com/XingLingQAQ/Velt](https://github.com/XingLingQAQ/Velt)**
- **Original author**: **[XingLingQAQ](https://github.com/XingLingQAQ)** and Velt contributors
- **Upstream version ported**: **`v0.4.1`** (commit [`1c550b92bb4c5b62812413d824adb133a6b4b933`](https://github.com/XingLingQAQ/Velt/tree/1c550b92bb4c5b62812413d824adb133a6b4b933))
- **Original license**: **MIT License** (see [LICENSE](LICENSE), copyright notice preserved verbatim)

### What belongs to the original author

All credit for the Velt concept, visual identity, icon artwork, UI/UX design, three themes (**Velt Paper**, **Fluent**, **Neutral**), layout engine integration, `painter.rs` drawing pipeline, pages, tables, animations, interactions, i18n catalogs, state management and Velt+ alert/rule logic belongs to **XingLingQAQ / Velt contributors**. Original upstream git history is preserved in this repository.

### What this port adds

The macOS platform layer: CoreGraphics/CoreText rendering bridge and compatibility shims, AppKit window/input/tray/hotkey shell, native Mach/libproc/IOKit/launchd telemetry and control modules, XNU zone and kext audit adapters, Velt+ Unix-socket service host and AppleScript/launchd privilege integration, `Mac OS` user-facing labels, `.app` bundle and `.dmg` packaging script, and macOS documentation.

### Ecosystem thanks

Built with the Rust ecosystem (`taffy`, `serde` / `serde_json`, etc.) and Apple system frameworks (`AppKit`, `CoreGraphics`, `CoreText`, `IOKit`, `Security`, `SystemConfiguration`, `Metal`).

---

## License

Distributed under the **MIT License**, the same license as the original [XingLingQAQ/Velt](https://github.com/XingLingQAQ/Velt) project. The original copyright notice (`Copyright (c) 2026 XingLingQAQ / Velt Contributors`) is retained in [LICENSE](LICENSE).
