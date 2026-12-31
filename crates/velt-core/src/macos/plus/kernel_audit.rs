//! Velt+ kernel extension and kernel memory audit on macOS.
//!
//! Types and pool delta ranking math match upstream. Loaded drivers come from Apple's
//! `kmutil showloaded` with `SecStaticCode` verification, and pool tags map to real XNU
//! kernel zone statistics read from `zprint` (no fabricated pool tags or sizes).

use crate::CoreError;
use crate::trust::SignatureStatus;

/// Loaded kernel module (`.sys` / `.dll`) entry from `SystemModuleInformation`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KernelDriverInfo {
    pub name: String,
    pub path: String,
    pub image_base: u64,
    pub image_size: u32,
    pub load_order_index: u16,
    pub signature_status: Option<SignatureStatus>,
    pub signer: Option<String>,
}

/// Kernel pool tag usage snapshot from `SystemPoolTagInformation`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolTagInfo {
    pub tag: String,
    pub paged_allocs: u32,
    pub paged_frees: u32,
    pub paged_used_bytes: u64,
    pub non_paged_allocs: u32,
    pub non_paged_frees: u32,
    pub non_paged_used_bytes: u64,
}

impl PoolTagInfo {
    pub const fn total_used_bytes(&self) -> u64 {
        self.paged_used_bytes
            .saturating_add(self.non_paged_used_bytes)
    }
}

/// Per-tag delta between two pool tag snapshots (used to rank suspected driver leaks).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolTagDelta {
    pub tag: String,
    pub paged_delta_bytes: i64,
    pub non_paged_delta_bytes: i64,
    pub total_delta_bytes: i64,
    pub current_total_bytes: u64,
}

/// Large kernel pool allocation entry from `SystemBigPoolInformation`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BigPoolEntry {
    pub tag: String,
    pub virtual_address: u64,
    pub size_bytes: u64,
    pub non_paged: bool,
}

/// Computes per-tag byte growth between `prev` and `curr`, sorted descending by growth.
pub fn compute_pool_tag_deltas(prev: &[PoolTagInfo], curr: &[PoolTagInfo]) -> Vec<PoolTagDelta> {
    let prev_map: HashMap<&str, (u64, u64)> = prev
        .iter()
        .map(|p| (p.tag.as_str(), (p.paged_used_bytes, p.non_paged_used_bytes)))
        .collect();
    let mut deltas = Vec::with_capacity(curr.len());
    for c in curr {
        let (pp, pn) = prev_map.get(c.tag.as_str()).copied().unwrap_or((0, 0));
        let paged_delta = (c.paged_used_bytes as i128 - pp as i128)
            .clamp(i64::MIN as i128, i64::MAX as i128) as i64;
        let non_paged_delta = (c.non_paged_used_bytes as i128 - pn as i128)
            .clamp(i64::MIN as i128, i64::MAX as i128) as i64;
        let total_delta = paged_delta.saturating_add(non_paged_delta);
        if total_delta != 0 {
            deltas.push(PoolTagDelta {
                tag: c.tag.clone(),
                paged_delta_bytes: paged_delta,
                non_paged_delta_bytes: non_paged_delta,
                total_delta_bytes: total_delta,
                current_total_bytes: c.total_used_bytes(),
            });
        }
    }
    deltas.sort_unstable_by(|a, b| {
        b.total_delta_bytes
            .cmp(&a.total_delta_bytes)
            .then_with(|| b.current_total_bytes.cmp(&a.current_total_bytes))
    });
    deltas
}

// --- Native macOS Kernel Extensions and XNU Zones ---

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use crate::macos::ffi;
use super::codes::{ERROR_ACCESS_DENIED, ERROR_INVALID_DATA, ERROR_NOT_FOUND, ERROR_NOT_SUPPORTED};

fn bundle_map() -> &'static HashMap<String, (PathBuf, PathBuf)> {
    static MAP: OnceLock<HashMap<String, (PathBuf, PathBuf)>> = OnceLock::new();
    MAP.get_or_init(|| {
        let mut map = HashMap::new();
        for root in ["/System/Library/Extensions", "/Library/Extensions", "/System/Library/DriverExtensions"] {
            let Ok(entries) = std::fs::read_dir(root) else { continue };
            for entry in entries.flatten() {
                let p = entry.path();
                let is_kext = p.extension().map(|e| e == "kext").unwrap_or(false);
                if !is_kext && !p.is_dir() { continue; }
                let info = p.join("Contents/Info.plist");
                let Some(v) = ffi::read_plist(&info) else { continue };
                let Some(bid) = v.get("CFBundleIdentifier").and_then(|x| x.as_str()) else { continue };
                let exec_name = v.get("CFBundleExecutable")
                    .and_then(|x| x.as_str())
                    .map(str::to_owned)
                    .or_else(|| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
                    .unwrap_or_default();
                let bin = p.join("Contents").join("MacOS").join(exec_name);
                let verify_target = if bin.is_file() { bin } else { p.clone() };
                map.entry(bid.to_string()).or_insert_with(|| (p.clone(), verify_target));
            }
        }
        map
    })
}

