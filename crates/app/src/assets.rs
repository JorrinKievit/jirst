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
        AppWindow,
        Archive,
        ArchiveRestore,
        ArrowUpToLine,
        AtSign,
        Baseline,
        Bell,
        BellOff,
        Bold,
        Bookmark,
        Bot,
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
        Database,
        FileText,
        Newspaper,
        Shapes,
        TableOfContents,
        ArrowDownWideNarrow,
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
        GitCompare,
        GitCommitHorizontal,
        GitMerge,
        GitPullRequest,
        GitPullRequestClosed,
        Globe,
        GripVertical,
        Hash,
        Heading,
        Heading1,
        Heading2,
        Heading3,
        Heading4,
        Heading5,
        Heading6,
        Image,
        ImageOff,
        Italic,
        Kanban,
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
        MessageSquareText,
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
        QrCode,
        Spotlight,
        Moon,
        Puzzle,
        Repeat,
        RotateCcwClock,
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
        TextCursorInput,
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
        Columns3,
        GripHorizontal,
        ListIndentDecrease,
        ListIndentIncrease,
        PinOff,
        Redo2,
        TextAlignCenter,
        TextAlignEnd,
        TextAlignStart,
        Upload,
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
        let (mut dirs, mut files) = (vec![std::path::PathBuf::from(src)], Vec::new());
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                // Nobody sees the icons of tests.
                if path.file_stem().is_some_and(|name| name == "tests") {
                    continue;
                }
                let list = if path.is_dir() { &mut dirs } else { &mut files };
                list.push(path);
            }
        }
        for path in files {
            let source = std::fs::read_to_string(path).unwrap();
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
