//! Puts a downloaded update in place on macOS and Linux and opens it once this process is gone.
//! Uses only the standard library, so it type-checks for either system on any host.

use std::{
    fs, io,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// What an update replaces: the `.app` bundle on macOS, the AppImage on Linux. `None` for copies
/// that cannot replace themselves, such as a `.deb` install.
pub fn target() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        let program = std::env::current_exe().ok()?;
        program
            .ancestors()
            .find(|path| path.extension().is_some_and(|extension| extension == "app"))
            .map(Path::to_path_buf)
    } else {
        std::env::var_os("APPIMAGE")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
    }
}

pub fn replace(bytes: &[u8]) -> io::Result<()> {
    let target = target().ok_or_else(|| io::Error::other("This copy cannot replace itself"))?;
    let parent = target
        .parent()
        .ok_or_else(|| io::Error::other("The app has no parent folder"))?;
    // Beside the target, so putting the new one in place is a rename.
    let stage = parent.join(format!(".verre-update-{}", std::process::id()));
    fs::create_dir(&stage)?;
    let replaced = if cfg!(target_os = "macos") {
        replace_bundle(&target, &stage, bytes)
    } else {
        replace_image(&target, &stage, bytes)
    };
    let _ = fs::remove_dir_all(&stage);
    replaced
}

fn replace_image(target: &Path, stage: &Path, bytes: &[u8]) -> io::Result<()> {
    if !bytes.starts_with(b"\x7fELF") {
        return Err(io::Error::other("The update is not an AppImage"));
    }
    let new = stage.join("new.AppImage");
    fs::write(&new, bytes)?;
    let mode = fs::metadata(target)?.permissions().mode();
    fs::set_permissions(&new, fs::Permissions::from_mode(mode | 0o111))?;
    fs::rename(new, target)
}

/// The archive holds one folder, the bundle itself.
fn replace_bundle(target: &Path, stage: &Path, bytes: &[u8]) -> io::Result<()> {
    let archive = stage.join("update.tar.gz");
    fs::write(&archive, bytes)?;
    let new = stage.join("new.app");
    fs::create_dir(&new)?;
    let unpacked = Command::new("/usr/bin/tar")
        .arg("-xzf")
        .arg(&archive)
        .arg("-C")
        .arg(&new)
        .args(["--strip-components", "1"])
        .stdin(Stdio::null())
        .status()?;
    if !unpacked.success() || !new.join("Contents/MacOS/verre-desktop").is_file() {
        return Err(io::Error::other("The update is not a Verre app"));
    }
    let old = stage.join("old.app");
    fs::rename(target, &old)?;
    fs::rename(&new, target).inspect_err(|_| {
        let _ = fs::rename(&old, target);
    })
}

/// Starting the new copy while this one runs would only hand it back to this one.
pub fn open_after_exit() -> io::Result<()> {
    let target = target().ok_or_else(|| io::Error::other("This copy cannot replace itself"))?;
    let open = if cfg!(target_os = "macos") {
        r#"exec /usr/bin/open -n -g "$app" --args "$@""#
    } else {
        r#"exec "$app" "$@""#
    };
    // Waits at most 30 seconds for the process in `$1`, then opens `$2`.
    let script = format!(
        r#"pid=$1 app=$2; shift 2
i=0; while [ $i -lt 300 ] && kill -0 "$pid" 2>/dev/null; do sleep 0.1; i=$((i+1)); done
{open}"#
    );
    Command::new("/bin/sh")
        .args(["-c", &script, "sh"])
        .arg(std::process::id().to_string())
        .arg(target)
        .args(std::env::args_os().skip(1))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map(drop)
}