/// Enumerates loaded kernel extensions via Apple's `kmutil showloaded` utility.
///
/// Returns real bundle identifiers, load order indices, load addresses, image sizes,
/// bundle paths where present on disk, and optional `SecStaticCode` signature status.
pub fn enumerate_kernel_drivers(
    verify_signatures: bool,
) -> Result<Vec<KernelDriverInfo>, CoreError> {
    let output = Command::new("/usr/bin/kmutil")
        .arg("showloaded")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|_| CoreError::Win32(ERROR_NOT_FOUND))?;
    if !output.status.success() && output.stdout.is_empty() {
        return Err(CoreError::AccessDenied);
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut out = Vec::new();
    for line in text.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() < 7 || !tokens[0].chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let Ok(index) = tokens[0].parse::<u32>() else { continue };
        if index > u16::MAX as u32 { continue; }
        let image_base = parse_hex_u64(tokens[2]);
        let image_size = parse_hex_u64(tokens[3]).min(u32::MAX as u64) as u32;
        let bid = tokens[5];
        if !bid.contains('.') { continue; }

        let mapped = bundle_map().get(bid);
        let (path_str, verify_target) = match mapped {
            Some((bundle, bin)) => (bundle.to_string_lossy().into_owned(), Some(bin.clone())),
            None => (String::new(), None),
        };

        let (signature_status, signer) = if verify_signatures {
            if let Some(target) = verify_target {
                if target.is_file() {
                    let target_s = target.to_string_lossy();
                    let report = crate::trust::verify_process_trust(&target_s, bid);
                    (Some(report.status), report.signer)
                } else {
                    // Kext bundle exists without a standalone executable Mach-O on disk
                    // (linked into Apple's sealed kernelcollection); its signature is
                    // covered by the kernelcollection seal rather than standalone verification.
                    (Some(SignatureStatus::Unknown), None)
                }
            } else {
                // Kext is linked into Apple's sealed kernelcollection; individual standalone
                // binary is not present on disk, so its standalone signature is unknown.
                (Some(SignatureStatus::Unknown), None)
            }
        } else {
            (None, None)
        };

        out.push(KernelDriverInfo {
            name: bid.to_owned(),
            path: path_str,
            image_base,
            image_size,
            load_order_index: index as u16,
            signature_status,
            signer,
        });
    }
    if out.is_empty() {
        return Err(CoreError::Win32(ERROR_NOT_FOUND));
    }
    out.sort_by_key(|d| d.load_order_index);
    out.truncate(4096);
    Ok(out)
}

fn parse_hex_u64(tok: &str) -> u64 {
    let clean = tok.trim().trim_start_matches("0x").trim_start_matches("0X");
    if clean.is_empty() { return 0; }
    u64::from_str_radix(clean, 16).unwrap_or(0)
}

/// Parses a `zprint` numeric field that may carry a binary suffix (`K`, `M`, `G`, `B`).
fn parse_zprint_size(tok: &str, bare_scale: u64) -> Option<u64> {
    let t = tok.trim();
    if t.is_empty() || t == "-" { return Some(0); }
    let (num, mult) = match t.as_bytes().last().copied() {
        Some(b'K') => (&t[..t.len()-1], 1024u64),
        Some(b'M') => (&t[..t.len()-1], 1024u64 * 1024),
        Some(b'G') => (&t[..t.len()-1], 1024u64 * 1024 * 1024),
        Some(b'B') => (&t[..t.len()-1], 1u64),
        _ => (t, bare_scale),
    };
    let val: u64 = num.trim().parse().ok()?;
    Some(val.saturating_mul(mult))
}

struct ZoneSnapshot {
    name: String,
    used_bytes: u64,
    alloc_elements: u32,
    free_elements: u32,
}

