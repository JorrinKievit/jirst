//! Icons and pictures inside the program.

use std::borrow::Cow;

use gpui_kit::{
    AssetSource, SharedString,
    assets::{Assets, icon_assets},
};

// GPUI Kit's own components bring about a hundred icons. These come on top.
icon_assets!(
    ExtraIcons,
    [
        Archive,
        ArchiveRestore,
        ArrowUpToLine,
        AtSign,
        Baseline,
        Bell,
        BellOff,
        Bold,
        Bookmark,
        Bug,
        CalendarRange,
        ChartColumn,
        ChartGantt,
        ChartPie,
        ChevronsDown,
        ChevronsDownUp,
        ChevronsLeftRight,
        ChevronsRightLeft,
        ChevronsUp,
        ChevronsUpDown,
        CircleMinus,
        CircleX,
        Clock,
        Code,
        Columns2,
        CopyPlus,
        CornerDownRight,
        CornerLeftUp,
        Download,
        Equal,
        Eye,
        EyeOff,
        FaceSlightlySmiling,
        Flag,
        FlagOff,
        FolderInput,
        Funnel,
        GitBranch,
        GitCommitHorizontal,
        GitMerge,
        GitPullRequest,
        GitPullRequestClosed,
        Globe,
        GripVertical,
        Hash,
        Heading1,
        Heading2,
        Heading3,
        Heading4,
        Heading5,
        Heading6,
        Image,
        ImageOff,
        Italic,
        LayoutDashboard,
        LayoutGrid,
        Lightbulb,
        Link,
        List,
        ListChecks,
        ListOrdered,
        ListTree,
        Lock,
        LockOpen,
        Maximize2,
        MessageSquare,
        Milestone,
        Minimize2,
        Palette,
        Paperclip,
        Pause,
        Pencil,
        Pilcrow,
        Pin,
        Play,
        Presentation,
        Puzzle,
        Repeat,
        Settings2,
        Share2,
        SkipForward,
        SlidersHorizontal,
        Split,
        SquareCheck,
        StickyNote,
        Strikethrough,
        Table,
        Tag,
        TextQuote,
        ThumbsDown,
        ThumbsUp,
        Trash,
        TrendingDown,
        TrendingUp,
        Unlink,
        UserPlus,
        Users,
        Volume2,
        VolumeX,
        X,
        Zap,
        ZoomOut,
    ]
);

/// The icon of the app.
pub const LOGO: &str = "logo.svg";

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        if path == LOGO {
            let logo = include_bytes!("../assets/logo.svg");
            return Ok(Some(Cow::Borrowed(logo)));
        }
        match ExtraIcons.load(path)? {
            Some(icon) => Ok(Some(icon)),
            None => Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        let mut paths = Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A missing icon draws nothing, without an error.
    #[test]
    fn every_icon_is_there() {
        let src = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
        let files = [
            src.to_string(),
            format!("{src}/all_work"),
            format!("{src}/board"),
            format!("{src}/create"),
            format!("{src}/editor"),
            format!("{src}/panel"),
            format!("{src}/plan"),
            format!("{src}/edit"),
            format!("{src}/fields"),
            format!("{src}/filters"),
            format!("{src}/space"),
            format!("{src}/space/list"),
            format!("{src}/reports"),
            format!("{src}/notifications"),
        ]
        .map(|dir| {
            let files = std::fs::read_dir(dir).unwrap();
            files.map(|file| file.unwrap().path()).collect::<Vec<_>>()
        });
        let files = files.concat().into_iter().filter(|path| path.is_file());
        for source in files.map(|path| std::fs::read_to_string(path).unwrap()) {
            for rest in source.split("IconName::").skip(1) {
                let end = rest.find(|c: char| !c.is_alphanumeric());
                // The text above, and imports.
                if end == Some(0) {
                    continue;
                }
                let mut path = String::from("icons/");
                for (at, c) in rest[..end.unwrap()].char_indices() {
                    if at > 0 && (c.is_uppercase() || c.is_numeric()) {
                        path.push('-');
                    }
                    path.push(c.to_ascii_lowercase());
                }
                path += ".svg";
                assert!(AppAssets.load(&path).unwrap().is_some(), "{path}");
            }
        }
    }
}
