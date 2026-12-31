//! Native macOS compatibility surface for Velt's unchanged frontend (`windows` crate API shape).

#![allow(non_snake_case, non_camel_case_types, non_upper_case_globals, unused_imports)]

pub mod core {
    pub use windows_core::*;
    pub use windows_core::w;
}

pub(crate) mod direct2d;
pub(crate) mod directwrite;
pub(crate) mod ffi;
pub(crate) mod windowing;

pub mod Win32 {
    pub mod Foundation {
        pub use crate::windowing::{
            ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_CANCELLED, ERROR_FILE_NOT_FOUND,
            ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_HANDLE, ERROR_INVALID_PARAMETER,
            ERROR_NOT_FOUND, ERROR_SUCCESS, ERROR_WAIT_NO_CHILDREN, E_FAIL, E_NOTIMPL, E_OUTOFMEMORY,
            ERROR_NOT_ENOUGH_MEMORY, ERROR_INVALID_DATA, ERROR_NOT_SUPPORTED, ERROR_BROKEN_PIPE,
            ERROR_SEM_TIMEOUT, ERROR_OPERATION_ABORTED, ERROR_PIPE_BUSY, ERROR_TIMEOUT,
            HWND, LPARAM, LRESULT, NO_ERROR, POINT, RECT, WAIT_EVENT, WAIT_TIMEOUT, WIN32_ERROR,
            WPARAM,
        };
        pub use crate::windowing::is_synthetic_hwnd;
        pub use windows_core::{BOOL, HRESULT};
    }

    pub mod Graphics {
        pub mod Direct2D {
            mod imp {
                pub use crate::direct2d::*;
            }
            pub use imp::*;
            pub mod Common {
                pub use crate::direct2d::Common::*;
            }
        }

        pub mod Gdi {
            pub use crate::windowing::{GetWindowRgnBox, RGN_BOX_RESULT};
        }

        pub mod DirectWrite {
            pub use crate::directwrite::*;
        }

        pub mod Dxgi {
            pub mod Common {
                pub use crate::direct2d::{DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM};
            }
        }
    }

    pub mod UI {
        pub mod HiDpi {
            pub fn GetDpiForWindow(hwnd: super::super::Foundation::HWND) -> u32 {
                crate::windowing::window_dpi(hwnd)
            }
        }

        pub mod WindowsAndMessaging {
            pub use crate::windowing::{
                CreateWindowExW, DestroyWindow, GetClientRect, GetWindowRect, IsIconic,
                IsWindowVisible, MB_DEFBUTTON2, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION,
                MB_OK, MB_YESNO, MESSAGEBOX_RESULT, MESSAGEBOX_STYLE, MessageBoxW, MSG, PM_NOREMOVE,
                PM_REMOVE, PeekMessageW, PostMessageW, SW_HIDE, SW_MINIMIZE, SW_RESTORE, SW_SHOW,
                SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE, SW_SHOWNORMAL, SHOW_WINDOW_CMD, ShowWindow,
                SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
                SET_WINDOW_POS_FLAGS, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE,
                WM_QUIT, WS_POPUP, create_synthetic_hwnd, is_synthetic_hwnd, view_window,
            };
            pub use crate::windowing::{IDOK, IDNO, IDYES};
        }
    }
}
