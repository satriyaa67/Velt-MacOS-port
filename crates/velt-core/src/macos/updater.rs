//! macOS updater: official GitHub release metadata, verified DMG/ZIP download, and native
//! `hdiutil` / `ditto` staging with `--takeover-pid` handover. Never executes Windows `.exe` assets.

pub use crate::macos::models::{ReleaseInfo, SemVer, is_newer_version, parse_semver};

use crate::macos::ffi;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

const LATEST_API: &str = "https://api.github.com/repos/satriyaa67/Velt-MacOS-port/releases/latest";
const LATEST_WEB: &str = "https://github.com/satriyaa67/Velt-MacOS-port/releases/latest";

fn curl_text(url: &str, timeout_secs: u64) -> Result<String, String> {
    if !url.starts_with("https://") {
        return Err("Refusing non-HTTPS update URL".to_owned());
    }
    let timeout = timeout_secs.to_string();
    let out = std::process::Command::new("/usr/bin/curl")
        .args([
            "-fsSL",
            "--max-time",
            &timeout,
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            "User-Agent: Velt-macOS-Updater/0.4.1",
            url,
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!(
            "HTTP download failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    String::from_utf8(out.stdout).map_err(|e| e.to_string())
}

fn arch_tokens() -> Vec<&'static str> {
    if cfg!(target_arch = "aarch64") {
        vec!["arm64", "aarch64"]
    } else {
        vec!["x86_64", "x64", "intel"]
    }
}

fn is_macos_asset_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let is_platform = n.contains("macos") || n.contains("darwin") || n.contains("mac-os");
    let is_archive = n.ends_with(".dmg") || n.ends_with(".zip") || n.ends_with(".tar.gz");
    is_platform && is_archive
}

fn score_asset(name: &str) -> i32 {
    let n = name.to_ascii_lowercase();
    let mut score = 0;
    for tok in arch_tokens() {
        if n.contains(tok) {
            score += 20;
        }
    }
    if n.contains("universal") {
        score += 30;
    }
    if n.ends_with(".dmg") {
        score += 5;
    }
    score
}

pub fn check_latest_release(current_version: &str) -> Result<ReleaseInfo, String> {
    let body = match curl_text(LATEST_API, 15) {
        Ok(b) => b,
        Err(primary_err) => {
            // Fallback to HTML redirect tag lookup.
            let effective = std::process::Command::new("/usr/bin/curl")
                .args([
                    "-fsSLI",
                    "-o",
                    "/dev/null",
                    "-w",
                    "%{url_effective}",
                    "--max-time",
                    "15",
                    LATEST_WEB,
                ])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
                .ok_or(primary_err)?;
            let tag = effective.rsplit('/').next().unwrap_or("").to_owned();
            if tag.is_empty() {
                return Err("Could not determine latest release tag".to_owned());
            }
            return Ok(build_release_summary(
                &tag,
                LATEST_WEB,
                "",
                None,
                None,
                None,
                None,
                current_version,
            ));
        }
    };
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    if let Some(msg) = v.get("message").and_then(|m| m.as_str()) {
        return Err(msg.to_owned());
    }
    let tag = v
        .get("tag_name")
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .to_owned();
    if tag.is_empty() {
        return Err("Release JSON has no tag_name".to_owned());
    }
    let html_url = v
        .get("html_url")
        .and_then(|t| t.as_str())
        .unwrap_or(LATEST_WEB)
        .to_owned();
    let summary = v.get("body").and_then(|t| t.as_str()).unwrap_or("");
    let published = v
        .get("published_at")
        .and_then(|t| t.as_str())
        .map(str::to_owned);
    let prerelease = v.get("prerelease").and_then(|t| t.as_bool());
    let assets = v
        .get("assets")
        .and_then(|a| a.as_array())
        .cloned()
        .unwrap_or_default();
    let mut mac_assets: Vec<(i32, &serde_json::Value)> = Vec::new();
    let mut sums_url = None;
    for asset in &assets {
        let name = asset.get("name").and_then(|n| n.as_str()).unwrap_or("");
        if name.eq_ignore_ascii_case("SHA256SUMS.txt") {
            sums_url = asset
                .get("browser_download_url")
                .and_then(|u| u.as_str())
                .map(str::to_owned);
        }
        if is_macos_asset_name(name) {
            mac_assets.push((score_asset(name), asset));
        }
    }
    mac_assets.sort_by(|a, b| b.0.cmp(&a.0));
    let chosen = mac_assets.first().map(|(_, a)| *a);
    let download_url = chosen
        .and_then(|a| a.get("browser_download_url"))
        .and_then(|u| u.as_str())
        .map(str::to_owned);
    let asset_size = chosen.and_then(|a| a.get("size")).and_then(|s| s.as_u64());
    Ok(build_release_summary(
        &tag,
        &html_url,
        summary,
        download_url,
        sums_url,
        asset_size,
        published,
        current_version,
    ))
}

#[allow(clippy::too_many_arguments)]
fn build_release_summary(
    tag: &str,
    html_url: &str,
    summary: &str,
    download_url: Option<String>,
    sha256sums_url: Option<String>,
    asset_size_bytes: Option<u64>,
    published_at: Option<String>,
    current_version: &str,
) -> ReleaseInfo {
    ReleaseInfo {
        tag_name: tag.to_owned(),
        html_url: html_url.to_owned(),
        body_summary: summary.chars().take(600).collect(),
        download_url,
        sha256sums_url,
        asset_size_bytes,
        published_at,
        prerelease: None,
        is_newer: is_newer_version(current_version, tag),
    }
}

fn valid_github_url(url: &str) -> bool {
    if let Some(rest) = url.strip_prefix("https://") {
        let host = rest.split('/').next().unwrap_or("").to_ascii_lowercase();
        return matches!(
            host.as_str(),
            "github.com"
                | "objects.githubusercontent.com"
                | "release-assets.githubusercontent.com"
                | "api.github.com"
        );
    }
    false
}

fn parse_sha256_entry(text: &str, filename: &str) -> Option<String> {
    for line in text.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 2 {
            let fname = cols[1].trim_start_matches('*');
            if fname == filename || fname.ends_with(&format!("/{filename}")) {
                let hash = cols[0].to_ascii_lowercase();
                if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Some(hash);
                }
            }
        }
    }
    None
}

