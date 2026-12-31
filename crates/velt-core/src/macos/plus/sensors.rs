//! Velt+ hardware sensor aggregation and vendor GPU sensor types on macOS.
//!
//! Public sensor types and `GpuSensorSummary::resolve` / matching logic are verbatim
//! from upstream; Windows-only PawnIO / AMD ADL2 / Intel IGCL backends are replaced by
//! native IOKit/HID telemetry surfaced through `GpuAdapterSample` (no mislabeled vendors).

#![allow(dead_code)]

use crate::CoreError;

/// Vendor API backend that produced a GPU sensor reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuSensorVendor {
    AmdAdl2,
    IntelIgcl,
}

impl GpuSensorVendor {
    pub const fn wire_code(self) -> u8 {
        match self {
            Self::AmdAdl2 => 1,
            Self::IntelIgcl => 2,
        }
    }

    pub const fn from_wire_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(Self::AmdAdl2),
            2 => Some(Self::IntelIgcl),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::AmdAdl2 => "AMD ADL2",
            Self::IntelIgcl => "Intel IGCL",
        }
    }
}

/// Detection status of optional third-party officially signed PawnIO.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PawnIoStatus {
    pub installed: bool,
    pub driver_running: bool,
    pub version: Option<u32>,
    pub library_path: Option<String>,
    pub detail: String,
}

/// Unified vendor GPU sensor snapshot returned by AMD ADL2 or Intel IGCL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VendorGpuSensorReading {
    pub vendor: GpuSensorVendor,
    pub adapter_index: u32,
    pub name: String,
    pub pci_bus: Option<u32>,
    pub pci_device: Option<u32>,
    pub pci_function: Option<u32>,
    pub temperature_celsius: Option<i32>,
    pub hotspot_celsius: Option<i32>,
    pub gfx_clock_mhz: Option<u32>,
    pub mem_clock_mhz: Option<u32>,
    pub power_mw: Option<u32>,
    pub fan_rpm: Option<u32>,
    pub fan_percent: Option<u8>,
    pub gpu_activity_percent: Option<u8>,
}

/// Combined hardware sensor probe result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HardwareSensorSnapshot {
    pub pawnio: PawnIoStatus,
    pub vendor_gpus: Vec<VendorGpuSensorReading>,
}

/// Resolved sensor values for the primary GPU, merging native vendor telemetry
/// with NVML-backed summary fields without duplicating adapter selection logic.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GpuSensorSummary {
    pub temperature_celsius: Option<i32>,
    pub power_watts: Option<f32>,
    pub gfx_clock_mhz: Option<u32>,
    pub fan_rpm: Option<u32>,
    pub fan_percent: Option<u8>,
}

/// Selects the vendor sensor reading matching `adapter` by PCI location or vendor.
/// Returns `None` for adapters without a matching vendor reader (for example NVIDIA
/// adapters, whose telemetry is already present on `GpuAdapterSample` from NVML).
pub fn matching_vendor_gpu_for_adapter<'a>(
    adapter: &crate::GpuAdapterSample,
    vendor_gpus: &'a [VendorGpuSensorReading],
) -> Option<&'a VendorGpuSensorReading> {
    if let (Some(bus), Some(device), Some(function)) =
        (adapter.pci_bus, adapter.pci_device, adapter.pci_function)
        && let Some(found) = vendor_gpus.iter().find(|gpu| {
            gpu.pci_bus == Some(bus)
                && gpu.pci_device == Some(device)
                && gpu.pci_function == Some(function)
        })
    {
        return Some(found);
    }
    let vendor = match adapter.vendor_id {
        0x1002 => GpuSensorVendor::AmdAdl2,
        0x8086 => GpuSensorVendor::IntelIgcl,
        _ => return None,
    };
    vendor_gpus.iter().find(|gpu| gpu.vendor == vendor)
}

impl GpuSensorSummary {
    pub fn resolve(
        adapter: Option<&crate::GpuAdapterSample>,
        vendor_gpus: &[VendorGpuSensorReading],
    ) -> Self {
        let mut out = Self::default();
        if let Some(adapter) = adapter {
            out.temperature_celsius = adapter.temp_celsius.and_then(|t| i32::try_from(t).ok());
            out.power_watts = adapter.power_watts;
            out.gfx_clock_mhz = adapter.core_clock_mhz;
        }
        if let Some(vendor_gpu) = match adapter {
            Some(adapter) => matching_vendor_gpu_for_adapter(adapter, vendor_gpus),
            None => vendor_gpus.first(),
        } {
            if let Some(temp) = vendor_gpu.temperature_celsius
                && (0..=150).contains(&temp)
            {
                out.temperature_celsius = Some(temp);
            }
            if let Some(power_mw) = vendor_gpu.power_mw {
                out.power_watts = Some(power_mw as f32 / 1000.0);
            }
            if let Some(clock) = vendor_gpu.gfx_clock_mhz {
                out.gfx_clock_mhz = Some(clock);
            }
            out.fan_rpm = vendor_gpu.fan_rpm;
            out.fan_percent = vendor_gpu.fan_percent;
        }
        out
    }
}

