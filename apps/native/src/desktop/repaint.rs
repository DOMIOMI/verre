//! While Windows changes its colours it holds back `WM_PAINT` for up to a quarter of a second,
//! and GPUI draws only from `WM_PAINT`, so scrolling and typing stall. A wallpaper slideshow with
//! automatic accent colour does that at every picture. Sent messages still arrive, so meanwhile a
//! thread sends one per frame and the window answers each by painting.

use std::{
    cell::RefCell,
    sync::mpsc::{self, Sender},
    thread,
    time::{Duration, Instant},
};

use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            SendMessageW, SendNotifyMessageW, WM_APP, WM_DWMCOLORIZATIONCOLORCHANGED, WM_NCDESTROY,
            WM_PAINT, WM_SETTINGCHANGE,
        },
    },
};

use super::window::Native;

const SUBCLASS: usize = 2;
const REPAINT: u32 = WM_APP + 0x5652;
/// Longer than the longest hold measured, 310 ms.
const HELD: Duration = Duration::from_millis(400);
const FRAME: Duration = Duration::from_millis(8);

thread_local! {
    /// Wakes the window's painting thread, which otherwise sleeps. It is made beforehand: a thread
    /// started during the change would itself be held.
    static PAINTER: RefCell<Option<Sender<()>>> = const { RefCell::new(None) };
}

fn painter(window: isize) -> Option<Sender<()>> {
    let (wake, woken) = mpsc::channel::<()>();
    thread::Builder::new()
        .name("repaint".into())
        .spawn(move || {
            while woken.recv().is_ok() {
                let mut since = Instant::now();
                while since.elapsed() < HELD {
                    if woken.try_recv().is_ok() {
                        since = Instant::now();
                    }
                    let window = HWND(window as *mut std::ffi::c_void);
                    // A window that is gone refuses the message, which ends the run.
                    if unsafe { SendNotifyMessageW(window, REPAINT, WPARAM(0), LPARAM(0)) }.is_err()
                    {
                        break;
                    }
                    thread::sleep(FRAME);
                }
            }
        })
        .ok()
        .map(|_| wake)
}

fn paint_for_a_while() {
    PAINTER.with_borrow(|painter| {
        if let Some(painter) = painter {
            let _ = painter.send(());
        }
    });
}

/// Whether a `WM_SETTINGCHANGE` announces new colours.
fn new_colours(lparam: LPARAM) -> bool {
    let name = lparam.0 as *const u16;
    !name.is_null()
        && "ImmersiveColorSet\0"
            .encode_utf16()
            .enumerate()
            // The terminator is compared too, so a shorter name stops before its end is passed.
            .all(|(at, unit)| unsafe { *name.add(at) } == unit)
}

unsafe extern "system" fn watch(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    match message {
        WM_DWMCOLORIZATIONCOLORCHANGED => paint_for_a_while(),
        WM_SETTINGCHANGE if wparam.0 == 0 && new_colours(lparam) => paint_for_a_while(),
        REPAINT => {
            unsafe { SendMessageW(hwnd, WM_PAINT, None, None) };
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            PAINTER.take();
            let _ = unsafe { RemoveWindowSubclass(hwnd, Some(watch), SUBCLASS) };
        }
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

pub fn attach(window: Native) {
    PAINTER.set(painter(window.hwnd() as isize));
    if !unsafe { SetWindowSubclass(HWND(window.hwnd()), Some(watch), SUBCLASS, 0) }.as_bool() {
        eprintln!("Could not watch for colour changes");
    }
}