pub fn download_and_apply_update(
    download_url: &str,
    sha256sums_url: Option<&str>,
) -> Result<PathBuf, String> {
    let lower = download_url.to_ascii_lowercase();
    if lower.ends_with(".exe") || lower.ends_with(".msi") {
        return Err("This release has no Mac OS package to install.".to_owned());
    }
    if !is_macos_asset_name(download_url) || !valid_github_url(download_url) {
        return Err("Release does not contain a trusted macOS DMG/ZIP asset".to_owned());
    }
    let dir = crate::app_data_dir()
        .ok_or_else(|| "Cannot locate Application Support directory".to_owned())?
        .join("updates");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let filename = download_url
        .rsplit('/')
        .next()
        .unwrap_or("Velt-macOS-update.zip");
    let target = dir.join(filename);
    let timeout = "300".to_owned();
    let out = std::process::Command::new("/usr/bin/curl")
        .args([
            "-fSL",
            "--max-time",
            &timeout,
            "-o",
            &target.to_string_lossy(),
            download_url,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        let _ = fs::remove_file(&target);
        return Err(format!(
            "Download failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }

    if let Some(sums) = sha256sums_url.filter(|s| valid_github_url(s)) {
        let sums_text = curl_text(sums, 30)?;
        let expected = parse_sha256_entry(&sums_text, filename)
            .ok_or_else(|| "SHA256SUMS does not list the downloaded asset".to_owned())?;
        let actual = ffi::file_sha256(&target).map_err(|e| e.to_string())?;
        if actual != expected {
            let _ = fs::remove_file(&target);
            return Err("Downloaded macOS package SHA-256 checksum mismatch".to_owned());
        }
    }

    // Extract/copy into a clean staging directory, then spawn our native helper to install and relaunch.
    let stage_dir = dir.join(format!("stage-{}", std::process::id()));
    if stage_dir.exists() {
        let _ = fs::remove_dir_all(&stage_dir);
    }
    fs::create_dir_all(&stage_dir).map_err(|e| e.to_string())?;

    let staged_app = if lower.ends_with(".zip") {
        let ok = ffi::run_status(
            "/usr/bin/ditto",
            &[
                "-x",
                "-k",
                &target.to_string_lossy(),
                &stage_dir.to_string_lossy(),
            ],
        );
        if !ok {
            return Err("Failed to extract macOS ZIP archive with ditto".to_owned());
        }
        find_app_in_dir(&stage_dir).ok_or_else(|| "Archive contains no .app bundle".to_owned())?
    } else if lower.ends_with(".dmg") {
        let plist_out = std::process::Command::new("/usr/bin/hdiutil")
            .args([
                "attach",
                "-nobrowse",
                "-readonly",
                "-plist",
                &target.to_string_lossy(),
            ])
            .output()
            .map_err(|e| e.to_string())?;
        if !plist_out.status.success() {
            return Err("hdiutil failed to mount DMG image".to_owned());
        }
        let mount_point = mount_point_from_plist(&plist_out.stdout)
            .ok_or_else(|| "Could not locate mounted DMG volume".to_owned())?;
        let src_app =
            find_app_in_dir(&mount_point).ok_or_else(|| "DMG contains no .app bundle".to_owned());
        let dest_app = match src_app {
            Ok(app) => {
                let dest = stage_dir.join(app.file_name().unwrap_or_default());
                let copied = ffi::run_status(
                    "/usr/bin/ditto",
                    &[&app.to_string_lossy(), &dest.to_string_lossy()],
                );
                if copied { Some(dest) } else { None }
            }
            Err(_) => None,
        };
        let _ = ffi::run_status(
            "/usr/bin/hdiutil",
            &["detach", "-quiet", &mount_point.to_string_lossy()],
        );
        dest_app.ok_or_else(|| "Failed to copy staged .app from DMG".to_owned())?
    } else {
        return Err("Unsupported macOS package format".to_owned());
    };

    // Launch helper mode in a background process: it swaps into /Applications (or sibling path)
    // and relaunches the app with --takeover-pid so the existing single-instance handover runs.
    let current_exe = std::env::current_exe().map_err(|e| e.to_string())?;
    std::process::Command::new(&current_exe)
        .arg("--apply-update")
        .arg(&staged_app)
        .arg(std::process::id().to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Failed to launch update helper: {e}"))?;

    Ok(staged_app)
}

fn find_app_in_dir(dir: &Path) -> Option<PathBuf> {
    if dir.extension().is_some_and(|e| e == "app") && dir.is_dir() {
        return Some(dir.to_path_buf());
    }
    let rd = fs::read_dir(dir).ok()?;
    for entry in rd.flatten() {
        let p = entry.path();
        if p.file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with('.'))
        {
            continue;
        }
        if p.extension().is_some_and(|e| e == "app") && p.is_dir() {
            return Some(p);
        }
        if p.is_dir() {
            if let Some(found) = find_app_in_dir(&p) {
                return Some(found);
            }
        }
    }
    None
}

fn mount_point_from_plist(bytes: &[u8]) -> Option<PathBuf> {
    let v = ffi::plist_data_to_json(bytes)?;
    let entities = v.get("system-entities")?.as_array()?;
    for e in entities {
        if let Some(mp) = e.get("mount-point").and_then(|m| m.as_str()) {
            return Some(PathBuf::from(mp));
        }
    }
    None
}

pub fn signal_update_ready() {
    // --takeover-pid handover is handled by the app's existing instance-takeover channel.
}

pub fn run_update_helper(staged_app: &Path, old_pid: u32) -> Result<(), String> {
    if !staged_app.is_dir() || staged_app.extension().is_none_or(|e| e != "app") {
        return Err(format!(
            "Staged app bundle not found: {}",
            staged_app.display()
        ));
    }
    // Determine destination .app path.
    let current_exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let current_bundle = ffi::app_bundle_for_exe(&current_exe.to_string_lossy())
        .filter(|p| !p.starts_with("/Applications/Velt.app"))
        .unwrap_or_else(|| PathBuf::from("/Applications/Velt.app"));
    let dest = if current_bundle.to_string_lossy().contains(".app") {
        current_bundle
    } else {
        PathBuf::from("/Applications/Velt.app")
    };
    let dest_str = dest.to_string_lossy().into_owned();
    let stage_str = staged_app.to_string_lossy().into_owned();
    let temp_dest = format!("{dest_str}.updating");
    let shq = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));

    // Copy to a sibling staging name first, then atomic-ish directory swap.
    let copy_script = format!(
        "rm -rf {} && ditto {} {} && (rm -rf {} && mv {} {} || true) && mv {} {} && rm -rf {}",
        shq(&temp_dest),
        shq(&stage_str),
        shq(&temp_dest),
        shq(&format!("{dest_str}.old")),
        shq(&dest_str),
        shq(&format!("{dest_str}.old")),
        shq(&temp_dest),
        shq(&dest_str),
        shq(&format!("{dest_str}.old")),
    );
    let needs_admin = unsafe { libc::geteuid() } != 0 && !is_writable_dir(dest.parent());
    let copied = if needs_admin {
        ffi::run_admin_shell(&copy_script)
    } else {
        ffi::run_status("/bin/zsh", &["-c", &copy_script])
    };
    if !copied {
        return Err("Failed to install new Velt.app bundle into Applications".to_owned());
    }

    // Relaunch the updated app and pass takeover pid so it replaces this instance cleanly.
    let spawned = std::process::Command::new("/usr/bin/open")
        .args([
            "-n",
            &dest_str,
            "--args",
            "--takeover-pid",
            &old_pid.to_string(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if spawned.is_err() {
        return Err("Failed to launch updated Velt.app".to_owned());
    }
    std::thread::sleep(Duration::from_millis(500));
    Ok(())
}

fn is_writable_dir(dir: Option<&Path>) -> bool {
    let Some(d) = dir else { return false };
    let test = d.join(format!(".velt-write-test-{}", std::process::id()));
    match fs::write(&test, b"ok") {
        Ok(()) => {
            let _ = fs::remove_file(test);
            true
        }
        Err(_) => false,
    }
}
