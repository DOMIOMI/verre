//! Drives one app window for scripts/bench/gui.ps1: launches it in a kill-on-close job, watches it
//! through Windows.Graphics.Capture (every frame DWM composes, occluded or not) and posts window
//! messages to it, so no build needs a test hook. One command per stdin line, one JSON per answer.

use std::io::{BufRead, Write};
use std::os::windows::io::AsRawHandle;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use windows::core::{factory, Interface, BOOL};
use windows::Foundation::TimeSpan;
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{HANDLE, HMODULE, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Fewer changed pixels than this is a blinking caret or nothing.
const CHANGE: usize = 60;
/// A narrow letter and the caret that moves past it; a blink alone changes less.
const TYPED: usize = 40;

fn now_us() -> i64 {
    let (mut count, mut frequency) = (0i64, 0i64);
    unsafe {
        let _ = QueryPerformanceCounter(&mut count);
        let _ = QueryPerformanceFrequency(&mut frequency);
    }
    (count as i128 * 1_000_000 / frequency as i128) as i64
}

struct Image {
    width: usize,
    height: usize,
    data: Vec<u8>,
}

impl Image {
    /// Pixels inside `region` (frame coordinates) that differ by more than a rounding step.
    fn changed(&self, other: &Image, region: [usize; 4]) -> usize {
        if self.width != other.width || self.height != other.height {
            return usize::MAX;
        }
        let [x0, y0, x1, y1] = region;
        let (x1, y1) = (x1.min(self.width), y1.min(self.height));
        let mut count = 0;
        for y in y0.min(y1)..y1 {
            let start = (y * self.width + x0.min(x1)) * 4;
            let end = (y * self.width + x1) * 4;
            let (a, b) = (&self.data[start..end], &other.data[start..end]);
            if a == b {
                continue;
            }
            count += a
                .chunks_exact(4)
                .zip(b.chunks_exact(4))
                .filter(|(a, b)| (0..3).any(|i| a[i].abs_diff(b[i]) > 16))
                .count();
        }
        count
    }

    fn save(&self, path: &str) -> std::io::Result<()> {
        let size = self.data.len() as u32;
        let mut out = Vec::with_capacity(54 + self.data.len());
        out.extend_from_slice(b"BM");
        for value in [54 + size, 0, 54, 40, self.width as u32] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        out.extend_from_slice(&(-(self.height as i32)).to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        for value in [0u32, size, 0, 0, 0, 0] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        out.extend_from_slice(&self.data);
        std::fs::write(path, out)
    }

    fn load(path: &str) -> std::io::Result<Image> {
        let bytes = std::fs::read(path)?;
        let at = |i: usize| i32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
        Ok(Image {
            width: at(18) as usize,
            height: at(22).unsigned_abs() as usize,
            data: bytes[54..].to_vec(),
        })
    }
}

#[derive(Clone, Copy)]
struct Frame {
    /// The time DWM composed it, on the QueryPerformanceCounter clock.
    at: i64,
    changed: usize,
    changed_in_region: usize,
    /// Share of pixels that differ from the reference image.
    off_reference: f64,
}

#[derive(Default)]
struct Capture {
    last: Option<Image>,
    frames: Vec<Frame>,
    reference: Option<Image>,
    region: [usize; 4],
}

struct App {
    child: Child,
    job: HANDLE,
    launched: i64,
    window: HWND,
    mark: i64,
    capture: Arc<Mutex<Capture>>,
    stop: Arc<AtomicBool>,
}

fn launch(exe: &str, arguments: &[&str], capture: Arc<Mutex<Capture>>) -> App {
    unsafe {
        let job = CreateJobObjectW(None, None).expect("job");
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &limits as *const _ as *const _,
            std::mem::size_of_val(&limits) as u32,
        )
        .expect("job limits");
        let launched = now_us();
        let child = Command::new(exe)
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("launch");
        AssignProcessToJobObject(job, HANDLE(child.as_raw_handle())).expect("assign");
        App {
            child,
            job,
            launched,
            window: HWND::default(),
            mark: launched,
            capture,
            stop: Arc::default(),
        }
    }
}

struct Search {
    pid: u32,
    found: HWND,
}

unsafe extern "system" fn visible_window(window: HWND, state: LPARAM) -> BOOL {
    let search = &mut *(state.0 as *mut Search);
    let mut pid = 0;
    GetWindowThreadProcessId(window, Some(&mut pid));
    let mut rect = RECT::default();
    if pid == search.pid
        && IsWindowVisible(window).as_bool()
        && GetWindowRect(window, &mut rect).is_ok()
        && rect.right - rect.left > 400
    {
        search.found = window;
        return false.into();
    }
    true.into()
}

unsafe extern "system" fn web_view(window: HWND, state: LPARAM) -> BOOL {
    let mut class = [0u16; 64];
    let length = GetClassNameW(window, &mut class) as usize;
    if String::from_utf16_lossy(&class[..length]) == "Chrome_RenderWidgetHostHWND" {
        *(state.0 as *mut HWND) = window;
        return false.into();
    }
    true.into()
}

/// Where input goes: the page's window inside a WebView shell, the window itself otherwise.
fn input_target(window: HWND) -> HWND {
    let mut found = HWND::default();
    unsafe {
        let _ = EnumChildWindows(Some(window), Some(web_view), LPARAM(&mut found as *mut _ as isize));
    }
    if found.is_invalid() {
        window
    } else {
        found
    }
}

fn frame_origin(window: HWND) -> (POINT, RECT) {
    let mut bounds = RECT::default();
    let mut client = POINT::default();
    unsafe {
        let _ = DwmGetWindowAttribute(
            window,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut bounds as *mut _ as *mut _,
            std::mem::size_of::<RECT>() as u32,
        );
        let _ = ClientToScreen(window, &mut client);
    }
    (client, bounds)
}

fn capture_thread(window: isize, capture: Arc<Mutex<Capture>>, stop: Arc<AtomicBool>) -> windows::core::Result<()> {
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
        let mut device = None;
        let mut context = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
        let (device, context) = (device.unwrap(), context.unwrap());
        let dxgi: IDXGIDevice = device.cast()?;
        let direct3d: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?.cast()?;
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let item: GraphicsCaptureItem = interop.CreateForWindow(HWND(window as *mut _))?;
        let mut size = item.Size()?;
        let format = DirectXPixelFormat::B8G8R8A8UIntNormalized;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&direct3d, format, 4, size)?;
        let session = pool.CreateCaptureSession(&item)?;
        let _ = session.SetIsCursorCaptureEnabled(false);
        let _ = session.SetIsBorderRequired(false);
        // Without this a recent Windows delivers at most 60 frames a second.
        let _ = session.SetMinUpdateInterval(TimeSpan { Duration: 10_000 });
        session.StartCapture()?;
        let mut staging: Option<(ID3D11Texture2D, u32, u32)> = None;
        while !stop.load(Ordering::Relaxed) {
            let Ok(frame) = pool.TryGetNextFrame() else {
                thread::sleep(Duration::from_millis(1));
                continue;
            };
            let content = frame.ContentSize()?;
            if content.Width != size.Width || content.Height != size.Height {
                size = content;
                drop(frame);
                pool.Recreate(&direct3d, format, 4, size)?;
                continue;
            }
            let at = frame.SystemRelativeTime()?.Duration / 10;
            let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
            let texture: ID3D11Texture2D = access.GetInterface()?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut desc);
            if staging.as_ref().is_none_or(|s| s.1 != desc.Width || s.2 != desc.Height) {
                let mut copy = desc;
                copy.Usage = D3D11_USAGE_STAGING;
                copy.BindFlags = 0;
                copy.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                copy.MiscFlags = 0;
                let mut created = None;
                device.CreateTexture2D(&copy, None, Some(&mut created))?;
                staging = Some((created.unwrap(), desc.Width, desc.Height));
            }
            let target = &staging.as_ref().unwrap().0;
            context.CopyResource(target, &texture);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            context.Map(target, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let (width, height) = (desc.Width as usize, desc.Height as usize);
            let mut data = vec![0u8; width * height * 4];
            for y in 0..height {
                std::ptr::copy_nonoverlapping(
                    (mapped.pData as *const u8).add(y * mapped.RowPitch as usize),
                    data.as_mut_ptr().add(y * width * 4),
                    width * 4,
                );
            }
            context.Unmap(target, 0);
            drop(frame);
            let image = Image { width, height, data };
            let mut capture = capture.lock().unwrap();
            let all = [0, 0, width, height];
            let (changed, changed_in_region) = match &capture.last {
                Some(last) => (image.changed(last, all), image.changed(last, capture.region)),
                None => (usize::MAX, usize::MAX),
            };
            let off_reference = match &capture.reference {
                Some(reference) => {
                    image.changed(reference, all).min(width * height) as f64 / (width * height) as f64
                }
                None => 1.0,
            };
            capture.frames.push(Frame { at, changed, changed_in_region, off_reference });
            capture.last = Some(image);
        }
        let _ = session.Close();
        let _ = pool.Close();
    }
    Ok(())
}

