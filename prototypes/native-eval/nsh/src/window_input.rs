//! Pointer input for NSH's own window, posted to it from inside the app.
//! Nothing is injected into the desktop: the user's mouse and keyboard are
//! untouched.

use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, POINT, WPARAM},
    Graphics::Gdi::ClientToScreen,
    UI::{
        HiDpi::GetDpiForWindow,
        WindowsAndMessaging::{
            EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW,
            WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
        },
    },
};

const MK_LBUTTON: WPARAM = 0x0001;

pub fn window() -> Option<HWND> {
    unsafe extern "system" fn visit(hwnd: HWND, out: LPARAM) -> i32 {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid == std::process::id() && unsafe { IsWindowVisible(hwnd) } != 0 {
            let mut title = [0u16; 64];
            let len = unsafe { GetWindowTextW(hwnd, title.as_mut_ptr(), 64) };
            if String::from_utf16_lossy(&title[..len as usize]).starts_with("Verre eval") {
                unsafe { *(out as *mut HWND) = hwnd };
                return 0;
            }
        }
        1
    }
    let mut found: HWND = std::ptr::null_mut();
    unsafe { EnumWindows(Some(visit), &mut found as *mut HWND as LPARAM) };
    (!found.is_null()).then_some(found)
}

fn scale(hwnd: HWND) -> f32 {
    unsafe { GetDpiForWindow(hwnd) as f32 / 96.0 }
}

fn pack(x: i32, y: i32) -> LPARAM {
    ((x as u16 as u32) | ((y as u16 as u32) << 16)) as i32 as LPARAM
}

fn post(hwnd: HWND, msg: u32, wparam: WPARAM, (x, y): (f32, f32)) {
    let s = scale(hwnd);
    unsafe {
        PostMessageW(
            hwnd,
            msg,
            wparam,
            pack((x * s).round() as i32, (y * s).round() as i32),
        )
    };
}

pub fn down(hwnd: HWND, at: (f32, f32)) {
    post(hwnd, WM_MOUSEMOVE, 0, at);
    post(hwnd, WM_LBUTTONDOWN, MK_LBUTTON, at);
}

pub fn drag(hwnd: HWND, at: (f32, f32)) {
    post(hwnd, WM_MOUSEMOVE, MK_LBUTTON, at);
}

/// A drag in steps, as a moving mouse reports it.
pub fn glide(hwnd: HWND, from: (f32, f32), to: (f32, f32)) {
    for i in 1..=12 {
        let t = i as f32 / 12.0;
        drag(
            hwnd,
            (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t),
        );
    }
}

pub fn up(hwnd: HWND, at: (f32, f32)) {
    post(hwnd, WM_LBUTTONUP, 0, at);
}

/// Wheel notches over `at` (client points); positive scrolls towards the top.
pub fn wheel(hwnd: HWND, at: (f32, f32), notches: i16, button_down: bool) {
    let s = scale(hwnd);
    let mut p = POINT {
        x: (at.0 * s) as i32,
        y: (at.1 * s) as i32,
    };
    unsafe { ClientToScreen(hwnd, &mut p) };
    let keys = if button_down { MK_LBUTTON } else { 0 };
    let delta = (notches.saturating_mul(120)) as u16 as WPARAM;
    unsafe { PostMessageW(hwnd, WM_MOUSEWHEEL, (delta << 16) | keys, pack(p.x, p.y)) };
}
