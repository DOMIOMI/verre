//! What can be done with a file the text names, the same wherever it is named. The web app's
//! list is `apps/web/src/lib/openWith.ts`.

use verre_proto::files;

use crate::markdown::{is_network_path, previewable};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenWith {
    /// Beside the conversation.
    Preview,
    /// The program the system opens it with, which for a page is the browser.
    Default,
    Editor,
    Reveal,
    Copy,
}

impl OpenWith {
    pub fn label(self, path: &str) -> &'static str {
        match self {
            Self::Preview => "open.preview",
            Self::Default if files::is_page(path) => "open.browser",
            Self::Default => "open.default",
            Self::Editor => "open.editor",
            Self::Reveal => "open.reveal",
            Self::Copy => "open.copyFilePath",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Preview => "eye",
            Self::Default => "external-link",
            Self::Editor => "code",
            Self::Reveal => "folder-open",
            Self::Copy => "copy",
        }
    }
}

fn is_folder(path: &str) -> bool {
    path.ends_with(['/', '\\'])
}

/// Everything a file offers, in menu order. `local`: the file is on the machine this runs on.
pub fn choices(path: &str, local: bool) -> Vec<OpenWith> {
    let text = previewable(path) && !files::opens_outside(path);
    let mut choices = Vec::new();
    if !is_folder(path) && (text || !local && previewable(path)) {
        choices.push(OpenWith::Preview);
    }
    if local {
        if !is_folder(path) && !files::runs(path) {
            choices.push(OpenWith::Default);
        }
        if text {
            choices.push(OpenWith::Editor);
        }
        choices.push(OpenWith::Reveal);
    }
    choices.push(OpenWith::Copy);
    choices
}

/// What a click does; `edit` is one with Ctrl or Cmd held.
pub fn click(path: &str, local: bool, edit: bool) -> OpenWith {
    if is_network_path(path) {
        // Only the menu, which shows the whole address, reaches for another server.
        return OpenWith::Copy;
    }
    let choices = choices(path, local);
    let has = |choice: OpenWith| choices.contains(&choice);
    if edit && has(OpenWith::Editor) {
        OpenWith::Editor
    } else if has(OpenWith::Preview) {
        OpenWith::Preview
    } else if local && files::opens_outside(path) {
        OpenWith::Default
    } else if local {
        OpenWith::Reveal
    } else {
        OpenWith::Copy
    }
}

#[cfg(test)]
mod tests {
    use super::{OpenWith::*, *};

    #[test]
    fn a_file_offers_what_suits_it() {
        for (path, local, offered, clicked, edited) in [
            (
                "a.rs",
                true,
                vec![Preview, Default, Editor, Reveal, Copy],
                Preview,
                Editor,
            ),
            (
                "a.html",
                true,
                vec![Preview, Default, Editor, Reveal, Copy],
                Preview,
                Editor,
            ),
            (
                "a.png",
                true,
                vec![Preview, Default, Editor, Reveal, Copy],
                Preview,
                Editor,
            ),
            ("a.pdf", true, vec![Default, Reveal, Copy], Default, Default),
            (
                "A.DOCX",
                true,
                vec![Default, Reveal, Copy],
                Default,
                Default,
            ),
            ("a.zip", true, vec![Default, Reveal, Copy], Reveal, Reveal),
            // What the system would run is never handed to it.
            (
                "a.sh",
                true,
                vec![Preview, Editor, Reveal, Copy],
                Preview,
                Editor,
            ),
            ("a.exe", true, vec![Reveal, Copy], Reveal, Reveal),
            ("src/", true, vec![Editor, Reveal, Copy], Reveal, Editor),
            ("a.rs", false, vec![Preview, Copy], Preview, Preview),
            ("a.pdf", false, vec![Preview, Copy], Preview, Preview),
            ("a.zip", false, vec![Copy], Copy, Copy),
        ] {
            assert_eq!(choices(path, local), offered, "{path} {local}");
            assert_eq!(click(path, local, false), clicked, "{path} {local}");
            assert_eq!(click(path, local, true), edited, "{path} {local}");
        }
        assert_eq!(click(r"\\server\share\a.pdf", true, false), Copy);
        assert_eq!(Default.label("x/index.html"), "open.browser");
        assert_eq!(Default.label("a.pdf"), "open.default");
    }
}