fn percentile(sorted: &[f64], share: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    sorted[((sorted.len() - 1) as f64 * share).round() as usize]
}

fn lparam(x: i32, y: i32) -> LPARAM {
    LPARAM((((y & 0xffff) << 16) | (x & 0xffff)) as isize)
}

/// Client coordinates of the top-level window, as the target's client and screen coordinates.
fn points(window: HWND, target: HWND, x: i32, y: i32) -> (LPARAM, LPARAM) {
    let mut screen = POINT { x, y };
    unsafe {
        let _ = ClientToScreen(window, &mut screen);
    }
    let mut local = screen;
    unsafe {
        let _ = ScreenToClient(target, &mut local);
    }
    (lparam(local.x, local.y), lparam(screen.x, screen.y))
}

/// A WebView and GPUI both ask to be told when the cursor leaves, and Windows answers at once when it
/// was never over the window, so hover-only controls need the real cursor there.
fn hover(window: HWND, x: i32, y: i32) {
    let mut screen = POINT { x, y };
    unsafe {
        let _ = ClientToScreen(window, &mut screen);
        let _ = SetCursorPos(screen.x, screen.y);
    }
    thread::sleep(Duration::from_millis(100));
}

fn post(target: HWND, message: u32, wparam: usize, lparam: LPARAM) {
    unsafe {
        let _ = PostMessageW(Some(target), message, WPARAM(wparam), lparam);
    }
}