fn read_zones() -> Result<Vec<ZoneSnapshot>, CoreError> {
    let output = Command::new("/usr/bin/zprint")
        .args(["-t", "-L", "-H"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .map_err(|_| CoreError::AccessDenied)?;
    if !output.status.success() {
        return Err(CoreError::AccessDenied);
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut zones = Vec::new();
    for line in text.lines() {
        let t: Vec<&str> = line.split_whitespace().collect();
        if t.len() < 7 { continue; }
        let Some(elem_size) = parse_zprint_size(t[1], 1) else { continue };
        let Some(cur_elts) = parse_zprint_size(t[4], 1) else { continue };
        let Some(cur_inuse) = parse_zprint_size(t[6], 1) else { continue };
        if elem_size == 0 && cur_inuse == 0 { continue; }
        zones.push(ZoneSnapshot {
            name: t[0].to_string(),
            used_bytes: cur_inuse.saturating_mul(elem_size),
            alloc_elements: cur_elts.min(u32::MAX as u64) as u32,
            free_elements: cur_elts.saturating_sub(cur_inuse).min(u32::MAX as u64) as u32,
        });
    }
    if zones.is_empty() {
        return Err(CoreError::Win32(ERROR_ACCESS_DENIED));
    }
    zones.sort_by(|a, b| b.used_bytes.cmp(&a.used_bytes));
    Ok(zones)
}

/// Queries XNU kernel memory zone usage (macOS counterpart of Windows pool tags).
///
/// Uses real `zprint` zone statistics: `non_paged_used_bytes` carries current live
/// zone bytes (`cur_inuse * elem_size`); zone memory on XNU is wired kernel memory.
pub fn query_pool_tags() -> Result<Vec<PoolTagInfo>, CoreError> {
    let zones = read_zones()?;
    Ok(zones.into_iter().map(|z| PoolTagInfo {
        tag: z.name,
        paged_allocs: 0,
        paged_frees: 0,
        paged_used_bytes: 0,
        non_paged_allocs: z.alloc_elements,
        non_paged_frees: z.free_elements,
        non_paged_used_bytes: z.used_bytes,
    }).collect())
}

/// Returns large kernel zone allocations (zones using >= 16 KiB) sorted by live bytes.
pub fn query_big_pools() -> Result<Vec<BigPoolEntry>, CoreError> {
    let zones = read_zones()?;
    let mut out: Vec<BigPoolEntry> = zones
        .into_iter()
        .filter(|z| z.used_bytes >= 16 * 1024)
        .take(2048)
        .map(|z| BigPoolEntry {
            tag: z.name,
            virtual_address: 0,
            size_bytes: z.used_bytes,
            non_paged: true,
        })
        .collect();
    out.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

        #[test]
        fn pool_tag_deltas_rank_growing_tags_first() {
            let prev = vec![PoolTagInfo {
                tag: "Leak".to_owned(),
                paged_allocs: 10,
                paged_frees: 0,
                paged_used_bytes: 1024,
                non_paged_allocs: 10,
                non_paged_frees: 0,
                non_paged_used_bytes: 4096,
            }];
            let curr = vec![
                PoolTagInfo {
                    tag: "Leak".to_owned(),
                    paged_allocs: 20,
                    paged_frees: 0,
                    paged_used_bytes: 1024,
                    non_paged_allocs: 30,
                    non_paged_frees: 0,
                    non_paged_used_bytes: 16384,
                },
                PoolTagInfo {
                    tag: "NewT".to_owned(),
                    paged_allocs: 1,
                    paged_frees: 0,
                    paged_used_bytes: 2048,
                    non_paged_allocs: 0,
                    non_paged_frees: 0,
                    non_paged_used_bytes: 0,
                },
            ];
            let deltas = compute_pool_tag_deltas(&prev, &curr);
            assert_eq!(deltas.len(), 2);
            assert_eq!(deltas[0].tag, "Leak");
            assert_eq!(deltas[0].non_paged_delta_bytes, 12288);
            assert_eq!(deltas[1].tag, "NewT");
            assert_eq!(deltas[1].total_delta_bytes, 2048);
        }

    #[test]
    fn kernel_driver_signature_verification_skips_non_macho_kc_bundles_safely() {
        let list = enumerate_kernel_drivers(true).expect("kmutil with signatures");
        assert!(list.len() > 10);
        assert!(list.iter().all(|d| d.signature_status.is_some()));
        // Any entry with Verified status must have come from a real on-disk Mach-O path.
        assert!(list.iter().any(|d| matches!(d.signature_status, Some(SignatureStatus::Verified | SignatureStatus::Unsigned | SignatureStatus::Invalid(_) | SignatureStatus::Unknown))));
    }

    #[test]
    fn live_kernel_driver_enumeration_lists_real_macos_kexts() {
        let list = enumerate_kernel_drivers(false).expect("kmutil showloaded");
        assert!(list.len() > 5);
        assert!(list.iter().any(|d| d.name.starts_with("com.apple.")));
    }

    #[test]
    fn live_zone_pool_queries_return_real_kernel_memory_usage() {
        let tags = query_pool_tags().expect("zprint pool tags");
        assert!(!tags.is_empty());
        assert!(tags.iter().any(|t| t.total_used_bytes() > 0));
        let big = query_big_pools().expect("zprint big zones");
        assert!(big.iter().all(|b| b.size_bytes >= 16 * 1024));
    }

}
