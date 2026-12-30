#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod assets;
mod autostart;
mod backend;
/// The WebView shell's drawing of the Windows taskbar badge, so both builds show the same one.
#[cfg(any(windows, test))]
#[path = "../../desktop/src-tauri/src/badge.rs"]
mod badge_art;
mod desktop;
mod instance;
mod model;
mod placement;
mod rich;
mod single;
mod theme;
mod ui;
mod update;

fn main() {
    verre_core::run_voice_worker_if_requested();
    let autostart = std::env::args_os()
        .skip(1)
        .any(|arg| arg == autostart::LOGIN_ARG);
    // A packaging test build must never open the real data folder.
    if instance::PRODUCT != "Verre" && std::env::var_os("VERRE_HOME").is_none() {
        eprintln!("This test build of Verre needs VERRE_HOME");
        return;
    }
    // Before the core starts: a second launch must not contend for the data folder.
    let launches = match single::claim() {
        single::Claim::Primary(launches) => launches,
        single::Claim::Forwarded => return,
    };
    let backend = match backend::Backend::start() {
        Ok(backend) => backend,
        Err(error) => return ui::startup_error(format!("{error:#}")),
    };
    // After an update the window comes back as it was, whatever the arguments say.
    let hidden = backend
        .core
        .window_hidden_before_update()
        .unwrap_or(autostart);
    let updating = update::install(&backend.core);
    let app = gpui_kit::application().with_assets(assets::Assets);
    // A click on the Dock icon brings a window hidden to the tray back.
    app.on_reopen(desktop::restore);
    app.run(move |cx| {
        gpui_kit::init(cx);
        // The kit has only Ctrl+Y there, where browsers and most editors take both.
        #[cfg(not(target_os = "macos"))]
        cx.bind_keys([gpui_kit::KeyBinding::new(
            "ctrl-shift-z",
            gpui_kit::base::input::Redo,
            Some("Input"),
        )]);
        if let Err(error) = cx.text_system().add_fonts(assets::fonts()) {
            eprintln!("Could not load Inter: {error:#}");
        }
        ui::open_main_window(backend, hidden, launches, updating, cx);
    });
}
