#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod assets;
mod backend;
mod model;
mod placement;
mod theme;
mod ui;

fn main() {
    verre_core::run_voice_worker_if_requested();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let autostart = args.iter().any(|arg| arg == "--autostart");
    let backend = match backend::Backend::start() {
        Ok(backend) => backend,
        Err(error) => return ui::startup_error(format!("{error:#}")),
    };
    gpui_kit::application()
        .with_assets(assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            ui::open_main_window(backend, autostart, cx);
        });
}
