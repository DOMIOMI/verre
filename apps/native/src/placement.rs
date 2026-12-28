//! Where the main window was and how large, kept in `state.json` with the meaning the WebView
//! shell gave it, so either build restores what the other saved. Positions are physical pixels on
//! Windows, where screens of different scales share one desktop, and logical ones elsewhere.
//! Sizes are always logical.

use gpui_kit::{App, Bounds, DisplayId, Window, WindowBounds, point, px, size};
use verre_core::{Core, home::WindowPlacement};

pub const DEFAULT_SIZE: (f64, f64) = (1280.0, 820.0);

/// How much of the strip the window is dragged by has to be on a screen, in logical pixels.
const GRIP_WIDTH: f64 = 100.0;
const GRIP_HEIGHT: f64 = 32.0;

/// A screen without its taskbar or menu bar; `scale` converts window sizes to position units.
#[derive(Clone, Copy)]
struct Screen {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    scale: f64,
}

impl Screen {
    fn holds_grip(&self, placement: &WindowPlacement) -> bool {
        let left = placement.x.max(self.x);
        let right = (placement.x + placement.width * self.scale).min(self.x + self.width);
        let grip = GRIP_HEIGHT * self.scale;
        right - left >= GRIP_WIDTH * self.scale
            && placement.y >= self.y - grip / 2.0
            && placement.y + grip <= self.y + self.height
    }

    fn fits(&self, placement: &WindowPlacement) -> bool {
        placement.width * self.scale <= self.width && placement.height * self.scale <= self.height
    }

    fn center(&self, (width, height): (f64, f64)) -> WindowPlacement {
        let width = width.min(self.width / self.scale);
        let height = height.min(self.height / self.scale);
        WindowPlacement {
            x: (self.x + (self.width - width * self.scale) / 2.0).round(),
            y: (self.y + (self.height - height * self.scale) / 2.0).round(),
            width,
            height,
            maximized: false,
        }
    }
}

/// The placement itself while one of `screens` can show it, otherwise the same window centered on
/// the screen that holds it or, when none does, on the first.
fn on_screen(placement: &WindowPlacement, screens: &[Screen]) -> Option<WindowPlacement> {
    let holder = screens.iter().find(|screen| screen.holds_grip(placement));
    if holder.is_some_and(|screen| screen.fits(placement)) {
        return Some(placement.clone());
    }
    Some(WindowPlacement {
        maximized: placement.maximized,
        ..holder
            .or(screens.first())?
            .center((placement.width, placement.height))
    })
}

/// How to open the window, and where to move it once it exists.
pub struct Restore {
    pub bounds: WindowBounds,
    pub display: Option<DisplayId>,
    /// The exact outer position, which the window options cannot express on Windows.
    position: Option<(i32, i32)>,
}

impl Restore {
    fn centered(cx: &App) -> Self {
        let window = size(px(DEFAULT_SIZE.0 as f32), px(DEFAULT_SIZE.1 as f32));
        Self {
            bounds: WindowBounds::Windowed(Bounds::centered(None, window, cx)),
            display: None,
            position: None,
        }
    }

    pub fn apply(&self, window: &Window) {
        if let Some(position) = self.position {
            platform::move_to(window, position);
        }
        // GPUI creates the window with the maximized style but shows it at its restored size.
        // Asked before the first show, hidden or not, it opens maximized.
        if cfg!(windows) && matches!(self.bounds, WindowBounds::Maximized(_)) {
            window.zoom_window();
        }
    }
}