pub(crate) const MAX_VENDOR_GPUS: usize = 64;

/// Minimal FIPS 180-4 SHA-256 hasher (zero external crate dependencies).
struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_bits: u64,
}

impl Sha256 {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total_bits: 0,
        }
    }

    fn compress(state: &mut [u32; 8], block: &[u8; 64]) {
        let mut w = [0u32; 64];
        let (chunks, _) = block.as_chunks::<4>();
        for (slot, &chunk) in w[..16].iter_mut().zip(chunks.iter()) {
            *slot = u32::from_be_bytes(chunk);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        for (&k_i, &w_i) in Self::K.iter().zip(w.iter()) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(k_i)
                .wrapping_add(w_i);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_bits = self.total_bits.wrapping_add((data.len() as u64) * 8);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                Self::compress(&mut self.state, &block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            Self::compress(&mut self.state, &block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn finalize_hex(mut self) -> String {
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            for b in &mut self.buf[self.buf_len..64] {
                *b = 0;
            }
            let block = self.buf;
            Self::compress(&mut self.state, &block);
            self.buf_len = 0;
        }
        for b in &mut self.buf[self.buf_len..56] {
            *b = 0;
        }
        self.buf[56..64].copy_from_slice(&self.total_bits.to_be_bytes());
        let block = self.buf;
        Self::compress(&mut self.state, &block);

        let mut out = String::with_capacity(64);
        for word in self.state {
            use std::fmt::Write as _;
            let _ = write!(out, "{word:08x}");
        }
        out
    }
}

fn is_allowed_pawnio_final_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host_port = rest.split('/').next().unwrap_or("");
    let host = host_port.split(':').next().unwrap_or("");
    host.eq_ignore_ascii_case("github.com")
        || host
            .to_ascii_lowercase()
            .ends_with(".githubusercontent.com")
}

pub const PAWNIO_RELEASE_VERSION: &str = "2.2.0";

pub const PAWNIO_SETUP_URL: &str =
    "https://github.com/namazso/PawnIO.Setup/releases/download/2.2.0/PawnIO_setup.exe";

pub const PAWNIO_SETUP_SHA256: &str =
    "1f519a22e47187f70a1379a48ca604981c4fcf694f4e65b734aaa74a9fba3032";

pub const PAWNIO_UNINSTALLER_PATH: &str = r"C:\Program Files\PawnIO\uninstall.exe";

// --- macOS Native Sensor Facilities ---

use std::path::{Path, PathBuf};

#[allow(dead_code)]
pub struct VerifiedPawnIoInstaller {
    path: PathBuf,
    _lock_file: std::fs::File,
}

impl VerifiedPawnIoInstaller {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// PawnIO is a Windows kernel driver and is never installed on macOS.
pub fn probe_pawnio_status() -> PawnIoStatus {
    PawnIoStatus {
        installed: false,
        driver_running: false,
        version: None,
        library_path: None,
        detail: "PawnIO requires a kernel driver that is not available on Mac OS; native IOKit/HID sensors are used directly.".to_owned(),
    }
}

/// AMD ADL2 is not available on macOS; GPU utilization and SoC temperature are
/// reported natively via `GpuAdapterSample` and `GpuSensorSummary::resolve`.
pub fn query_amd_adl2_sensors() -> Vec<VendorGpuSensorReading> {
    Vec::new()
}

/// Intel IGCL is not available on macOS; returns no vendor-API readings.
pub fn query_intel_igcl_sensors() -> Vec<VendorGpuSensorReading> {
    Vec::new()
}

/// Queries native hardware sensors on macOS.
///
/// Chip/GPU temperature and (when running in the root service) GPU power watts are
/// populated on `GpuAdapterSample` by `SystemCollector`, and resolved through the
/// original `GpuSensorSummary::resolve` logic. Vendor-only AMD ADL2 / Intel IGCL
/// lists stay empty so the UI never mislabels Apple Silicon telemetry.
pub fn query_hardware_sensors() -> HardwareSensorSnapshot {
    let mut vendor_gpus = Vec::new();
    vendor_gpus.truncate(MAX_VENDOR_GPUS);
    HardwareSensorSnapshot {
        pawnio: probe_pawnio_status(),
        vendor_gpus,
    }
}

/// PawnIO's Windows `.exe` installer cannot run or be installed on macOS.
pub fn download_verified_pawnio_setup(
    _dest_path: &Path,
) -> Result<VerifiedPawnIoInstaller, CoreError> {
    Err(CoreError::Win32(super::codes::ERROR_NOT_SUPPORTED))
}

pub fn pawnio_uninstaller_path() -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

        #[test]
        fn vendor_wire_codes_round_trip() {
            for v in [GpuSensorVendor::AmdAdl2, GpuSensorVendor::IntelIgcl] {
                assert_eq!(GpuSensorVendor::from_wire_code(v.wire_code()), Some(v));
            }
            assert_eq!(GpuSensorVendor::from_wire_code(0), None);
            assert_eq!(GpuSensorVendor::from_wire_code(99), None);
        }

        #[test]
        fn gpu_sensor_summary_matches_primary_vendor_by_pci_and_preserves_nvml_telemetry() {
            let nvml_adapter = crate::GpuAdapterSample {
                luid: 1,
                name: "NVIDIA RTX".to_owned(),
                vendor_id: 0x10DE,
                temp_celsius: Some(52),
                power_watts: Some(41.5),
                core_clock_mhz: Some(2100),
                ..Default::default()
            };
            let amd_igpu = VendorGpuSensorReading {
                vendor: GpuSensorVendor::AmdAdl2,
                adapter_index: 0,
                name: "AMD iGPU".to_owned(),
                pci_bus: Some(3),
                pci_device: Some(0),
                pci_function: Some(0),
                temperature_celsius: Some(71),
                hotspot_celsius: None,
                gfx_clock_mhz: Some(800),
                mem_clock_mhz: None,
                power_mw: Some(15_000),
                fan_rpm: None,
                fan_percent: None,
                gpu_activity_percent: None,
            };
            let summary =
                GpuSensorSummary::resolve(Some(&nvml_adapter), std::slice::from_ref(&amd_igpu));
            assert_eq!(summary.temperature_celsius, Some(52));
            assert_eq!(summary.power_watts, Some(41.5));
            assert_eq!(summary.gfx_clock_mhz, Some(2100));
            assert!(
                matching_vendor_gpu_for_adapter(&nvml_adapter, std::slice::from_ref(&amd_igpu))
                    .is_none()
            );

            let hybrid_adapter = crate::GpuAdapterSample {
                luid: 2,
                name: "AMD Radeon".to_owned(),
                vendor_id: 0x1002,
                pci_bus: Some(3),
                pci_device: Some(0),
                pci_function: Some(0),
                ..Default::default()
            };
            let hybrid = GpuSensorSummary::resolve(Some(&hybrid_adapter), &[amd_igpu]);
            assert_eq!(hybrid.temperature_celsius, Some(71));
            assert_eq!(hybrid.power_watts, Some(15.0));
            assert_eq!(hybrid.gfx_clock_mhz, Some(800));
        }

        #[test]
        fn gpu_sensor_summary_picks_intel_vendor_without_pci_metadata() {
            let adapter = crate::GpuAdapterSample {
                luid: 3,
                name: "Intel Arc".to_owned(),
                vendor_id: 0x8086,
                ..Default::default()
            };
            let intel = VendorGpuSensorReading {
                vendor: GpuSensorVendor::IntelIgcl,
                adapter_index: 0,
                name: "Intel GPU #0".to_owned(),
                pci_bus: None,
                pci_device: None,
                pci_function: None,
                temperature_celsius: Some(63),
                hotspot_celsius: None,
                gfx_clock_mhz: None,
                mem_clock_mhz: None,
                power_mw: None,
                fan_rpm: Some(1800),
                fan_percent: Some(35),
                gpu_activity_percent: None,
            };
            let summary = GpuSensorSummary::resolve(Some(&adapter), &[intel]);
            assert_eq!(summary.temperature_celsius, Some(63));
            assert_eq!(summary.fan_rpm, Some(1800));
            assert_eq!(summary.fan_percent, Some(35));
        }

        #[test]
        fn live_hardware_sensor_probe_never_panics() {
            let snap = query_hardware_sensors();
            assert!(!snap.pawnio.detail.is_empty());
        }

        #[test]
        fn sha256_matches_nist_test_vectors() {
            let empty = Sha256::new().finalize_hex();
            assert_eq!(
                empty,
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
            );
            let mut h = Sha256::new();
            h.update(b"abc");
            assert_eq!(
                h.finalize_hex(),
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
            );
        }

        #[test]
        fn pawnio_final_url_allowlist_blocks_downgrade_and_foreign_hosts() {
            assert!(is_allowed_pawnio_final_url(
                "https://github.com/namazso/PawnIO.Setup/releases/download/2.2.0/PawnIO_setup.exe"
            ));
            assert!(is_allowed_pawnio_final_url(
                "https://objects.githubusercontent.com/github-production-release-asset/123"
            ));
            assert!(!is_allowed_pawnio_final_url(
                "http://objects.githubusercontent.com/github-production-release-asset/123"
            ));
            assert!(!is_allowed_pawnio_final_url(
                "https://objects.githubusercontent.com.evil.example/PawnIO_setup.exe"
            ));
        }
}
