//! Startup items from native LaunchAgents / LaunchDaemons and login-start applications.

pub use crate::macos::models::{StartupItem, StartupSource, format_startup_command, startup_name_from_path};

use crate::macos::ffi;
use crate::CoreError;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

fn startup_dirs() -> Vec<(PathBuf, StartupSource, bool)> {
    let mut v = vec![
        (PathBuf::from("/Library/LaunchAgents"), StartupSource::RegistryLocalMachine, false),
        (PathBuf::from("/Library/LaunchDaemons"), StartupSource::RegistryLocalMachine, false),
    ];
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        v.push((home.join("Library/LaunchAgents"), StartupSource::StartupFolder, true));
    }
    v
}

fn disabled_labels(domain: &str) -> HashMap<String, bool> {
    let mut map = HashMap::new();
    if let Ok(out) = ffi::run_output("/bin/launchctl", &["print-disabled", domain]) {
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            if let Some((l, r)) = line.split_once("=>") {
                let key = l.trim().trim_matches('"').to_owned();
                if !key.is_empty() && key != "disabled services" {
                    map.insert(key, matches!(r.trim(), "disabled" | "1" | "true"));
                }
            }
        }
    }
    map
}

pub fn list_startup_items() -> Result<Vec<StartupItem>, CoreError> {
    let gui_domain = ffi::launchd_domain(true);
    let gui_disabled = disabled_labels(&gui_domain);
    let sys_disabled = disabled_labels("system");
    let mut seen = BTreeSet::new();
    let mut items = Vec::new();
    for (dir, source, is_user) in startup_dirs() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "plist") || !path.is_file() {
                continue;
            }
            let key = path.to_string_lossy().into_owned();
            if !seen.insert(key.clone()) {
                continue;
            }
            let plist = ffi::read_plist(&path).unwrap_or(serde_json::Value::Null);
            let fallback = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let label = plist.get("Label").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).unwrap_or(&fallback).to_owned();
            let command = command_from_plist(&plist);
            let domain_disabled = if is_user {
                gui_disabled.get(&label).copied().unwrap_or(false)
            } else {
                sys_disabled.get(&label).copied().unwrap_or(false)
            };
            let plist_disabled = plist.get("Disabled").and_then(|v| v.as_bool()).unwrap_or(false);
            items.push(StartupItem {
                id: key,
                name: label,
                command,
                source,
                enabled: !(domain_disabled || plist_disabled),
            });
        }
    }
    items.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(items)
}

fn command_from_plist(plist: &serde_json::Value) -> String {
    if let Some(arr) = plist.get("ProgramArguments").and_then(|v| v.as_array()) {
        let parts: Vec<String> = arr
            .iter()
            .filter_map(|x| x.as_str())
            .map(format_startup_command)
            .collect();
        if !parts.is_empty() {
            return parts.join(" ");
        }
    }
    plist
        .get("Program")
        .or_else(|| plist.get("BundleProgram"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_owned()
}

fn label_for_item(item: &StartupItem) -> String {
    ffi::read_plist(Path::new(&item.id))
        .and_then(|p| p.get("Label").and_then(|v| v.as_str()).map(str::to_owned))
        .unwrap_or_else(|| item.name.clone())
}

pub fn set_startup_enabled(item: &StartupItem, enabled: bool) -> Result<(), CoreError> {
    let label = label_for_item(item);
    let is_user = matches!(item.source, StartupSource::StartupFolder);
    let domain = if is_user {
        ffi::launchd_domain(true)
    } else {
        "system".to_owned()
    };
    let target = format!("{domain}/{label}");
    let action = if enabled { "enable" } else { "disable" };
    if ffi::run_status("/bin/launchctl", &[action, &target]) {
        return Ok(());
    }
    // Fallback to persistent Disabled key in the plist if user-writable.
    let path = PathBuf::from(&item.id);
    let mut value = ffi::read_plist(&path).ok_or(CoreError::AccessDenied)?;
    if let Some(obj) = value.as_object_mut() {
        obj.insert("Disabled".to_owned(), serde_json::Value::Bool(!enabled));
    } else {
        return Err(CoreError::AccessDenied);
    }
    std::fs::write(&path, ffi::plist_json_to_xml(&value))
        .map_err(|e| if e.kind() == std::io::ErrorKind::PermissionDenied { CoreError::AccessDenied } else { CoreError::Win32(1) })
}

pub fn add_startup_item(path: &str, name: Option<&str>) -> Result<String, CoreError> {
    let trimmed = path.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return Err(CoreError::Win32(87));
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).ok_or(CoreError::NotFound)?;
    let dir = home.join("Library").join("LaunchAgents");
    std::fs::create_dir_all(&dir).map_err(|_| CoreError::AccessDenied)?;
    let display = name.map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).unwrap_or_else(|| startup_name_from_path(trimmed));
    let slug: String = display
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect();
    let label = format!("com.velt.user.{}", slug.to_lowercase());
    let plist_path = dir.join(format!("{label}.plist"));
    let args = if trimmed.ends_with(".app") {
        serde_json::json!(["/usr/bin/open", "-g", "-a", trimmed])
    } else {
        serde_json::json!([trimmed])
    };
    let plist = serde_json::json!({
        "Label": label,
        "ProgramArguments": args,
        "RunAtLoad": true,
    });
    std::fs::write(&plist_path, ffi::plist_json_to_xml(&plist)).map_err(|e| {
        if e.kind() == std::io::ErrorKind::PermissionDenied { CoreError::AccessDenied } else { CoreError::Win32(e.raw_os_error().unwrap_or(1).unsigned_abs()) }
    })?;
    let domain = ffi::launchd_domain(true);
    let ps = plist_path.to_string_lossy().into_owned();
    let _ = ffi::run_status("/bin/launchctl", &["bootstrap", &domain, &ps]);
    Ok(ps)
}

pub fn is_protected_startup_item(item: &StartupItem) -> bool {
    let p = Path::new(&item.id);
    if p.starts_with("/System/") {
        return true;
    }
    if item.name.starts_with("com.apple.") && p.starts_with("/Library/LaunchDaemons") {
        return true;
    }
    false
}

pub fn remove_startup_item(item: &StartupItem) -> Result<(), CoreError> {
    if is_protected_startup_item(item) {
        return Err(CoreError::AccessDenied);
    }
    let label = label_for_item(item);
    let domain = if matches!(item.source, StartupSource::StartupFolder) {
        ffi::launchd_domain(true)
    } else {
        "system".to_owned()
    };
    let target = format!("{domain}/{label}");
    let _ = ffi::run_status("/bin/launchctl", &["bootout", &target]);
    let path = PathBuf::from(&item.id);
    if !path.exists() {
        return Ok(());
    }
    if ffi::trash_file(&path) {
        return Ok(());
    }
    // Fallback: move to Velt's disabled-startup folder inside Application Support (never hard-delete).
    let backup_dir = crate::app_data_dir()
        .ok_or(CoreError::AccessDenied)?
        .join("Removed Startup Items");
    std::fs::create_dir_all(&backup_dir).map_err(|_| CoreError::AccessDenied)?;
    let dest = backup_dir.join(path.file_name().unwrap_or_default());
    std::fs::rename(&path, &dest).map_err(|_| CoreError::AccessDenied)
}