pub fn restore(core: &Core, cx: &App) -> Restore {
    let Some(saved) = core.home.window() else {
        return Restore::centered(cx);
    };
    let screens = platform::screens(cx);
    let all: Vec<Screen> = screens.iter().map(|(screen, _)| *screen).collect();
    let Some(placement) = on_screen(&saved, &all) else {
        return Restore::centered(cx);
    };
    let (scale, display) = screens
        .iter()
        .find(|(screen, _)| screen.holds_grip(&placement))
        .map_or((1.0, None), |(screen, display)| (screen.scale, *display));
    let bounds = Bounds::new(
        point(
            px((placement.x / scale) as f32),
            px((placement.y / scale) as f32),
        ),
        size(px(placement.width as f32), px(placement.height as f32)),
    );
    Restore {
        bounds: if placement.maximized {
            WindowBounds::Maximized(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        },
        display,
        position: (cfg!(windows) && !placement.maximized)
            .then_some((placement.x as i32, placement.y as i32)),
    }
}

pub fn save(core: &Core, window: &Window, cx: &App) {
    let Some(placement) = platform::current(window, core.home.window(), cx) else {
        return;
    };
    if let Err(error) = core.home.set_window(placement) {
        eprintln!("Could not remember the window's place: {error}");
    }
}

#[cfg(windows)]
mod platform {
    use gpui_kit::{App, DisplayId, Window};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use verre_core::home::WindowPlacement;
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, RECT},
        Graphics::Gdi::{
            EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST,
            MONITORINFO, MonitorFromWindow,
        },
        UI::{
            HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI},
            WindowsAndMessaging::{
                GetClientRect, GetWindowRect, IsIconic, IsWindowVisible, IsZoomed,
                MONITORINFOF_PRIMARY, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
            },
        },
    };

    use super::{DEFAULT_SIZE, Screen, on_screen};

    fn hwnd(window: &Window) -> Option<HWND> {
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
            _ => None,
        }
    }

    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        list: LPARAM,
    ) -> windows_sys::core::BOOL {
        let list = unsafe { &mut *(list as *mut Vec<HMONITOR>) };
        list.push(monitor);
        1
    }

    /// The work area and monitor rectangle of one monitor, and whether it is primary.
    fn monitor(handle: HMONITOR) -> Option<(Screen, RECT, bool)> {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..unsafe { std::mem::zeroed() }
        };
        if unsafe { GetMonitorInfoW(handle, &mut info) } == 0 {
            return None;
        }
        let (mut dpi_x, mut dpi_y) = (96, 96);
        unsafe { GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
        let work = info.rcWork;
        let screen = Screen {
            x: f64::from(work.left),
            y: f64::from(work.top),
            width: f64::from(work.right - work.left),
            height: f64::from(work.bottom - work.top),
            scale: f64::from(dpi_x) / 96.0,
        };
        Some((
            screen,
            info.rcMonitor,
            info.dwFlags & MONITORINFOF_PRIMARY != 0,
        ))
    }

    /// Screens with the primary one first, each with the GPUI display it is.
    pub(super) fn screens(cx: &App) -> Vec<(Screen, Option<DisplayId>)> {
        let mut handles: Vec<HMONITOR> = Vec::new();
        unsafe {
            EnumDisplayMonitors(
                std::ptr::null_mut(),
                std::ptr::null(),
                Some(collect),
                &mut handles as *mut _ as LPARAM,
            )
        };
        let mut monitors: Vec<_> = handles.into_iter().filter_map(monitor).collect();
        monitors.sort_by_key(|(_, _, primary)| !primary);
        let displays = cx.displays();
        monitors
            .into_iter()
            .map(|(screen, rect, _)| {
                let display = displays.iter().find(|display| {
                    let origin = display.bounds().origin;
                    let x = f64::from(f32::from(origin.x)) * screen.scale;
                    let y = f64::from(f32::from(origin.y)) * screen.scale;
                    (x - f64::from(rect.left)).abs() < 2.0 && (y - f64::from(rect.top)).abs() < 2.0
                });
                (screen, display.map(|display| display.id()))
            })
            .collect()
    }

    pub(super) fn move_to(window: &Window, (x, y): (i32, i32)) {
        if let Some(hwnd) = hwnd(window) {
            unsafe {
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    x,
                    y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                )
            };
        }
    }

    /// Where the window is, or for a maximized one where it goes when it is restored. Nothing
    /// while it is minimized or full screen, which it does not come back as.
    pub(super) fn current(
        window: &Window,
        previous: Option<WindowPlacement>,
        _: &App,
    ) -> Option<WindowPlacement> {
        let hwnd = hwnd(window)?;
        // A window hidden to the tray, or not yet shown, has not been moved by anyone, and one
        // waiting to open maximized is not maximized yet.
        if window.is_fullscreen() || unsafe { IsIconic(hwnd) != 0 || IsWindowVisible(hwnd) == 0 } {
            return None;
        }
        if unsafe { IsZoomed(hwnd) } != 0 {
            let handle = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
            let (screen, _, _) = monitor(handle)?;
            let restored = match previous {
                Some(previous) => on_screen(&previous, &[screen])?,
                None => screen.center(DEFAULT_SIZE),
            };
            return Some(WindowPlacement {
                maximized: true,
                ..restored
            });
        }
        let mut outer: RECT = unsafe { std::mem::zeroed() };
        let mut client: RECT = unsafe { std::mem::zeroed() };
        if unsafe { GetWindowRect(hwnd, &mut outer) } == 0
            || unsafe { GetClientRect(hwnd, &mut client) } == 0
        {
            return None;
        }
        let scale = f64::from(unsafe { GetDpiForWindow(hwnd) }.max(96)) / 96.0;
        Some(WindowPlacement {
            x: f64::from(outer.left),
            y: f64::from(outer.top),
            width: f64::from(client.right - client.left) / scale,
            height: f64::from(client.bottom - client.top) / scale,
            maximized: false,
        })
    }
}

