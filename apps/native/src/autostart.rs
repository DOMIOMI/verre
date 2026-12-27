//! Start at sign-in. The system's login items are the only record; Verre keeps no copy.

use auto_launch::{AutoLaunch, AutoLaunchBuilder};

use crate::instance;

/// Passed by the login entry so a login launch starts in the tray instead of opening the window.
pub const LOGIN_ARG: &str = "--autostart";

/// The installed app's entry is "Verre", which the uninstaller deletes by that name. A
/// side-by-side copy registers its own, so trying it out never touches the installed one.
fn entry_name() -> String {
    instance::title("Verre")
}

pub fn is_enabled() -> Result<bool, String> {
    launcher()?.is_enabled().map_err(|error| error.to_string())
}

pub fn set_enabled(enabled: bool) -> Result<bool, String> {
    let launcher = launcher()?;
    let result = if enabled {
        launcher.enable()
    } else {
        launcher.disable()
    };
    result.map_err(|error| error.to_string())?;
    #[cfg(target_os = "windows")]
    if !enabled {
        forget_startup_approval();
    }
    launcher.is_enabled().map_err(|error| error.to_string())
}

/// Task Manager keeps an enabled flag next to each Run value; with the value gone it is residue.
#[cfg(target_os = "windows")]
fn forget_startup_approval() {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteKeyValueW};
    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0]).collect() };
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run");
    let value = wide(&entry_name());
    // A missing value is the wanted state, so the result does not matter.
    unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr()) };
}

/// Registers for the current user only. Windows and XDG entries are a single command line, so
/// the program path is quoted; a launch agent lists arguments separately and takes it verbatim.
fn launcher() -> Result<AutoLaunch, String> {
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    #[cfg(target_os = "linux")]
    let exe = std::env::var_os("APPIMAGE")
        .filter(|path| !path.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or(exe);
    let path = exe.to_string_lossy();
    let mut builder = AutoLaunchBuilder::new();
    builder.set_app_name(&entry_name()).set_args(&[LOGIN_ARG]);
    #[cfg(target_os = "macos")]
    builder
        .set_app_path(&path)
        .set_macos_launch_mode(auto_launch::MacOSLaunchMode::LaunchAgent)
        .set_bundle_identifiers(&["io.github.eveningstudy.verre"]);
    #[cfg(not(target_os = "macos"))]
    builder.set_app_path(&format!("\"{path}\""));
    #[cfg(target_os = "windows")]
    builder.set_windows_enable_mode(auto_launch::WindowsEnableMode::CurrentUser);
    builder.build().map_err(|error| error.to_string())
}
