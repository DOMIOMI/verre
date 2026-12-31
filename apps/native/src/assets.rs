//! The kit's icons, Verre's own agent marks and the bundled Inter.

use std::{borrow::Cow, sync::LazyLock};

use gpui_kit::{AssetSource, SharedString};

macro_rules! embed {
    ($($name:literal),* $(,)?) => {
        &[$((concat!("agents/", $name), include_bytes!(concat!("../assets/agents/", $name)))),*]
    };
}

const AGENTS: &[(&str, &[u8])] = embed![
    "amp.svg",
    "antigravity.png",
    "auggie.svg",
    "claude.svg",
    "cline.svg",
    "codebuddy.svg",
    "codex.svg",
    "copilot.svg",
    "cursor.svg",
    "deepseek.svg",
    "devin.svg",
    "droid.svg",
    "gemini.svg",
    "goose.svg",
    "grok.svg",
    "kilo.svg",
    "kimi.svg",
    "kiro.svg",
    "kiro.dark.svg",
    "opencode.svg",
    "pi.svg",
    "qwen-code.svg",
    "rovo.svg",
    "trae.svg",
    "vibe.svg",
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
        Columns2,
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
        ListTodo,
        Lightbulb,
        Lock,
        LogIn,
        MessageCircleQuestionMark,
        MessageSquare,
        MessageSquareWarning,
        Monitor,
        Moon,
        OctagonAlert,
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
        ShieldQuestionMark,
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

const INTER: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");
const INTER_BOLD: &[u8] = include_bytes!("../assets/fonts/Inter-Bold.ttf");

/// The web bundles Inter too, so text looks the same on every system.
pub fn fonts() -> Vec<Cow<'static, [u8]>> {
    vec![
        Cow::Borrowed(INTER),
        Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Inter-SemiBold.ttf")),
        Cow::Borrowed(INTER_BOLD),
    ]
}

