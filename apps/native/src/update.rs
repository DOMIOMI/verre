//! Updates this copy from the signed feed the WebView shell reads, and installs the download the
//! way it did, so both can use the same release files.

use std::{
    sync::{Arc, Mutex, Weak, atomic::AtomicBool},
    time::Duration,
};

use tokio::sync::mpsc;
use verre_agent_api::Result;
use verre_core::{
    Core,
    update_feed::{self, Release},
    updater::{
        Installing, Proceed, Progress, Publish, UpdateDriver, UpdateFuture, accepts_version,
        beta_enabled, check_github_latest, is_newer_version, release_highlights, release_notes,
        release_page, update_manifest,
    },
};
use verre_proto::rpc::UpdateCheckResult;

#[cfg(unix)]
#[path = "update_unix.rs"]
mod unix;

/// Overridden only by builds that test updating against a local server.
const ENDPOINT: Option<&str> = option_env!("VERRE_UPDATER_ENDPOINT");
/// The release key the Tauri build compiles in, under the same name.
const PUBKEY: Option<&str> = option_env!("VERRE_UPDATER_PUBKEY");

struct Updater {
    core: Weak<Core>,
    pending: Mutex<Option<(bool, Release)>>,
    installing: Arc<AtomicBool>,
    /// Asks the UI thread to quit, which stops the agents and the server.
    quit: mpsc::UnboundedSender<()>,
}

/// Plugs the updater into the core; the returned channel says when to quit for a new version.
pub fn install(core: &Arc<Core>) -> mpsc::UnboundedReceiver<()> {
    let (quit, quitting) = mpsc::unbounded_channel();
    core.set_updater(Arc::new(Updater {
        core: Arc::downgrade(core),
        pending: Mutex::default(),
        installing: Arc::default(),
        quit,
    }));
    quitting
}

fn pubkey() -> Option<&'static str> {
    PUBKEY.map(str::trim).filter(|key| !key.is_empty())
}

/// The feed keys this copy installs from, most specific first.
fn platforms() -> [String; 2] {
    let (os, installer) = if cfg!(windows) {
        ("windows", "nsis")
    } else if cfg!(target_os = "macos") {
        ("darwin", "app")
    } else {
        ("linux", "appimage")
    };
    let platform = format!("{os}-{}", std::env::consts::ARCH);
    [format!("{platform}-{installer}"), platform]
}

async fn latest(beta: bool) -> Result<Option<Release>> {
    let manifest = match ENDPOINT {
        Some(url) => url.to_owned(),
        None => update_manifest(beta, update_feed::MANIFEST).await?,
    };
    let [specific, general] = platforms();
    let release = update_feed::latest(&manifest, &[&specific, &general]).await?;
    Ok(release.filter(|release| {
        accepts_version(beta, &release.version)
            && is_newer_version(env!("CARGO_PKG_VERSION"), &release.version)
    }))
}

impl UpdateDriver for Updater {
    fn can_install(&self) -> bool {
        #[cfg(unix)]
        let replaceable = unix::target().is_some();
        #[cfg(not(unix))]
        let replaceable = true;
        replaceable && pubkey().is_some()
    }

    fn check(&self) -> UpdateFuture<'_, UpdateCheckResult> {
        Box::pin(async move {
            *self.pending.lock().unwrap() = None;
            if !self.can_install() {
                return check_github_latest().await;
            }
            let beta = beta_enabled(&self.core);
            let latest = match latest(beta).await {
                Ok(latest) => latest,
                Err(error) if beta => return Err(error),
                Err(_) => return check_github_latest().await,
            };
            let current_version = env!("CARGO_PKG_VERSION").to_owned();
            let Some(release) = latest else {
                return Ok(UpdateCheckResult {
                    latest_version: Some(current_version.clone()),
                    release_url: Some(release_page(&current_version)),
                    current_version,
                    available: false,
                    can_auto_install: false,
                    notes: None,
                    published_at: None,
                });
            };
            let version = release.version.clone();
            let notes = match release.notes.as_deref().and_then(release_highlights) {
                Some(notes) => Some(notes),
                None => release_notes(&version).await,
            };
            let published_at = release.published_at.clone();
            *self.pending.lock().unwrap() = Some((beta, release));
            Ok(UpdateCheckResult {
                current_version,
                release_url: Some(release_page(&version)),
                latest_version: Some(version),
                available: true,
                can_auto_install: true,
                notes,
                published_at,
            })
        })
    }

    fn install(&self, publish: Publish, proceed: Proceed) -> UpdateFuture<'_, bool> {
        Box::pin(async move {
            let installing = Installing::begin(&self.installing)?;
            let beta = beta_enabled(&self.core);
            let pending = self
                .pending
                .lock()
                .unwrap()
                .take()
                .filter(|(channel, _)| *channel == beta)
                .map(|(_, release)| release);
            let release = match pending {
                Some(release) => release,
                None => match latest(beta).await? {
                    Some(release) => release,
                    None => return Ok(false),
                },
            };
            let core = self.core.clone();
            let quit = self.quit.clone();
            tokio::spawn(async move {
                let progress = Progress::start(publish);
                match run(&core, &release, &progress, proceed).await {
                    Ok(()) => {
                        std::mem::forget(installing);
                        progress.restarting();
                        tokio::time::sleep(Duration::from_millis(200)).await;
                        let _ = quit.send(());
                    }
                    Err(message) => progress.failed(message),
                }
            });
            Ok(true)
        })
    }
}

