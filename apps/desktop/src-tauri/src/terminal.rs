use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Mutex;

use tauri::{Emitter, State, WebviewWindow};

use super::require_local_window;

const OUTPUT_EVENT: &str = "verre:terminal-output";

struct ActiveTerminal {
    child: Child,
    stdin: ChildStdin,
}

#[derive(Default)]
pub(crate) struct TerminalState(Mutex<Option<ActiveTerminal>>);

impl TerminalState {
    pub(crate) fn kill_all(&self) {
        if let Ok(mut guard) = self.0.lock() {
            if let Some(mut active) = guard.take() {
                drop(active.stdin);
                let _ = active.child.kill();
                let _ = active.child.wait();
            }
        }
    }
}

fn pipe_reader<R: Read + Send + 'static>(mut reader: R, window: WebviewWindow) {
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(read) = reader.read(&mut buf) {
            if read == 0 {
                break;
            }
            let text = String::from_utf8_lossy(&buf[..read]).into_owned();
            if window.emit(OUTPUT_EVENT, text).is_err() {
                break;
            }
        }
    });
}

#[tauri::command]
pub async fn terminal_start(
    window: WebviewWindow,
    state: State<'_, TerminalState>,
    cwd: String,
) -> Result<(), String> {
    require_local_window(&window)?;
    state.kill_all();

    #[cfg(target_os = "windows")]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut c = Command::new("powershell.exe");
        c.args(["-NoLogo", "-NoExit", "-Command", "-"]);
        c.creation_flags(CREATE_NO_WINDOW);
        c
    };

    #[cfg(not(target_os = "windows"))]
    let mut cmd = {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
        Command::new(shell)
    };

    if !cwd.trim().is_empty() && Path::new(&cwd).is_dir() {
        cmd.current_dir(&cwd);
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|error| error.to_string())?;
    #[allow(unused_mut)]
    let mut stdin = child.stdin.take().ok_or("Failed to open terminal stdin")?;
    if let Some(stdout) = child.stdout.take() {
        pipe_reader(stdout, window.clone());
    }
    if let Some(stderr) = child.stderr.take() {
        pipe_reader(stderr, window.clone());
    }

    #[cfg(target_os = "windows")]
    {
        let _ = stdin.write_all(
            b"[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; $OutputEncoding = [System.Text.Encoding]::UTF8\r\n",
        );
        let _ = stdin.flush();
    }

    let mut guard = state.0.lock().map_err(|error| error.to_string())?;
    *guard = Some(ActiveTerminal { child, stdin });
    Ok(())
}

#[tauri::command]
pub async fn terminal_write(
    window: WebviewWindow,
    state: State<'_, TerminalState>,
    input: String,
) -> Result<(), String> {
    require_local_window(&window)?;
    let mut guard = state.0.lock().map_err(|error| error.to_string())?;
    let Some(active) = guard.as_mut() else {
        return Err("Terminal is not running".into());
    };
    let stdin = &mut active.stdin;
    stdin
        .write_all(input.as_bytes())
        .map_err(|error| error.to_string())?;
    stdin.flush().map_err(|error| error.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn terminal_close(
    window: WebviewWindow,
    state: State<'_, TerminalState>,
) -> Result<(), String> {
    require_local_window(&window)?;
    state.kill_all();
    Ok(())
}
