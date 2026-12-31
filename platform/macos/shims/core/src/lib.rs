//! Minimal `windows-core` compatible value types used by the shared Velt frontend on macOS.
//! Windowing and drawing entry points are implemented by `velt-win-shim` with native AppKit,
//! CoreGraphics and CoreText calls.

#![allow(non_camel_case_types)]

use std::ffi::c_void;
use std::fmt;

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BOOL(pub i32);

impl BOOL {
    pub const fn as_bool(self) -> bool {
        self.0 != 0
    }
}

impl From<bool> for BOOL {
    fn from(value: bool) -> Self {
        Self(if value { 1 } else { 0 })
    }
}

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HRESULT(pub i32);

impl HRESULT {
    pub const fn is_ok(self) -> bool {
        self.0 >= 0
    }

    pub const fn is_err(self) -> bool {
        self.0 < 0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    code: HRESULT,
}

impl Error {
    pub const fn from_hresult(code: HRESULT) -> Self {
        Self { code }
    }

    pub const fn code(&self) -> HRESULT {
        self.code
    }

    pub fn message(&self) -> String {
        format!("Native platform error (HRESULT 0x{:08X})", self.code.0 as u32)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "HRESULT 0x{:08X}", self.code.0 as u32)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PCWSTR(pub *const u16);

impl PCWSTR {
    pub const fn null() -> Self {
        Self(std::ptr::null())
    }

    pub const fn as_ptr(self) -> *const u16 {
        self.0
    }

    /// # Safety
    /// The pointer must reference a NUL-terminated UTF-16 string, or be null.
    pub unsafe fn to_string(self) -> Result<String> {
        if self.0.is_null() {
            return Ok(String::new());
        }
        let mut len = 0usize;
        // SAFETY: caller guarantees a live NUL-terminated UTF-16 buffer.
        unsafe {
            while *self.0.add(len) != 0 {
                len += 1;
                if len > 1 << 20 {
                    break;
                }
            }
            Ok(String::from_utf16_lossy(std::slice::from_raw_parts(self.0, len)))
        }
    }
}

impl Default for PCWSTR {
    fn default() -> Self {
        Self::null()
    }
}

#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PWSTR(pub *mut u16);

impl PWSTR {
    pub const fn as_ptr(self) -> *mut u16 {
        self.0
    }
}

impl Default for PWSTR {
    fn default() -> Self {
        Self(std::ptr::null_mut())
    }
}

pub struct HSTRING;

pub type HANDLE = *mut c_void;

#[doc(hidden)]
pub fn __from_str_wide(s: &str) -> PCWSTR {
    let mut v: Vec<u16> = s.encode_utf16().collect();
    v.push(0);
    PCWSTR(Box::into_raw(v.into_boxed_slice()) as *const u16)
}

#[macro_export]
macro_rules! w {
    ($s:literal) => {
        $crate::__from_str_wide($s)
    };
}