async fn run(
    core: &Weak<Core>,
    release: &Release,
    progress: &Progress,
    proceed: Proceed,
) -> std::result::Result<(), String> {
    let key = pubkey().ok_or("This copy of Verre cannot update itself")?;
    let bytes = update_feed::download(&release.url, progress)
        .await
        .map_err(|error| format!("Update download failed: {}", error.message))?;
    update_feed::verify(key, &bytes, &release.signature, &release.version)
        .map_err(|error| format!("Update download failed: {}", error.message))?;
    if !proceed() {
        return Err(
            "Work started while the update was downloading. Install it again when it is done."
                .into(),
        );
    }
    progress.installing();
    let core = core.upgrade();
    if let Some(core) = &core {
        // The new version takes over as soon as this process is gone, so settle everything first.
        core.expect_restart(!crate::desktop::on_screen());
        let _ = tokio::time::timeout(Duration::from_secs(5), core.prepare_for_update()).await;
    }
    let version = release.version.clone();
    let applied = tokio::task::spawn_blocking(move || apply(&bytes, &version))
        .await
        .map_err(|error| error.to_string())
        .and_then(|result| result.map_err(|error| error.to_string()));
    if let Err(error) = applied {
        if let Some(core) = &core {
            core.cancel_restart();
        }
        return Err(format!("Update installation failed: {error}"));
    }
    Ok(())
}

/// Starts the installer with the arguments the WebView shell's updater passed: passive, updating,
/// and reopening this app with the arguments it was started with.
#[cfg(windows)]
fn apply(bytes: &[u8], version: &str) -> std::io::Result<()> {
    use std::{
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };

    if !bytes.starts_with(b"MZ") {
        return Err(std::io::Error::other("The update is not an installer"));
    }
    let product = crate::instance::PRODUCT;
    // The version comes from the unsigned feed and becomes part of a path.
    let version: String = version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'))
        .collect();
    let temp = std::env::temp_dir();
    remove_downloads(&temp, product);
    let dir = temp.join(format!(
        "{product}-{version}-updater-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir)?;
    let installer = dir.join(format!("{product}-{version}-installer.exe"));
    std::fs::write(&installer, bytes)?;
    let mut command = Command::new(&installer);
    command
        .args(["/P", "/UPDATE", "/R", "/ARGS"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for arg in std::env::args_os().skip(1) {
        command.raw_arg(nsis_arg(&arg.to_string_lossy()));
    }
    command.spawn().map(drop)
}

/// Installers that earlier updates left in the temporary folder.
#[cfg(windows)]
fn remove_downloads(temp: &std::path::Path, product: &str) {
    let Ok(entries) = std::fs::read_dir(temp) else {
        return;
    };
    let prefix = format!("{product}-");
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(&prefix) && name.contains("-updater-") {
            // One still running is locked and stays for the next time.
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(any(windows, test))]
fn nsis_arg(arg: &str) -> String {
    if arg.is_empty() || arg.contains([' ', '\t', '/', '"']) {
        format!("\"{}\"", arg.replace('"', "\\\""))
    } else {
        arg.to_owned()
    }
}

#[cfg(unix)]
fn apply(bytes: &[u8], _version: &str) -> std::io::Result<()> {
    unix::replace(bytes)?;
    unix::open_after_exit()
}

#[cfg(test)]
mod tests {
    // Not a glob: GPUI's own `test` attribute would shadow the standard one.
    use super::{nsis_arg, platforms};

    #[test]
    fn reads_the_installer_entry_before_the_general_one() {
        let [specific, general] = platforms();
        assert!(specific.starts_with(&format!("{general}-")));
        assert!(general.ends_with(std::env::consts::ARCH));
    }

    #[test]
    fn keeps_arguments_whole_on_the_installer_command_line() {
        assert_eq!(nsis_arg("--autostart"), "--autostart");
        assert_eq!(nsis_arg("a b"), "\"a b\"");
        assert_eq!(nsis_arg("/x"), "\"/x\"");
    }
}
