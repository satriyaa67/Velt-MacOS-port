# Velt on macOS (Native Rust Port)

Velt's shared Rust frontend, layout, themes (`VeltPaper`, `Fluent`, `Neutral`), Velt+ pages,
animations, hit-testing, text input, and settings models are built natively on macOS in Rust.
No Electron, WebView, or UI rewrite is involved: the Direct2D / DirectWrite surface used by
`painter.rs` is backed by local Rust compatibility crates on top of **CoreGraphics, CoreText,
ImageIO, QuartzCore, and AppKit**.

## Building

Requirements: macOS on Apple Silicon or Intel, Rust stable (edition 2024), and Xcode Command Line Tools.

```bash
# Velt+ (all three themes, live theme switcher, and Plus features)
cargo build --release -p velt-app --features plus

# Standard Velt Paper edition
cargo build --release -p velt-app

# Fluent-only or Neutral-only single-theme builds
cargo build --release -p velt-app --no-default-features --features theme-fluent
cargo build --release -p velt-app --no-default-features --features theme-neutral
```

Or build and package a `Velt.app` bundle directly (generates `Velt.icns` from `assets/velt-icon.svg`,
renders `Info.plist`, and ad-hoc code-signs the bundle):

```bash
./scripts/build-macos.sh --edition plus --open
./scripts/build-macos.sh --edition standard --dmg
```

## Running Tests

Upstream CI runs tests single-threaded because language and theme settings are process-global:

```bash
cargo test --workspace -- --test-threads=1
cargo test -p velt-core --features plus --lib -- --test-threads=1
cargo test -p velt-app --features plus --bin velt -- --test-threads=1
```

## Native macOS Backend Mapping

| Area | Windows original | Native macOS implementation |
| :--- | :--- | :--- |
| CPU / cores | Win32 PDH / system counters | Mach `host_processor_info` per-core tick deltas |
| Memory | GlobalMemoryStatusEx / NT lists | `host_statistics64` Activity Monitor formula, `vm.swapusage`, `malloc_zone_pressure_relief` and `purge` |
| Processes / threads | `CreateToolhelp32Snapshot`, NT | `libproc` (`proc_listpids`, `proc_pidinfo`, `proc_pid_rusage`), Mach thread times, signals, priority, `KERN_PROCARGS2` command lines |
| File locks / ports | Restart Manager / IP Helper | `libproc` open vnode FDs and socket FDs via `proc_pidfdinfo` |
| Network interfaces & rates | GetAdaptersAddresses / ETW | `getifaddrs`, SystemConfiguration localized interface names, PTY-attached `nettop -L 0 -P -s 1 -J bytes_in,bytes_out` CSV logging pipe per-process byte rates |
| GPU | DXGI / NVML / engines | IOKit `IOAccelerator` `PerformanceStatistics` + Metal `MTLDevice` properties |
| Temperature / power | NVML / ADL2 / PawnIO | IOKit HID Apple Silicon temperature sensors (`tdie` die readings); GPU package watts from `powermetrics` in root service mode (unavailable watts stay `None`, never fabricated) |
| Disks / SMART | IOCTL_DISK / storage queries | IOKit `IOBlockStorageDriver` statistics, `diskutil -plist`, `diskN` SMART health |
| Services | Service Control Manager | `launchd` plist scanning and `launchctl` (`print`, `bootstrap`, `bootout`, `kickstart`), Trash-based removal |
| Startup / elevated autostart | Registry Run / Task Scheduler | User `LaunchAgent` (`com.velt.taskmanager`) and system `LaunchDaemon` |
| Task Manager replacement (`Ctrl+Shift+Esc` / IFEO) | IFEO registry debugger | Global `Ctrl+Shift+Esc` hotkey via Carbon `RegisterEventHotKey` launching Velt / opening Activity Monitor fallback |
| Code signature trust | WinVerifyTrust / Authenticode | Security.framework `SecStaticCode` validity and signing info, CommonCrypto `CC_SHA256` |
| App icons | Shell32 / GDI bitmap extraction | `NSWorkspace iconForFile:` (`.app` bundle aware) into 64×64 straight RGBA |
| Window operations | Win32 `SetWindowPos` / DWM | Accessibility (`AXUIElement`) and `CGWindow` helpers |
| Global hotkeys | Win32 `RegisterHotKey` | Carbon `RegisterEventHotKey` (no Accessibility permission required) |
| UI rendering & text | Direct2D / DirectWrite (Segoe UI, Cascadia Mono) | CoreGraphics shapes/gradients/clips/layers and CoreText `CTLine` / `CTFramesetter` glyphs; Segoe UI maps to system SF Pro and Cascadia Mono to SF Mono (font sizes, weights, alignment, wrapping, and trimming come directly from `painter.rs`) |
| Windows shell & tray | Win32 HWND / message loop / NotifyIcon | AppKit borderless `NSWindow`, custom `NSView` painting into `CALayer.contents`, `NSStatusItem` status bar telemetry icon, modal popup panels |
| Velt+ secret protection (DPAPI) | `CryptProtectData` (user DPAPI) | AES-256-CBC + HMAC-SHA256 (CommonCrypto) with a per-user `0600` key file in `~/Library/Application Support/Velt` (`0700` directory) |
| Velt+ IPC | Named Pipes with SDDL ACLs | Unix domain sockets (`/var/run/velt-plus-admin.sock` `0660 root:admin` and `/var/run/velt-plus-readonly.sock` `0666` policy-filtered + address-sanitized), byte-identical binary protocol |
| Velt+ privileged service (`VeltService`) | Windows Service (`SCM`) | `launchd` `LaunchDaemon` `com.velt.service` (`--service`), foreground `--service-console`, same CLI flags (`--service-install`, `--service-uninstall`, `--service-status`) |
| Velt+ kernel audit | NT pool tags / big pools / loaded `.sys` | XNU kernel zones via `zprint` (live used bytes and deltas) and loaded kernel extensions via `kmutil showloaded` with `SecStaticCode` signature checks |
| Velt+ process diagnostics (`etw_diag`) | Windows ETW kernel logger | Native process lifecycle deltas and per-PID context-switch / page-fault / syscall / CPU sample activity with the same windowed snapshots and heartbeat watchdog |