/// The web and T3 Code draw lucide with a 1.75 stroke rather than its default 2.
fn thinned(icon: Cow<'static, [u8]>) -> Cow<'static, [u8]> {
    const DEFAULT: &str = "stroke-width=\"2\"";
    match std::str::from_utf8(&icon) {
        Ok(svg) if svg.contains(DEFAULT) => {
            Cow::Owned(svg.replace(DEFAULT, "stroke-width=\"1.75\"").into_bytes())
        }
        _ => icon,
    }
}

/// The Antigravity bitmap at about twice the sizes it is shown at: GPUI samples a picture
/// without mipmaps, so shrinking the original would come out jagged.
fn antigravity(size: u32) -> Vec<u8> {
    let source = include_bytes!("../assets/agents/antigravity.png");
    let resized = image::load_from_memory(source).ok().and_then(|picture| {
        let filter = image::imageops::FilterType::Lanczos3;
        let small = image::imageops::resize(&picture.to_rgba8(), size, size, filter);
        let mut bytes = std::io::Cursor::new(Vec::new());
        small.write_to(&mut bytes, image::ImageFormat::Png).ok()?;
        Some(bytes.into_inner())
    });
    resized.unwrap_or_else(|| source.to_vec())
}

static ANTIGRAVITY: LazyLock<Vec<u8>> = LazyLock::new(|| antigravity(32));
static ANTIGRAVITY_LARGE: LazyLock<Vec<u8>> = LazyLock::new(|| antigravity(48));

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        if path == "verre.svg" {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/verre.svg"))));
        }
        if path == "grain.svg" {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/grain.svg"))));
        }
        // The composer's own arrow and square, as the web draws them.
        if path == "send.svg" {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/send.svg"))));
        }
        if path == "stop.svg" {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/stop.svg"))));
        }
        // SVG text is set by a renderer that knows the installed fonts and two files it asks for
        // by these names. It takes a font's name from the file, so diagrams get Inter as well.
        if path == "fonts/ibm-plex-sans/IBMPlexSans-Regular.ttf" {
            return Ok(Some(Cow::Borrowed(INTER)));
        }
        if path == "fonts/lilex/Lilex-Regular.ttf" {
            return Ok(Some(Cow::Borrowed(INTER_BOLD)));
        }
        if path == "agents/antigravity.png" {
            return Ok(Some(Cow::Borrowed(&ANTIGRAVITY)));
        }
        if path == "agents/antigravity-large.png" {
            return Ok(Some(Cow::Borrowed(&ANTIGRAVITY_LARGE)));
        }
        if let Some((_, bytes)) = AGENTS.iter().find(|(name, _)| *name == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        // The kit's spinners draw lucide's spokes; the web spins its ring arc.
        let path = if path == "icons/loader.svg" {
            "icons/loader-circle.svg"
        } else {
            path
        };
        if let Some(icon) = Lucide.load(path)? {
            return Ok(Some(thinned(icon)));
        }
        Ok(gpui_kit::assets::Assets.load(path)?.map(thinned))
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}

/// How an agent's mark is painted.
#[derive(Debug, PartialEq)]
pub enum Mark {
    /// In the text colour.
    Plain(SharedString),
    /// In its one colour.
    Tinted(SharedString, u32),
    /// With the several colours it carries.
    Picture(SharedString),
}

/// The marks of one colour, light and dark, as the generator read them.
static TINTS: LazyLock<Vec<(String, u32, u32)>> = LazyLock::new(|| {
    let index: serde_json::Value =
        serde_json::from_str(include_str!("../assets/agents/index.json")).unwrap_or_default();
    let color = |value: &serde_json::Value| {
        u32::from_str_radix(value.as_str()?.strip_prefix('#')?, 16).ok()
    };
    index["agents"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|agent| {
            let id = agent["id"].as_str()?.to_owned();
            Some((id, color(&agent["tint"][0])?, color(&agent["tint"][1])?))
        })
        .collect()
});

/// An agent's mark, at the size in design pixels it is shown at.
pub fn agent_mark(agent_id: &str, dark: bool, size: f32) -> Option<Mark> {
    let find = |name: String| AGENTS.iter().find(|(known, _)| *known == name);
    if agent_id == "antigravity" {
        let large = if size > 16. { "-large" } else { "" };
        return Some(Mark::Picture(
            format!("agents/antigravity{large}.png").into(),
        ));
    }
    let (path, _) = find(format!("agents/{agent_id}.svg"))?;
    if let Some((_, light, night)) = TINTS.iter().find(|(id, ..)| id == agent_id) {
        let color = if dark { *night } else { *light };
        return Some(Mark::Tinted((*path).into(), color));
    }
    let Some((night, _)) = find(format!("agents/{agent_id}.dark.svg")) else {
        return Some(Mark::Plain((*path).into()));
    };
    let path = if dark { night } else { path };
    Some(Mark::Picture((*path).into()))
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, fs, path::Path};

    use super::*;

    #[test]
    fn marks_of_one_colour_are_tinted_and_the_rest_keep_theirs() {
        assert_eq!(
            agent_mark("claude", true, 16.),
            Some(Mark::Tinted("agents/claude.svg".into(), 0xd97757))
        );
        assert_eq!(
            agent_mark("devin", true, 16.),
            Some(Mark::Tinted("agents/devin.svg".into(), 0x60a5fa))
        );
        assert_eq!(
            agent_mark("kiro", true, 16.),
            Some(Mark::Picture("agents/kiro.dark.svg".into()))
        );
        assert_eq!(
            agent_mark("codex", false, 16.),
            Some(Mark::Plain("agents/codex.svg".into()))
        );
        assert_eq!(agent_mark("custom", false, 16.), None);
    }

    #[test]
    fn lucide_is_drawn_with_the_webs_stroke() {
        let icon = Assets.load("icons/check.svg").unwrap().unwrap();
        let icon = std::str::from_utf8(&icon).unwrap();
        assert!(icon.contains("stroke-width=\"1.75\""), "{icon}");
    }

    #[test]
    fn spinners_draw_the_webs_ring() {
        let spinner = Assets.load("icons/loader.svg").unwrap().unwrap();
        let ring = Assets.load("icons/loader-circle.svg").unwrap().unwrap();
        assert_eq!(spinner, ring);
    }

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
