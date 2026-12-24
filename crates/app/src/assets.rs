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
        Bookmark,
        Bug,
        ChevronsDown,
        ChevronsLeftRight,
        ChevronsRightLeft,
        ChevronsUp,
        CornerDownRight,
        Equal,
        SquareCheck,
        X,
        Zap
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
        for source in [
            include_str!("board.rs"),
            include_str!("board/card.rs"),
            include_str!("sample.rs"),
            include_str!("shell.rs"),
            include_str!("ui.rs"),
        ] {
            for rest in source.split("IconName::").skip(1) {
                let end = rest.find(|c: char| !c.is_alphanumeric());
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
