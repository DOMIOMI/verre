//! One installed app at a time: a second launch hands its arguments to the first and exits. The
//! names and the message are those of the WebView shell, so old and new builds find each other.

use tokio::sync::mpsc;

/// The arguments of each later launch, as the running app receives them.
pub type Launches = mpsc::UnboundedReceiver<Vec<String>>;

pub enum Claim {
    /// This process is the app; later launches arrive on the channel.
    Primary(Launches),
    /// The running app took over; this process should exit.
    Forwarded,
}

pub fn claim() -> Claim {
    let (sender, receiver) = mpsc::unbounded_channel();
    // A side-by-side copy runs on its own.
    if crate::instance::tag().is_some() || platform::claim(sender) {
        Claim::Primary(receiver)
    } else {
        Claim::Forwarded
    }
}

#[cfg(windows)]
mod platform {
    use std::{sync::OnceLock, time::Duration};

    use tokio::sync::mpsc;
    use windows_sys::Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, WPARAM},
        System::{
            DataExchange::COPYDATASTRUCT, LibraryLoader::GetModuleHandleW, Threading::CreateMutexW,
        },
        UI::WindowsAndMessaging::{
            AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DispatchMessageW,
            FindWindowW, GetMessageW, GetWindowThreadProcessId, MSG, RegisterClassExW, SMTO_NORMAL,
            SendMessageTimeoutW, TranslateMessage, WM_COPYDATA, WNDCLASSEXW, WS_EX_NOACTIVATE,
            WS_EX_TOOLWINDOW, WS_OVERLAPPED,
        },
    };

    const CLASS: &str = concat!(env!("VERRE_APP_ID"), "-sic");
    const WINDOW: &str = concat!(env!("VERRE_APP_ID"), "-siw");
    const MUTEX: &str = concat!(env!("VERRE_APP_ID"), "-sim");
    /// Cwd and arguments separated by NUL.
    const DATA_NUL: usize = 1543;
    /// The older payload, joined by `|`.
    const DATA_PIPE: usize = 1542;

    static LAUNCHES: OnceLock<mpsc::UnboundedSender<Vec<String>>> = OnceLock::new();

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    pub(super) fn claim(sender: mpsc::UnboundedSender<Vec<String>>) -> bool {
        // The handle is kept for the life of the process, which releases it.
        let mutex = unsafe { CreateMutexW(std::ptr::null(), 1, wide(MUTEX).as_ptr()) };
        if !mutex.is_null() && unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            forward();
            return false;
        }
        let _ = LAUNCHES.set(sender);
        std::thread::Builder::new()
            .name("single-instance".into())
            .stack_size(128 * 1024)
            .spawn(listen)
            .ok();
        true
    }

    fn forward() {
        let (class, window) = (wide(CLASS), wide(WINDOW));
        let mut target = std::ptr::null_mut();
        // A first instance that just started publishes the mutex before its window.
        for _ in 0..40 {
            target = unsafe { FindWindowW(class.as_ptr(), window.as_ptr()) };
            if !target.is_null() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if target.is_null() {
            return;
        }
        let mut process = 0;
        unsafe { GetWindowThreadProcessId(target, &mut process) };
        if process != 0 {
            // Only this process may bring a window forward now; hand that right over.
            unsafe { AllowSetForegroundWindow(process) };
        }
        let mut data = std::env::current_dir()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        for arg in std::env::args_os() {
            data.push('\0');
            data.push_str(&arg.to_string_lossy());
        }
        let message = COPYDATASTRUCT {
            dwData: DATA_NUL,
            cbData: data.len() as u32,
            lpData: data.as_ptr() as *mut _,
        };
        unsafe {
            SendMessageTimeoutW(
                target,
                WM_COPYDATA,
                0,
                &message as *const COPYDATASTRUCT as LPARAM,
                SMTO_NORMAL,
                10_000,
                std::ptr::null_mut(),
            )
        };
    }

    unsafe extern "system" fn receive(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message != WM_COPYDATA {
            return unsafe { DefWindowProcW(window, message, wparam, lparam) };
        }
        let data = unsafe { &*(lparam as *const COPYDATASTRUCT) };
        let separator = match data.dwData {
            DATA_NUL => '\0',
            DATA_PIPE => '|',
            _ => return 1,
        };
        let bytes = if data.lpData.is_null() {
            &[][..]
        } else {
            unsafe { std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize) }
        };
        let text = String::from_utf8_lossy(bytes);
        // The first field is the working directory.
        let args = text
            .trim_end_matches('\0')
            .split(separator)
            .skip(1)
            .map(str::to_owned)
            .collect();
        if let Some(sender) = LAUNCHES.get() {
            let _ = sender.send(args);
        }
        1
    }

    fn listen() {
        let (class_name, window_name) = (wide(CLASS), wide(WINDOW));
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(receive),
                hInstance: instance,
                lpszClassName: class_name.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassExW(&class);
            // Never shown: it only receives messages.
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class_name.as_ptr(),
                window_name.as_ptr(),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            );
            let mut message: MSG = std::mem::zeroed();
            while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}

