//! Native macOS DNS cache flush.

use crate::CoreError;

pub fn flush_dns_cache() -> Result<(), CoreError> {
    let first = crate::macos::ffi::run_status("/usr/bin/dscacheutil", &["-flushcache"]);
    if !first {
        return Err(CoreError::AccessDenied);
    }
    // Flushing DirectoryService cache succeeds unprivileged; nudging mDNSResponder requires root.
    let _ = crate::macos::ffi::run_status("/usr/bin/killall", &["-HUP", "mDNSResponder"]);
    Ok(())
}