impl App {
    fn since_mark(&self, at: i64) -> f64 {
        (at - self.mark) as f64 / 1000.0
    }

    /// Waits until no frame has changed for `quiet`, returning the last change since the mark.
    fn settle(&self, quiet: i64, timeout: i64) -> String {
        let started = now_us();
        loop {
            thread::sleep(Duration::from_millis(20));
            let last = {
                let capture = self.capture.lock().unwrap();
                capture.frames.iter().rev().find(|f| f.changed > CHANGE).map(|f| f.at)
            };
            let now = now_us();
            let settled = last.is_some_and(|at| now - at.max(started) >= quiet * 1000);
            if settled || now - started > timeout * 1000 {
                let last = last.map_or(-1.0, |at| self.since_mark(at).max(0.0));
                return format!("{{\"settled\":{settled},\"lastChangeMs\":{last:.1}}}");
            }
        }
    }

    fn command(&mut self, words: &[&str], rest: &str) -> String {
        let number = |i: usize| words.get(i).and_then(|w| w.parse::<i64>().ok()).unwrap_or(0);
        match words[0] {
            "window" => {
                let deadline = Instant::now() + Duration::from_millis(number(1) as u64);
                let mut search = Search { pid: self.child.id(), found: HWND::default() };
                while search.found.is_invalid() && Instant::now() < deadline {
                    unsafe {
                        let _ = EnumWindows(Some(visible_window), LPARAM(&mut search as *mut _ as isize));
                    }
                    if search.found.is_invalid() {
                        thread::sleep(Duration::from_millis(1));
                    }
                }
                if search.found.is_invalid() {
                    return "{\"error\":\"no window\"}".into();
                }
                let shown = now_us();
                self.window = search.found;
                let (window, capture, stop) = (self.window.0 as isize, self.capture.clone(), self.stop.clone());
                thread::spawn(move || {
                    if let Err(error) = capture_thread(window, capture, stop) {
                        eprintln!("capture: {error}");
                    }
                });
                // Covered, a WebView stops painting; above everything, no build is covered.
                unsafe {
                    let _ = SetWindowPos(self.window, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
                let (client, bounds) = frame_origin(self.window);
                let mut inner = RECT::default();
                unsafe {
                    let _ = GetClientRect(self.window, &mut inner);
                }
                let dpi = unsafe { GetDpiForWindow(self.window) };
                format!(
                    "{{\"ms\":{:.1},\"clientWidth\":{},\"clientHeight\":{},\"offsetX\":{},\"offsetY\":{},\"dpi\":{dpi}}}",
                    (shown - self.launched) as f64 / 1000.0,
                    inner.right,
                    inner.bottom,
                    client.x - bounds.left,
                    client.y - bounds.top,
                )
            }
            "mark" => {
                self.mark = now_us();
                "{}".into()
            }
            // The first frame since the mark that looks like the reference, within `share`.
            "await-ref" => {
                let (deadline, share) = (now_us() + number(1) * 1000, number(2) as f64 / 10_000.0);
                loop {
                    let found = {
                        let capture = self.capture.lock().unwrap();
                        capture.frames.iter().find(|f| f.at >= self.mark && f.off_reference <= share).map(|f| f.at)
                    };
                    if let Some(at) = found {
                        return format!("{{\"ms\":{:.1}}}", self.since_mark(at));
                    }
                    if now_us() > deadline {
                        let capture = self.capture.lock().unwrap();
                        let best = capture.frames.last().map_or(1.0, |f| f.off_reference);
                        return format!("{{\"error\":\"no match\",\"offReference\":{best:.4}}}");
                    }
                    thread::sleep(Duration::from_millis(5));
                }
            }
            "settle" => self.settle(number(1), number(2)),
            // How many pixels in a box of the client area stand out from its top left one.
            "ink" => {
                let (client, bounds) = frame_origin(self.window);
                let (dx, dy) = ((client.x - bounds.left) as i64, (client.y - bounds.top) as i64);
                let capture = self.capture.lock().unwrap();
                let Some(image) = &capture.last else { return "{\"error\":\"no frame\"}".into() };
                let pixel = |x: i64, y: i64| {
                    let at = (y as usize * image.width + x as usize) * 4;
                    &image.data[at..at + 3]
                };
                let background = pixel(number(1) + dx, number(2) + dy);
                let count = (number(2)..number(4))
                    .flat_map(|y| (number(1)..number(3)).map(move |x| (x + dx, y + dy)))
                    .filter(|&(x, y)| pixel(x, y).iter().zip(background).any(|(a, b)| a.abs_diff(*b) > 40))
                    .count();
                format!("{{\"pixels\":{count}}}")
            }
            "shot" => {
                let capture = self.capture.lock().unwrap();
                match &capture.last {
                    Some(image) => {
                        image.save(rest).expect("save");
                        format!("{{\"width\":{},\"height\":{}}}", image.width, image.height)
                    }
                    None => "{\"error\":\"no frame\"}".into(),
                }
            }
            "click" => {
                let target = input_target(self.window);
                let (local, _) = points(self.window, target, number(1) as i32, number(2) as i32);
                hover(self.window, number(1) as i32, number(2) as i32);
                post(target, WM_MOUSEMOVE, 0, local);
                thread::sleep(Duration::from_millis(100));
                self.mark = now_us();
                post(target, WM_LBUTTONDOWN, 1, local);
                post(target, WM_LBUTTONUP, 0, local);
                "{}".into()
            }
            // wheel x y delta count intervalMs: scrolls at a fixed rate and counts changed frames.
            "wheel" => {
                let target = input_target(self.window);
                let (local, screen) = points(self.window, target, number(1) as i32, number(2) as i32);
                let (delta, count, interval) = (number(3), number(4), number(5));
                hover(self.window, number(1) as i32, number(2) as i32);
                post(target, WM_MOUSEMOVE, 0, local);
                thread::sleep(Duration::from_millis(100));
                let start = now_us();
                for i in 0..count {
                    let due = start + i * interval * 1000;
                    while now_us() < due {
                        thread::sleep(Duration::from_micros(500));
                    }
                    post(target, WM_MOUSEWHEEL, ((delta as u32) << 16) as usize, screen);
                }
                let sent = now_us() + interval * 1000;
                thread::sleep(Duration::from_millis(400));
                let capture = self.capture.lock().unwrap();
                let changed: Vec<i64> = capture
                    .frames
                    .iter()
                    .filter(|f| f.at >= start && f.at <= sent && f.changed > CHANGE)
                    .map(|f| f.at)
                    .collect();
                let mut gaps: Vec<f64> = changed.windows(2).map(|w| (w[1] - w[0]) as f64 / 1000.0).collect();
                gaps.sort_by(f64::total_cmp);
                let first = changed.first().map_or(-1.0, |at| (at - start) as f64 / 1000.0);
                format!(
                    "{{\"inputs\":{count},\"seconds\":{:.3},\"frames\":{},\"firstFrameMs\":{first:.1},\"gapP50Ms\":{:.2},\"gapP95Ms\":{:.2},\"gapMaxMs\":{:.2}}}",
                    (sent - start) as f64 / 1e6,
                    changed.len(),
                    percentile(&gaps, 0.5),
                    percentile(&gaps, 0.95),
                    percentile(&gaps, 1.0),
                )
            }
            // type x0 y0 x1 y1 text: per character, post to first changed frame inside the box.
            "type" => {
                let (client, bounds) = frame_origin(self.window);
                let (dx, dy) = ((client.x - bounds.left) as i64, (client.y - bounds.top) as i64);
                self.capture.lock().unwrap().region = [
                    (number(1) + dx) as usize,
                    (number(2) + dy) as usize,
                    (number(3) + dx) as usize,
                    (number(4) + dy) as usize,
                ];
                let target = input_target(self.window);
                let mut latencies = Vec::new();
                let mut missed = 0;
                for character in words[5..].join(" ").chars() {
                    thread::sleep(Duration::from_millis(250));
                    let sent = now_us();
                    post(target, WM_CHAR, character as usize, LPARAM(1));
                    loop {
                        thread::sleep(Duration::from_millis(2));
                        let found = {
                            let capture = self.capture.lock().unwrap();
                            capture.frames.iter().find(|f| f.at >= sent && f.changed_in_region > TYPED).map(|f| f.at)
                        };
                        if let Some(at) = found {
                            latencies.push((at - sent) as f64 / 1000.0);
                            break;
                        }
                        if now_us() - sent > 1_000_000 {
                            missed += 1;
                            break;
                        }
                    }
                }
                let list: Vec<String> = latencies.iter().map(|v| format!("{v:.1}")).collect();
                format!("{{\"latenciesMs\":[{}],\"missed\":{missed}}}", list.join(","))
            }
            // Every frame since the mark: time, pixels changed, share unlike the reference.
            "frames" => {
                let capture = self.capture.lock().unwrap();
                let mut lines = String::from("ms,changed,offReference\n");
                for frame in capture.frames.iter().filter(|f| f.at >= self.mark) {
                    lines += &format!("{:.1},{},{:.4}\n", self.since_mark(frame.at), frame.changed, frame.off_reference);
                }
                std::fs::write(rest, lines).expect("write");
                "{}".into()
            }
            "pid" => format!("{{\"pid\":{}}}", self.child.id()),
            other => format!("{{\"error\":\"unknown command {other}\"}}"),
        }
    }
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
    let capture: Arc<Mutex<Capture>> = Arc::default();
    let mut app: Option<App> = None;
    let mut out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("stdin");
        let words: Vec<&str> = line.split_whitespace().collect();
        let Some(&verb) = words.first() else { continue };
        let rest = line[verb.len()..].trim();
        let answer = match verb {
            "quit" => break,
            "ref" => {
                capture.lock().unwrap().reference = Some(Image::load(rest).expect("reference"));
                "{}".into()
            }
            "launch" => {
                app = Some(launch(rest, &[], capture.clone()));
                format!("{{\"pid\":{}}}", app.as_ref().unwrap().child.id())
            }
            _ => match app.as_mut() {
                Some(app) => app.command(&words, rest),
                None => "{\"error\":\"nothing launched\"}".into(),
            },
        };
        writeln!(out, "{answer}").and_then(|_| out.flush()).expect("stdout");
    }
    if let Some(mut app) = app {
        app.stop.store(true, Ordering::Relaxed);
        unsafe {
            let _ = TerminateJobObject(app.job, 1);
        }
        let _ = app.child.wait();
    }
}