/// The D-Bus name, object and method of tauri-plugin-single-instance, which the WebView shell uses.
#[cfg(target_os = "linux")]
mod platform {
    use std::{sync::OnceLock, time::Duration};

    use tokio::sync::mpsc;
    use zbus::{
        blocking::{Connection, connection::Builder},
        interface,
    };

    const NAME: &str = concat!(env!("VERRE_APP_ID"), ".SingleInstance");
    const INTERFACE: &str = "org.SingleInstance.DBus";

    /// Holds the name for the life of the process.
    static OWNER: OnceLock<Connection> = OnceLock::new();

    struct Instance(mpsc::UnboundedSender<Vec<String>>);

    #[interface(name = "org.SingleInstance.DBus")]
    impl Instance {
        fn execute_callback(&mut self, argv: Vec<String>, _cwd: String) {
            let _ = self.0.send(argv);
        }
    }

    pub(super) fn claim(sender: mpsc::UnboundedSender<Vec<String>>) -> bool {
        let path = format!("/{}", NAME.replace('.', "/").replace('-', "_"));
        let owner = Builder::session().and_then(|builder| {
            builder
                .name(NAME)?
                .replace_existing_names(false)
                .allow_name_replacements(false)
                .serve_at(path.as_str(), Instance(sender))?
                .build()
        });
        let failed = match owner {
            Ok(connection) => {
                let _ = OWNER.set(connection);
                return true;
            }
            Err(zbus::Error::NameTaken) => match forward(&path) {
                Ok(()) => return false,
                Err(error) => error,
            },
            Err(error) => error,
        };
        // Start anyway: the data folder's lock still shows an error if another copy holds it.
        eprintln!("Verre could not look for a running copy over D-Bus: {failed}");
        true
    }

    fn forward(path: &str) -> zbus::Result<()> {
        let args: Vec<String> = std::env::args_os()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let cwd = std::env::current_dir()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        Builder::session()?
            .method_timeout(Duration::from_secs(10))
            .build()?
            .call_method(
                Some(NAME),
                path,
                Some(INTERFACE),
                "ExecuteCallback",
                &(args, cwd),
            )
            .map(drop)
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
mod platform {
    use std::{
        io::{Read, Write},
        os::unix::net::{UnixListener, UnixStream},
    };

    use tokio::sync::mpsc;

    const SOCKET: &str = env!("VERRE_SOCKET");

    pub(super) fn claim(sender: mpsc::UnboundedSender<Vec<String>>) -> bool {
        if let Ok(mut running) = UnixStream::connect(SOCKET) {
            let mut data = std::env::current_dir()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            data.push_str("\0\0");
            let args: Vec<String> = std::env::args_os()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            data.push_str(&args.join("\0"));
            if running.write_all(data.as_bytes()).is_ok() {
                return false;
            }
        }
        // Nothing answers, so a leftover socket is stale.
        let _ = std::fs::remove_file(SOCKET);
        let Ok(listener) = UnixListener::bind(SOCKET) else {
            return true;
        };
        std::thread::Builder::new()
            .name("single-instance".into())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    let mut data = String::new();
                    if stream.take(64 * 1024).read_to_string(&mut data).is_err() {
                        continue;
                    }
                    let Some((_, args)) = data.split_once("\0\0") else {
                        continue;
                    };
                    let args = args.split('\0').map(str::to_owned).collect();
                    if sender.send(args).is_err() {
                        break;
                    }
                }
            })
            .ok();
        true
    }
}
