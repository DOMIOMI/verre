#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod assets;
mod autostart;
mod backend;
mod desktop;
mod instance;
mod model;
mod placement;
mod single;
mod theme;
mod ui;

fn main() {
    verre_core::run_voice_worker_if_requested();
    let autostart = std::env::args_os()
        .skip(1)
        .any(|arg| arg == autostart::LOGIN_ARG);
    // Before the core starts: a second launch must not contend for the data folder.
    let launches = match single::claim() {
        single::Claim::Primary(launches) => launches,
        single::Claim::Forwarded => return,
    };
    let backend = match backend::Backend::start() {
        Ok(backend) => backend,
        Err(error) => return ui::startup_error(format!("{error:#}")),
    };
    gpui_kit::application()
        .with_assets(assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            ui::open_main_window(backend, autostart, launches, cx);
        });
}
