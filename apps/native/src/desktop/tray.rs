//! The tray icon with "Open" and "Quit". The system reports clicks from inside its own menu loop,
//! where the app must not be re-entered, so they arrive on a channel.

use tokio::sync::mpsc;
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem},
};

/// macOS tints a monochrome template to match its menu bar.
#[cfg(target_os = "macos")]
const ICON: &[u8] = include_bytes!("../../../desktop/src-tauri/icons/menu.png");
#[cfg(not(target_os = "macos"))]
const ICON: &[u8] = include_bytes!("../../../desktop/src-tauri/icons/32x32.png");

const OPEN: &str = "open";
const QUIT: &str = "quit";

pub enum Command {
    Open,
    Quit,
}

pub struct Tray {
    _icon: TrayIcon,
    open: MenuItem,
    quit: MenuItem,
}

impl Tray {
    /// Must run on the UI thread, whose message loop then serves the icon.
    pub fn new(
        open: &str,
        quit: &str,
        commands: mpsc::UnboundedSender<Command>,
    ) -> Result<Self, String> {
        let open = MenuItem::with_id(OPEN, open, true, None);
        let quit = MenuItem::with_id(QUIT, quit, true, None);
        let menu = Menu::with_items(&[&open, &quit]).map_err(|error| error.to_string())?;
        let chosen = commands.clone();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            let command = match event.id.0.as_str() {
                OPEN => Command::Open,
                QUIT => Command::Quit,
                _ => return,
            };
            let _ = chosen.send(command);
        }));
        TrayIconEvent::set_event_handler(Some(move |event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = commands.send(Command::Open);
            }
        }));
        let icon = TrayIconBuilder::new()
            .with_id("tray")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_icon(icon(ICON)?)
            .with_icon_as_template(cfg!(target_os = "macos"))
            .build()
            .map_err(|error| error.to_string())?;
        Ok(Self {
            _icon: icon,
            open,
            quit,
        })
    }

    pub fn set_labels(&self, open: &str, quit: &str) {
        self.open.set_text(open);
        self.quit.set_text(quit);
    }
}

/// An embedded PNG as the RGBA pixels the tray takes.
fn rgba(png: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png));
    decoder.set_transformations(
        png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA,
    );
    let mut reader = decoder.read_info().map_err(|error| error.to_string())?;
    let mut pixels = vec![0; reader.output_buffer_size().ok_or("the icon is too large")?];
    let info = reader
        .next_frame(&mut pixels)
        .map_err(|error| error.to_string())?;
    pixels.truncate(info.buffer_size());
    if info.color_type == png::ColorType::GrayscaleAlpha {
        pixels = pixels
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|&[gray, alpha]| [gray, gray, gray, alpha])
            .collect();
    }
    Ok((pixels, info.width, info.height))
}

fn icon(png: &[u8]) -> Result<Icon, String> {
    let (pixels, width, height) = rgba(png)?;
    Icon::from_rgba(pixels, width, height).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_icons_decode_to_rgba() {
        for png in [
            ICON,
            include_bytes!("../../../desktop/src-tauri/icons/menu.png"),
        ] {
            let (pixels, width, height) = rgba(png).unwrap();
            assert_eq!(pixels.len(), (width * height * 4) as usize);
            assert!(pixels.as_chunks::<4>().0.iter().any(|pixel| pixel[3] > 0));
        }
    }
}
