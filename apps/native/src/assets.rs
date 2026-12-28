//! The kit's icons plus Verre's own agent marks.

use std::borrow::Cow;

use gpui_kit::{AssetSource, SharedString};

macro_rules! embed {
    ($($name:literal),* $(,)?) => {
        &[$((concat!("agents/", $name), include_bytes!(concat!("../assets/agents/", $name)))),*]
    };
}

const AGENTS: &[(&str, &[u8])] = embed![
    "amp.svg",
    "amp.dark.svg",
    "antigravity.png",
    "auggie.svg",
    "claude.svg",
    "claude.dark.svg",
    "cline.svg",
    "codebuddy.svg",
    "codebuddy.dark.svg",
    "codex.svg",
    "copilot.svg",
    "cursor.svg",
    "deepseek.svg",
    "deepseek.dark.svg",
    "devin.svg",
    "devin.dark.svg",
    "droid.svg",
    "gemini.svg",
    "gemini.dark.svg",
    "goose.svg",
    "grok.svg",
    "kilo.svg",
    "kimi.svg",
    "kiro.svg",
    "kiro.dark.svg",
    "opencode.svg",
    "pi.svg",
    "qwen-code.svg",
    "qwen-code.dark.svg",
    "rovo.svg",
    "trae.svg",
    "trae.dark.svg",
    "vibe.svg",
    "vibe.dark.svg",
];

// The lucide icons the views use beyond the kit's default bundle; a test checks none is missing.
gpui_kit::assets::icon_assets!(
    Lucide,
    [
        AppWindow,
        Archive,
        ArchiveRestore,
        AtSign,
        Brain,
        Circle,
        FolderGit2,
        ChevronsDownUp,
        ChevronsUpDown,
        CircleArrowUp,
        CircleCheck,
        CircleDashed,
        CircleDot,
        Check,
        Copy,
        Code,
        Command,
        CornerDownLeft,
        CornerDownRight,
        CornerLeftUp,
        Download,
        Expand,
        Eye,
        TextWrap,
        FileDiff,
        FilePen,
        FileUp,
        FolderInput,
        FolderMinus,
        FolderPlus,
        FolderX,
        Gauge,
        GitBranch,
        GitFork,
        Image,
        ImagePlus,
        Keyboard,
        KeyRound,
        Layers,
        ListFilter,
        Lock,
        LogIn,
        MessageCircleQuestionMark,
        MessageSquare,
        Monitor,
        Moon,
        Paintbrush,
        PanelLeft,
        Pencil,
        Plus,
        Pin,
        PinOff,
        Plug,
        Puzzle,
        Quote,
        RotateCcw,
        RotateCcwClock,
        Save,
        ScrollText,
        Send,
        Server,
        Shield,
        ShieldOff,
        Slash,
        SlidersHorizontal,
        Smartphone,
        Sparkles,
        SquareArrowOutUpRight,
        SquareCheck,
        SquarePen,
        Sun,
        Trash,
        TriangleAlert,
        Unplug,
        WifiOff,
        Workflow,
        Wrench,
        X,
        ZoomIn,
        ZoomOut,
    ]
);

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        if path == "verre.svg" {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/verre.svg"))));
        }
        if path == "grain.svg" {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/grain.svg"))));
        }
        if let Some((_, bytes)) = AGENTS.iter().find(|(name, _)| *name == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some(icon) = Lucide.load(path)? {
            return Ok(Some(icon));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}

/// The path of an agent's mark, and whether it carries its own colours.
pub fn agent_mark(agent_id: &str, dark: bool) -> Option<(SharedString, bool)> {
    let find = |name: String| AGENTS.iter().find(|(known, _)| *known == name);
    if agent_id == "antigravity" {
        return Some(("agents/antigravity.png".into(), true));
    }
    let colored_dark = find(format!("agents/{agent_id}.dark.svg"));
    if dark && let Some((path, _)) = colored_dark {
        return Some(((*path).into(), true));
    }
    find(format!("agents/{agent_id}.svg")).map(|(path, _)| ((*path).into(), colored_dark.is_some()))
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, fs, path::Path};

    use super::*;

    /// Words the views use that happen to be lucide names too.
    const NOT_ICONS: [&str; 10] = [
        "rose", "ratio", "percent", "space", "shell", "diff", "tag", "type", "key", "target",
    ];

    /// Every string in the views that names a lucide icon must load.
    #[test]
    fn every_icon_the_views_name_is_embedded() {
        let lucide: HashSet<String> = gpui_kit::assets::AllAssets::iter()
            .filter_map(|path| {
                Some(
                    path.strip_prefix("icons/")?
                        .strip_suffix(".svg")?
                        .to_owned(),
                )
            })
            .collect();
        let views = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui");
        let views = [views.join("settings"), views];
        let mut missing = Vec::new();
        for entry in views.iter().flat_map(|dir| fs::read_dir(dir).unwrap()) {
            let path = entry.unwrap().path();
            if path.is_dir() {
                continue;
            }
            let source = fs::read_to_string(path).unwrap();
            for literal in source.split('"').skip(1).step_by(2) {
                let path = format!("icons/{literal}.svg");
                if lucide.contains(literal)
                    && !NOT_ICONS.contains(&literal)
                    && !matches!(Assets.load(&path), Ok(Some(_)))
                {
                    missing.push(literal.to_owned());
                }
            }
        }
        assert!(missing.is_empty(), "icons not embedded: {missing:?}");
    }
}
