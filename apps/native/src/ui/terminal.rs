//! Embedded native terminal panel for the right drawer.

use std::{
    io::{Read, Write},
    path::Path,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};

use gpui_kit::component::{
    ActiveTheme as _,
    input::{InputEvent, Textarea, TextareaState},
};
use gpui_kit::*;

use super::widgets::dp;
use crate::theme;

const MAX_OUTPUT_CHARS: usize = 120_000;

struct RunningShell {
    child: Child,
    stdin: ChildStdin,
}

impl Drop for RunningShell {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(super) struct TerminalView {
    cwd: String,
    buffer: Arc<Mutex<String>>,
    shell: Option<RunningShell>,
    input: Entity<TextareaState>,
    scroll: ScrollHandle,
    last_len: usize,
    _sub: Subscription,
    _poll: Task<()>,
}

impl TerminalView {
    pub(super) fn new(cwd: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let buffer = Arc::new(Mutex::new(String::new()));
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 3)
                .submit_on_enter(true)
                .placeholder("Enter command...")
        });
        let sub = cx.subscribe_in(&input, window, |this, _, event, window, cx| {
            if let InputEvent::PressEnter { shift: false, .. } = event {
                this.send_command(window, cx);
            }
        });
        input.update(cx, |state, cx| state.focus(window, cx));
        let poll = cx.spawn(async move |entity, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
                let keep = entity.update(cx, |this, cx| {
                    let len = this.buffer.lock().map(|b| b.len()).unwrap_or(0);
                    if len != this.last_len {
                        this.last_len = len;
                        this.scroll.scroll_to_bottom();
                        cx.notify();
                    }
                });
                if keep.is_err() {
                    break;
                }
            }
        });
        let mut this = Self {
            cwd,
            buffer,
            shell: None,
            input,
            scroll: ScrollHandle::new(),
            last_len: 0,
            _sub: sub,
            _poll: poll,
        };
        this.restart();
        this
    }

    pub(super) fn cwd(&self) -> &str {
        &self.cwd
    }

    pub(super) fn clear(&mut self, cx: &mut Context<Self>) {
        if let Ok(mut buf) = self.buffer.lock() {
            buf.clear();
        }
        self.last_len = 0;
        cx.notify();
    }

    pub(super) fn restart(&mut self) {
        self.shell = None;
        if let Ok(mut buf) = self.buffer.lock() {
            buf.clear();
        }
        self.last_len = 0;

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

        if !self.cwd.trim().is_empty() && Path::new(&self.cwd).is_dir() {
            cmd.current_dir(&self.cwd);
        }
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        match cmd.spawn() {
            Ok(mut child) => {
                if let Some(stdout) = child.stdout.take() {
                    spawn_reader(stdout, Arc::clone(&self.buffer));
                }
                if let Some(stderr) = child.stderr.take() {
                    spawn_reader(stderr, Arc::clone(&self.buffer));
                }
                if let Some(mut stdin) = child.stdin.take() {
                    #[cfg(target_os = "windows")]
                    {
                        let _ = stdin.write_all(
                            b"[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; $OutputEncoding = [System.Text.Encoding]::UTF8\r\n",
                        );
                        let _ = stdin.flush();
                    }
                    self.shell = Some(RunningShell { child, stdin });
                }
            }
            Err(error) => {
                if let Ok(mut buf) = self.buffer.lock() {
                    buf.push_str(&format!("Failed to start shell: {error}\n"));
                }
            }
        }
    }

    fn send_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let line = self.input.read(cx).value().to_string();
        self.input
            .update(cx, |state, cx| state.set_value("", window, cx));
        if let Ok(mut buf) = self.buffer.lock() {
            if !buf.is_empty() && !buf.ends_with('\n') {
                buf.push('\n');
            }
            buf.push_str("> ");
            buf.push_str(&line);
            buf.push('\n');
            trim_buffer(&mut buf);
        }
        if let Some(shell) = self.shell.as_mut() {
            let _ = shell.stdin.write_all(line.as_bytes());
            let _ = shell.stdin.write_all(b"\r\n");
            let _ = shell.stdin.flush();
        }
        self.scroll.scroll_to_bottom();
        cx.notify();
    }
}

fn trim_buffer(buf: &mut String) {
    if buf.len() > MAX_OUTPUT_CHARS {
        let mut cut = buf.len() - MAX_OUTPUT_CHARS;
        while !buf.is_char_boundary(cut) {
            cut += 1;
        }
        buf.drain(..cut);
    }
}

fn spawn_reader<R: Read + Send + 'static>(mut reader: R, buffer: Arc<Mutex<String>>) {
    std::thread::spawn(move || {
        let mut chunk = [0u8; 4096];
        while let Ok(read) = reader.read(&mut chunk) {
            if read == 0 {
                break;
            }
            let text = String::from_utf8_lossy(&chunk[..read]);
            if let Ok(mut buf) = buffer.lock() {
                buf.push_str(&text);
                trim_buffer(&mut buf);
            }
        }
    });
}

impl Render for TerminalView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text = self
            .buffer
            .lock()
            .map(|b| b.clone())
            .unwrap_or_default();
        let shown = if text.is_empty() {
            "Ready.".to_owned()
        } else {
            text
        };
        let fg = theme::color(cx, "foreground");
        let muted = theme::color(cx, "mutedForeground");
        let border = theme::color(cx, "border");
        let card = theme::color(cx, "card");
        let mono = cx.theme().mono_font_family.clone();

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("terminal-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .px(dp(12.))
                    .py(dp(10.))
                    .font_family(mono.clone())
                    .text_xs()
                    .text_color(fg.opacity(0.9))
                    .child(shown),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(dp(8.))
                    .px(dp(10.))
                    .py(dp(8.))
                    .border_t_1()
                    .border_color(border)
                    .bg(card.opacity(0.6))
                    .child(
                        div()
                            .flex_none()
                            .font_family(mono)
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(muted)
                            .child(">"),
                    )
                    .child(div().flex_1().min_w_0().child(Textarea::new(&self.input))),
            )
    }
}
