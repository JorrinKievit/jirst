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