## OS-Specific Differences (Honest Behavior)

Some Windows NT internals do not exist on macOS. Rather than fabricating numbers or returning fake success, Velt's macOS backend reports honest states:

- **Windows-specific kernel concepts**: DPC/ISR driver routine latencies, registry operation counters, PPL `WinTcb` tokens (`ProtectionType` for non-Apple processes is `None`; Apple `CS_PLATFORM_BINARY` binaries report code-signing/SIP protection), kernel `BigPool` virtual addresses, and remote handle force-close (`close_remote_handle`) or remote privilege toggling are not supported by macOS public APIs and return honest `AccessDenied` / not-supported or zero-address states. Windows token `registry_ops` and `net_bytes` counters without matching native data are `0`.
- **PawnIO and ADL2 / IGCL**: these are Windows-only driver/vendor DLLs; the PawnIO card reports "Not installed" and `vendor_gpus` stays empty so Apple Silicon GPUs are never mislabeled as AMD/Intel vendor API readings. GPU temperature and summary telemetry come from native `GpuAdapterSample` sensors instead.
- **Fonts**: Segoe UI is not part of macOS by default, so system font SF Pro is used unless Segoe UI is installed; SF Mono substitutes Cascadia Mono.
- **Permissions**:
  - Cross-application window positioning/topmost and window spy features use macOS Accessibility (`AXUIElement`) and require granting Accessibility permission in System Settings → Privacy & Security → Accessibility.
  - Window title / other-app window metadata enumeration can require Screen Recording permission on newer macOS versions.
  - Idle-time detection, global hotkeys, process enumeration, memory/disk/network telemetry, and `zprint`/`kmutil` queries work without special permissions.
  - Installing the Velt+ `LaunchDaemon`, `purge` cache cleaning, and root `powermetrics` power watt readings require administrator credentials via the native macOS authorization dialog.
