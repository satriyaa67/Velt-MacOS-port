//! Velt+ memory-list cleanup commands mapped to native macOS memory management.

use super::codes::ERROR_NOT_SUPPORTED;
use crate::CoreError;

unsafe extern "C" {
    fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
}

/// Explicit Windows memory-list control commands exposed by Velt+.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryListCommand {
    /// `MemoryEmptyWorkingSets` (2): trims working sets across user/system processes.
    EmptyWorkingSets,
    /// `MemoryFlushModifiedList` (3): writes dirty modified pages out to disk/pagefile.
    FlushModifiedList,
    /// `MemoryPurgeStandbyList` (4): purges all standby pages to the free list.
    PurgeStandbyList,
    /// `MemoryPurgeLowPriorityStandbyList` (5): purges only priority-0 standby pages.
    PurgeLowPriorityStandbyList,
    /// `SystemCombinePhysicalMemoryInformation` (130): triggers physical page combining.
    CombinePhysicalMemory,
}

impl MemoryListCommand {
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::EmptyWorkingSets => 2,
            Self::FlushModifiedList => 3,
            Self::PurgeStandbyList => 4,
            Self::PurgeLowPriorityStandbyList => 5,
            Self::CombinePhysicalMemory => 130,
        }
    }

    pub const fn from_u8(code: u8) -> Option<Self> {
        match code {
            2 => Some(Self::EmptyWorkingSets),
            3 => Some(Self::FlushModifiedList),
            4 => Some(Self::PurgeStandbyList),
            5 => Some(Self::PurgeLowPriorityStandbyList),
            130 => Some(Self::CombinePhysicalMemory),
            _ => None,
        }
    }
}

const STATUS_ACCESS_DENIED: i32 = 0xC000_0022u32 as i32;
const STATUS_PRIVILEGE_NOT_HELD: i32 = 0xC000_0062u32 as i32;

fn map_nt_error(status: i32) -> CoreError {
    if status == STATUS_ACCESS_DENIED || status == STATUS_PRIVILEGE_NOT_HELD {
        CoreError::AccessDenied
    } else {
        CoreError::NtStatus(status)
    }
}

fn release_purgeable_memory() {
    unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
}

/// Executes a native macOS memory-list equivalent.
///
/// - `EmptyWorkingSets`: requests allocator pressure relief on purgeable zones.
/// - `FlushModifiedList`: flushes dirty filesystem pages via `sync()`.
/// - `PurgeStandbyList` / `PurgeLowPriorityStandbyList`: purges kernel/file cache via
///   `/usr/sbin/purge` (requires root on macOS, matching Windows privilege gating).
/// - `CombinePhysicalMemory`: XNU compresses pages automatically in-kernel and exposes
///   no userspace combining trigger; reports not-supported honestly.
pub fn execute_memory_list_command(cmd: MemoryListCommand) -> Result<(), CoreError> {
    match cmd {
        MemoryListCommand::EmptyWorkingSets => {
            release_purgeable_memory();
            Ok(())
        }
        MemoryListCommand::FlushModifiedList => {
            unsafe { libc::sync() };
            Ok(())
        }
        MemoryListCommand::PurgeStandbyList | MemoryListCommand::PurgeLowPriorityStandbyList => {
            release_purgeable_memory();
            if unsafe { libc::geteuid() } != 0 {
                return Err(map_nt_error(STATUS_PRIVILEGE_NOT_HELD));
            }
            let st = std::process::Command::new("/usr/sbin/purge")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map_err(|_| CoreError::AccessDenied)?;
            if st.success() { Ok(()) } else { Err(CoreError::AccessDenied) }
        }
        MemoryListCommand::CombinePhysicalMemory => Err(CoreError::Win32(ERROR_NOT_SUPPORTED)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

        #[test]
        fn memory_list_command_wire_codes_round_trip() {
            for cmd in [
                MemoryListCommand::EmptyWorkingSets,
                MemoryListCommand::FlushModifiedList,
                MemoryListCommand::PurgeStandbyList,
                MemoryListCommand::PurgeLowPriorityStandbyList,
                MemoryListCommand::CombinePhysicalMemory,
            ] {
                assert_eq!(MemoryListCommand::from_u8(cmd.as_u8()), Some(cmd));
            }
            assert_eq!(MemoryListCommand::from_u8(0), None);
            assert_eq!(MemoryListCommand::from_u8(99), None);
        }

        #[test]
        fn map_nt_error_maps_privilege_denials_to_access_denied() {
            assert!(matches!(
                map_nt_error(STATUS_ACCESS_DENIED),
                CoreError::AccessDenied
            ));
            assert!(matches!(
                map_nt_error(STATUS_PRIVILEGE_NOT_HELD),
                CoreError::AccessDenied
            ));
            assert!(matches!(
                map_nt_error(0xc000_000d_u32 as i32),
                CoreError::NtStatus(s) if s == 0xc000_000d_u32 as i32
            ));
        }
}
