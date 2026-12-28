//! Rich text on the clipboard, which GPUI cannot write.

use gpui_kit::Window;

/// Puts `html` and its `plain` form on the clipboard together; false where there is no way.
pub fn write_html(window: &Window, html: &str, plain: &str) -> bool {
    #[cfg(windows)]
    {
        windows::write(window, html, plain)
    }
    #[cfg(not(windows))]
    {
        let _ = (window, html, plain);
        false
    }
}

/// The "HTML Format" clipboard layout: a header of byte offsets before the document.
#[cfg(any(windows, test))]
fn cf_html(fragment: &str) -> String {
    const BEFORE: &str = "<html><head><meta charset=\"utf-8\"></head><body><!--StartFragment-->";
    const AFTER: &str = "<!--EndFragment--></body></html>";
    let header = |start_html: usize, end_html: usize, start: usize, end: usize| {
        format!(
            "Version:0.9\r\nStartHTML:{start_html:010}\r\nEndHTML:{end_html:010}\r\n\
             StartFragment:{start:010}\r\nEndFragment:{end:010}\r\n"
        )
    };
    let start_html = header(0, 0, 0, 0).len();
    let start = start_html + BEFORE.len();
    let end = start + fragment.len();
    let header = header(start_html, end + AFTER.len(), start, end);
    format!("{header}{BEFORE}{fragment}{AFTER}")
}

#[cfg(windows)]
mod windows {
    use gpui_kit::Window;
    use windows_sys::Win32::{
        Foundation::GlobalFree,
        System::{
            DataExchange::{
                CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW,
                SetClipboardData,
            },
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
        },
    };

    const CF_UNICODETEXT: u32 = 13;

    /// Hands `bytes` to the open clipboard.
    fn put(format: u32, bytes: &[u8]) -> bool {
        // SAFETY: the block is as long as the copy into it, and the clipboard owns it once set.
        unsafe {
            let block = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
            if block.is_null() {
                return false;
            }
            let at = GlobalLock(block);
            if at.is_null() {
                GlobalFree(block);
                return false;
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), at.cast::<u8>(), bytes.len());
            GlobalUnlock(block);
            if SetClipboardData(format, block).is_null() {
                GlobalFree(block);
                return false;
            }
            true
        }
    }

    pub fn write(window: &Window, html: &str, plain: &str) -> bool {
        let Some(owner) = crate::desktop::window::native(window) else {
            return false;
        };
        let name: Vec<u16> = "HTML Format\0".encode_utf16().collect();
        let text: Vec<u8> = plain
            .replace('\n', "\r\n")
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        let mut document = super::cf_html(html).into_bytes();
        document.push(0);
        // SAFETY: the clipboard is closed again on every path after it opened.
        unsafe {
            let format = RegisterClipboardFormatW(name.as_ptr());
            if format == 0 || OpenClipboard(owner.hwnd()) == 0 {
                return false;
            }
            let written =
                EmptyClipboard() != 0 && put(CF_UNICODETEXT, &text) && put(format, &document);
            CloseClipboard();
            written
        }
    }
}

#[cfg(test)]
mod tests {
    use super::cf_html;

    #[test]
    fn the_offsets_point_at_the_fragment() {
        let document = cf_html("<table>中</table>");
        let offset = |name: &str| -> usize {
            let at = document.find(name).unwrap() + name.len() + 1;
            document[at..at + 10].parse().unwrap()
        };
        assert_eq!(
            &document[offset("StartFragment")..offset("EndFragment")],
            "<table>中</table>"
        );
        assert!(document[offset("StartHTML")..].starts_with("<html>"));
        assert_eq!(offset("EndHTML"), document.len());
    }
}