#[cfg(not(windows))]
mod platform {
    use gpui_kit::{App, DisplayId, Window, WindowBounds};
    use verre_core::home::WindowPlacement;

    use super::Screen;

    pub(super) fn screens(cx: &App) -> Vec<(Screen, Option<DisplayId>)> {
        let primary = cx.primary_display().map(|display| display.id());
        let mut displays = cx.displays();
        displays.sort_by_key(|display| Some(display.id()) != primary);
        displays
            .iter()
            .map(|display| {
                let bounds = display.visible_bounds();
                let screen = Screen {
                    x: f64::from(f32::from(bounds.origin.x)),
                    y: f64::from(f32::from(bounds.origin.y)),
                    width: f64::from(f32::from(bounds.size.width)),
                    height: f64::from(f32::from(bounds.size.height)),
                    scale: 1.0,
                };
                (screen, Some(display.id()))
            })
            .collect()
    }

    pub(super) fn move_to(_: &Window, _: (i32, i32)) {}

    pub(super) fn current(
        window: &Window,
        _: Option<WindowPlacement>,
        _: &App,
    ) -> Option<WindowPlacement> {
        let (bounds, maximized) = match window.window_bounds() {
            WindowBounds::Windowed(bounds) => (bounds, false),
            WindowBounds::Maximized(bounds) => (bounds, true),
            WindowBounds::Fullscreen(_) => return None,
        };
        Some(WindowPlacement {
            x: f64::from(f32::from(bounds.origin.x)),
            y: f64::from(f32::from(bounds.origin.y)),
            width: f64::from(f32::from(bounds.size.width)),
            height: f64::from(f32::from(bounds.size.height)),
            maximized,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRIMARY: Screen = Screen {
        x: 0.0,
        y: 0.0,
        width: 1920.0,
        height: 1032.0,
        scale: 1.0,
    };
    const LEFT: Screen = Screen {
        x: -2560.0,
        y: 0.0,
        width: 2560.0,
        height: 1528.0,
        scale: 1.5,
    };

    fn at(x: f64, y: f64, width: f64, height: f64) -> WindowPlacement {
        WindowPlacement {
            x,
            y,
            width,
            height,
            maximized: false,
        }
    }

    #[test]
    fn a_window_that_can_be_reached_stays_where_it_was() {
        for placement in [
            at(300.0, 100.0, 1280.0, 820.0),
            at(-2400.0, 60.0, 1500.0, 900.0),
            // Half of the screen, with the invisible resize border outside it.
            at(-7.0, 0.0, 960.0, 1024.0),
            // Across both screens, and partly below the screen.
            at(-400.0, 200.0, 1280.0, 820.0),
            at(1700.0, 900.0, 1280.0, 820.0),
        ] {
            assert_eq!(
                on_screen(&placement, &[PRIMARY, LEFT]),
                Some(placement.clone())
            );
        }
    }

    #[test]
    fn a_window_out_of_reach_is_centered_on_the_first_screen() {
        let centered = at(320.0, 106.0, 1280.0, 820.0);
        for (x, y) in [
            (-2400.0, 60.0),
            (1850.0, 100.0),
            (300.0, 1010.0),
            (300.0, -200.0),
        ] {
            assert_eq!(
                on_screen(&at(x, y, 1280.0, 820.0), &[PRIMARY]),
                Some(centered.clone())
            );
        }
        assert_eq!(on_screen(&centered, &[]), None);
    }

    #[test]
    fn a_window_larger_than_its_screen_shrinks_to_it() {
        assert_eq!(
            on_screen(&at(20.0, 20.0, 2400.0, 1300.0), &[LEFT, PRIMARY]),
            Some(at(0.0, 0.0, 1920.0, 1032.0))
        );
        let maximized = WindowPlacement {
            maximized: true,
            ..at(-2500.0, 20.0, 2000.0, 1000.0)
        };
        let shrunk = on_screen(&maximized, &[PRIMARY, LEFT]).unwrap();
        assert!(shrunk.maximized);
        assert_eq!((shrunk.x, shrunk.y), (-2560.0, 14.0));
        assert_eq!((shrunk.width.round(), shrunk.height), (1707.0, 1000.0));
    }
}
