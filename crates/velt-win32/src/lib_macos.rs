// Native AppKit shell module wiring for Velt on macOS.

#[path = "mac/ffi.rs"]
pub(crate) mod mac_ffi;
#[path = "mac/input_hotkey.rs"]
pub(crate) mod input_hotkey;
#[path = "mac/shell.rs"]
pub(crate) mod shell_mac;
#[path = "mac/pill.rs"]
pub(crate) mod pill_mac;
#[path = "mac/menu.rs"]
pub(crate) mod menu_mac;

pub use menu_mac::*;
pub use pill_mac::*;
pub use shell_mac::*;
pub use input_hotkey::{
    HOTKEY_ID_HUNTER, HOTKEY_ID_MEMORY_CLEAN, HOTKEY_ID_TOGGLE_PILL, HOTKEY_ID_TOGGLE_WINDOW,
    register_free_hotkey, release_registered_hotkey, set_global_hotkey, set_memory_clean_hotkey,
};
