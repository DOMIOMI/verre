//! The count on the app's taskbar button (Windows) or Dock icon (macOS). Linux desktops have no
//! shared way to show one.

#[cfg(not(windows))]
use {super::window::Native, verre_client::notify::Badge};

#[cfg(windows)]
pub use windows_overlay::{attach, show};

#[cfg(target_os = "macos")]
pub fn attach(_: Native) {}

#[cfg(target_os = "macos")]
pub fn show(_: Native, badge: Badge) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::NSString;
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let label = (badge.count > 0).then(|| NSString::from_str(&badge.count.to_string()));
    NSApplication::sharedApplication(mtm)
        .dockTile()
        .setBadgeLabel(label.as_deref());
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn attach(_: Native) {}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn show(_: Native, _: Badge) {}

/// The overlay icon. The taskbar drops it with the button, when the window is hidden or Explorer
/// restarts, so it is set again whenever a button is created.
#[cfg(windows)]
mod windows_overlay {
    use std::{cell::Cell, sync::OnceLock};

    use verre_client::notify::Badge;
    use windows::{
        Win32::{
            Foundation::{HWND, LPARAM, LRESULT, WPARAM},
            System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
            UI::{
                Shell::{
                    DefSubclassProc, ITaskbarList3, RemoveWindowSubclass, SetWindowSubclass,
                    TaskbarList,
                },
                WindowsAndMessaging::{
                    CreateIcon, DestroyIcon, HICON, RegisterWindowMessageW, WM_NCDESTROY,
                },
            },
        },
        core::{HSTRING, w},
    };

    use crate::{badge_art, desktop::window::Native};

    const SUBCLASS: usize = 1;

    thread_local! {
        /// What the UI thread's window shows, for when its button comes back.
        static CURRENT: Cell<Badge> = const { Cell::new(Badge::NONE) };
    }

    fn button_created() -> u32 {
        static MESSAGE: OnceLock<u32> = OnceLock::new();
        *MESSAGE.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarButtonCreated")) })
    }

    unsafe extern "system" fn watch(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _: usize,
        _: usize,
    ) -> LRESULT {
        if message == button_created() {
            apply(hwnd);
        } else if message == WM_NCDESTROY {
            let _ = unsafe { RemoveWindowSubclass(hwnd, Some(watch), SUBCLASS) };
        }
        unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
    }

    pub fn attach(window: Native) {
        button_created();
        if !unsafe { SetWindowSubclass(HWND(window.hwnd()), Some(watch), SUBCLASS, 0) }.as_bool() {
            eprintln!("Could not watch the taskbar button");
        }
    }

    pub fn show(window: Native, badge: Badge) {
        CURRENT.set(badge);
        apply(HWND(window.hwnd()));
    }

    fn apply(hwnd: HWND) {
        if let Err(error) = try_apply(hwnd, CURRENT.get()) {
            eprintln!("Could not set the taskbar badge: {error}");
        }
    }

    fn try_apply(hwnd: HWND, badge: Badge) -> windows::core::Result<()> {
        let taskbar: ITaskbarList3 =
            unsafe { CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER) }?;
        unsafe { taskbar.HrInit() }?;
        let Some(mut pixels) = badge_art::render_windows_badge_rgba(badge.count, badge.tone) else {
            return unsafe { taskbar.SetOverlayIcon(hwnd, HICON::default(), w!("")) };
        };
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let size = badge_art::WINDOWS_BADGE_SIZE;
        // The alpha channel decides what shows; the 1-bit mask, padded to words, stays clear.
        let mask = vec![0u8; size.div_ceil(16) * 2 * size];
        let icon = unsafe {
            CreateIcon(
                None,
                size as i32,
                size as i32,
                1,
                32,
                mask.as_ptr(),
                pixels.as_ptr(),
            )
        }?;
        // Read out by screen readers in place of the picture.
        let description = HSTRING::from(badge.count.to_string());
        let set = unsafe { taskbar.SetOverlayIcon(hwnd, icon, &description) };
        // The taskbar keeps its own copy.
        unsafe { DestroyIcon(icon) }?;
        set
    }
}
