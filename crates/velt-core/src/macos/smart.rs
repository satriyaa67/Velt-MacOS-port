//! S.M.A.R.T. health summary from native `diskutil info -plist` (`SMARTStatus`).

pub use crate::macos::models::{
    DiskBusProtocol, DiskSmartHealth, SmartHealthStatus, parse_physical_drive_index,
};

use crate::disk_info::{disk_info_value, physical_disk_identifiers};
use crate::macos::models::DiskBusProtocol as Bus;

pub fn query_disk_smart_health(drive_index: u32) -> DiskSmartHealth {
    let ids = physical_disk_identifiers();
    let direct = format!("disk{drive_index}");
    let chosen = ids
        .iter()
        .find(|id| id.as_str() == direct)
        .or_else(|| ids.get(drive_index as usize));
    let Some(ident) = chosen else {
        return DiskSmartHealth {
            drive_index,
            model: String::new(),
            protocol: Bus::Unknown,
            status: SmartHealthStatus::Unavailable,
            status_detail: String::new(),
            remaining_life_percent: None,
            temperature_celsius: None,
            power_on_hours: None,
            power_cycles: None,
            data_read_bytes: None,
            data_written_bytes: None,
            media_errors: None,
        };
    };
    let info = disk_info_value(ident).unwrap_or(serde_json::Value::Null);
    let bus_s = info.get("BusProtocol").and_then(|v| v.as_str()).unwrap_or("");
    let protocol = match bus_s.to_ascii_uppercase().as_str() {
        b if b.contains("NVME") || b.contains("PCI") => Bus::Nvme,
        b if b.contains("SATA") => Bus::Sata,
        b if b.contains("USB") => Bus::Usb,
        _ => Bus::Unknown,
    };
    let smart_raw = info
        .get("SMARTStatus")
        .and_then(|v| v.as_str())
        .unwrap_or("Unsupported");
    let status = match smart_raw {
        "Verified" => SmartHealthStatus::Healthy,
        "Failing" => SmartHealthStatus::Critical,
        _ => SmartHealthStatus::Unavailable,
    };
    DiskSmartHealth {
        drive_index,
        model: info
            .get("MediaName")
            .or_else(|| info.get("IORegistryEntryName"))
            .and_then(|v| v.as_str())
            .unwrap_or(ident)
            .to_owned(),
        protocol,
        status,
        status_detail: smart_raw.to_owned(),
        remaining_life_percent: info
            .get("SMARTLifeRemainingPercent")
            .and_then(|v| v.as_u64())
            .and_then(|n| u8::try_from(n).ok()),
        temperature_celsius: None,
        power_on_hours: None,
        power_cycles: None,
        data_read_bytes: None,
        data_written_bytes: None,
        media_errors: None,
    }
}
