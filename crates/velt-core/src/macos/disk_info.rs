//! Physical disk metadata catalog via native `diskutil` plist APIs.

pub use crate::macos::models::{
    DiskCatalog, DiskDetails, DiskFeatures, DiskId, DiskStandard, PcieLink, StorageBus, TransferMode,
    decode_nvme_ver, detect_virtio, drive_letter_bit, format_drive_letters, parse_disk_instance_number,
};

use crate::macos::ffi;
use std::sync::Arc;

pub fn physical_disk_identifiers() -> Vec<String> {
    let out = match ffi::run_output("/usr/sbin/diskutil", &["list", "-plist", "physical"]) {
        Ok(o) if o.status.success() => o,
        _ => return Vec::new(),
    };
    let Some(json) = ffi::plist_data_to_json(&out.stdout) else {
        return Vec::new();
    };
    let mut ids = Vec::new();
    if let Some(all) = json.get("AllDisksAndPartitions").and_then(|v| v.as_array()) {
        for entry in all {
            if let Some(id) = entry.get("DeviceIdentifier").and_then(|v| v.as_str()) {
                ids.push(id.to_owned());
            }
        }
    }
    ids
}

pub(crate) fn disk_info_value(identifier: &str) -> Option<serde_json::Value> {
    let out = ffi::run_output("/usr/sbin/diskutil", &["info", "-plist", identifier]).ok()?;
    if !out.status.success() {
        return None;
    }
    ffi::plist_data_to_json(&out.stdout)
}

pub(crate) fn bus_from_string(bus: &str) -> StorageBus {
    let upper = bus.to_ascii_uppercase();
    if upper.contains("NVME") {
        StorageBus::Nvme
    } else if upper.contains("SATA") {
        StorageBus::Sata
    } else if upper.contains("USB") {
        StorageBus::Usb
    } else if upper.contains("SAS") {
        StorageBus::Sas
    } else if upper.contains("PCI") {
        StorageBus::Nvme
    } else {
        StorageBus::Other(0)
    }
}

pub fn probe_disk_catalog() -> DiskCatalog {
    let mut details = Vec::new();
    for (idx, ident) in physical_disk_identifiers().into_iter().enumerate() {
        let dev_num = ident
            .strip_prefix("disk")
            .and_then(|n| n.parse::<u32>().ok())
            .unwrap_or(idx as u32);
        let info = disk_info_value(&ident).unwrap_or(serde_json::Value::Null);
        let model = info
            .get("MediaName")
            .or_else(|| info.get("IORegistryEntryName"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(&ident)
            .to_owned();
        let bus = info
            .get("BusProtocol")
            .and_then(|v| v.as_str())
            .map(bus_from_string)
            .unwrap_or(StorageBus::Other(0));
        let capacity = info
            .get("TotalSize")
            .and_then(|v| v.as_u64())
            .or_else(|| info.get("Size").and_then(|v| v.as_u64()));
        let solid_state = info.get("SolidState").and_then(|v| v.as_bool()).unwrap_or(false);
        let standard = if bus == StorageBus::Nvme {
            Some(DiskStandard::Nvme {
                major: 1,
                minor: 4,
                tertiary: 0,
            })
        } else if bus == StorageBus::Sata {
            Some(DiskStandard::Ata)
        } else {
            None
        };
        details.push(DiskDetails {
            id: DiskId((dev_num as u64) + 1),
            device_number: dev_num,
            drive_letters: 0,
            model: Arc::from(model),
            bus,
            is_virtio: false,
            transfer_mode: if solid_state {
                Some(TransferMode::Pcie(PcieLink::default()))
            } else {
                None
            },
            standard,
            features: DiskFeatures {
                trim_enabled: None,
                write_cache_supported: None,
                write_cache_enabled: None,
                volatile_write_cache_present: None,
                ata_smart_supported: Some(bus != StorageBus::Other(0)),
                ncq_supported: Some(bus == StorageBus::Sata || bus == StorageBus::Nvme),
                ncq_depth: None,
            },
            capacity_bytes: capacity,
        });
    }
    DiskCatalog {
        disks: Arc::from(details),
    }
}
