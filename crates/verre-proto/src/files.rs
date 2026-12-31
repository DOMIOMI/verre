//! What a file is by its name, the same for the core, which opens it, and the clients, which offer
//! to. `apps/web/src/lib/fileKinds.ts` holds the same lists, and a test there compares them.

/// Kinds the system runs, installs or follows somewhere else when it opens them.
const RUN: &[&str] = &[
    "action",
    "ahk",
    "app",
    "appimage",
    "application",
    "appref-ms",
    "bat",
    "chm",
    "cmd",
    "com",
    "command",
    "cpl",
    "deb",
    "desktop",
    "dll",
    "dmg",
    "dylib",
    "exe",
    "gadget",
    "hta",
    "inf",
    "iso",
    "jar",
    "jnlp",
    "js",
    "jse",
    "lnk",
    "mobileconfig",
    "msc",
    "msi",
    "msix",
    "msp",
    "pif",
    "pkg",
    "ps1",
    "psm1",
    "py",
    "pyc",
    "pyw",
    "pyz",
    "rb",
    "pl",
    "reg",
    "rpm",
    "run",
    "scf",
    "scpt",
    "scr",
    "sct",
    "settingcontent-ms",
    "sh",
    "so",
    "terminal",
    "tool",
    "url",
    "vb",
    "vbe",
    "vbs",
    "webloc",
    "workflow",
    "ws",
    "wsf",
    "wsh",
];

/// Kinds a program of their own shows, which a preview here could not.
const OUTSIDE: &[&str] = &[
    "pdf", "doc", "docx", "docm", "rtf", "odt", "pages", "xls", "xlsx", "xlsm", "xlsb", "ods",
    "numbers", "ppt", "pptx", "pptm", "pps", "ppsx", "odp", "key", "epub", "mp3", "wav", "flac",
    "m4a", "ogg", "oga", "opus", "aac", "wma", "aiff", "mp4", "m4v", "mov", "webm", "mkv", "avi",
    "wmv", "mpg", "mpeg", "heic", "heif", "tif", "tiff", "avif", "psd", "ai", "sketch", "raw",
    "cr2", "nef", "dng",
];

fn extension(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
    // Windows drops dots and spaces a name ends in, so `a.exe.` runs too.
    let name = name.trim_end_matches(['.', ' ']);
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => extension.to_ascii_lowercase(),
        _ => String::new(),
    }
}

/// Whether opening the file could run it rather than show it.
pub fn runs(path: &str) -> bool {
    RUN.contains(&extension(path).as_str())
}

/// Whether the file is one to look at in its own program.
pub fn opens_outside(path: &str) -> bool {
    OUTSIDE.contains(&extension(path).as_str())
}

/// Whether the file is a page a browser shows.
pub fn is_page(path: &str) -> bool {
    matches!(extension(path).as_str(), "html" | "htm" | "xhtml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_tells_what_opening_does() {
        assert!(runs(r"C:\a\Setup.EXE"));
        assert!(runs("a.exe. "));
        assert!(runs("/a/run.sh"));
        assert!(!runs("a.sh/notes"));
        assert!(!runs("/a/.command"));
        assert!(opens_outside("a b/Report.PDF"));
        assert!(!opens_outside("/a/pdf"));
        assert!(is_page("dist/index.html"));
        assert!(!OUTSIDE.iter().any(|kind| RUN.contains(kind)));
    }
}
