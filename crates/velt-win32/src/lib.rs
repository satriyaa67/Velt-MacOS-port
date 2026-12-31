//! Velt native window shell: Win32 on Windows, AppKit on macOS.

#![allow(clippy::all, non_snake_case, non_camel_case_types)]

#[cfg(target_os = "macos")]
extern crate velt_win_shim as windows;
#[cfg(target_os = "macos")]
extern crate velt_win_shim_core as windows_core;

#[cfg(windows)]
include!("lib_win32.rs");

#[cfg(target_os = "macos")]
include!("lib_macos.rs");
