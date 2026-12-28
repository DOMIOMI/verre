//! Which copy of Verre this is. Only the installed app owns the single-instance name and the
//! "Verre" login entry; a renamed or `--new-instance` copy runs beside it, as with the WebView
//! shell.

use std::{ffi::OsStr, sync::OnceLock};

/// The installed program name, which the updater keeps.
const INSTALLED_STEM: &str = env!("VERRE_BINARY_STEM");
/// The installed product's name, which its shortcuts and login entry carry.
pub const PRODUCT: &str = env!("VERRE_PRODUCT_NAME");

/// The installed app's identifier, which its Start menu shortcut and bundle carry.
pub const APP_ID: &str = env!("VERRE_APP_ID");

/// The identity and name notifications are shown under. All side-by-side copies share one, so
/// they neither pose as the installed app nor leave a registration per run.
pub fn identity() -> (&'static str, String) {
    let id = if tag().is_none() {
        APP_ID
    } else {
        concat!(env!("VERRE_APP_ID"), ".side-by-side")
    };
    (id, title(PRODUCT))
}

/// `None` for the installed app; otherwise what tells this copy apart.
pub fn tag() -> Option<&'static str> {
    static TAG: OnceLock<Option<String>> = OnceLock::new();
    TAG.get_or_init(|| {
        let requested = std::env::args_os()
            .skip(1)
            .any(|arg| arg == "--new-instance");
        let configured = std::env::var_os("VERRE_MULTI_INSTANCE");
        let executable = std::env::current_exe().ok();
        parse(
            requested,
            configured.as_deref(),
            executable.as_deref().and_then(std::path::Path::file_stem),
        )
    })
    .as_deref()
}

fn parse(requested: bool, configured: Option<&OsStr>, stem: Option<&OsStr>) -> Option<String> {
    if requested || configured.is_some_and(|value| !value.is_empty() && value != "0") {
        return Some(format!("pid-{}", std::process::id()));
    }
    let stem = stem?.to_string_lossy();
    if stem.eq_ignore_ascii_case(INSTALLED_STEM) {
        return None;
    }
    Some(
        stem.chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                    ch
                } else {
                    '-'
                }
            })
            .collect(),
    )
}

/// `Verre`, with the copy's name when it is not the installed one.
pub fn title(base: &str) -> String {
    match tag() {
        None => base.to_owned(),
        Some(tag) => {
            let label = tag
                .strip_prefix("verre-desktop-")
                .or_else(|| tag.strip_prefix("verre-"))
                .filter(|label| !label.is_empty())
                .unwrap_or(tag);
            format!("{base} ({label})")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_installed_name_is_the_installed_app() {
        let stem = |name: &'static str| parse(false, None, Some(OsStr::new(name)));
        assert_eq!(stem("verre-desktop"), None);
        assert_eq!(stem("Verre-Desktop"), None);
        assert_eq!(stem("verre-native").as_deref(), Some("verre-native"));
        assert_eq!(stem("verre copy (2)").as_deref(), Some("verre-copy--2-"));
        assert!(parse(true, None, None).is_some());
        assert!(parse(false, Some(OsStr::new("1")), None).is_some());
        assert_eq!(
            parse(
                false,
                Some(OsStr::new("0")),
                Some(OsStr::new("verre-desktop"))
            ),
            None
        );
    }
}
