//! Hiding the main window to the tray and bringing it back, which GPUI has no call for.

use gpui_kit::Window;

/// Linux has no hiding here: Wayland cannot hide a window that is to come back.
pub const CAN_HIDE: bool = cfg!(any(windows, target_os = "macos"));

/// The system's handle of a window, usable while GPUI is not updating it.
#[derive(Clone, Copy)]
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))] // Never made there.
pub struct Native(isize);

pub fn native(window: &Window) -> Option<Native> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            #[cfg(windows)]
            RawWindowHandle::Win32(handle) => Some(Native(handle.hwnd.get())),
            #[cfg(target_os = "macos")]
            RawWindowHandle::AppKit(handle) => Some(Native(handle.ns_view.as_ptr() as isize)),
            _ => None,
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = window;
        None
    }
}

#[cfg(windows)]
impl Native {
    pub fn hwnd(self) -> *mut std::ffi::c_void {
        self.0 as *mut std::ffi::c_void
    }

    /// Queued, so it is safe while the window is handling its own close request.
    pub fn hide(self) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindowAsync};
        unsafe { ShowWindowAsync(self.hwnd(), SW_HIDE) };
    }

    /// Shows it as it was, maximized or not. Only outside a window update: this re-enters the
    /// window procedure.
    pub fn show(self) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SW_SHOW, ShowWindow};
        unsafe { ShowWindow(self.hwnd(), SW_SHOW) };
    }
}

#[cfg(target_os = "macos")]
impl Native {
    pub fn hide(self) {
        let view = self.0 as *const objc2_app_kit::NSView;
        // The view of a window GPUI still holds, on the main thread.
        if let Some(window) = unsafe { (*view).window() } {
            window.orderOut(None);
        }
    }

    /// Activating the window, which follows, orders it front again.
    pub fn show(self) {}
}

#[cfg(not(any(windows, target_os = "macos")))]
impl Native {
    pub fn hide(self) {}

    pub fn show(self) {}
}
