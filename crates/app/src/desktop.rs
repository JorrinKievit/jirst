//! Messages in the notification centre of the system. GPUI shows them. This has what it can't do.

use std::path::Path;

use gpui_kit::{App, AppContext, Task};
use jirst_core::session::NAME;

/// Windows puts windows with the same one together on the taskbar.
const ID: &str = match option_env!("JIRST_RELEASE") {
    Some(_) => "Jirst.Jirst",
    None => "Jirst.Dev",
};

/// The button on a message.
pub const READ: &str = "read";
/// The tag of the message that someone sends to see what it looks like.
pub const TEST: &str = "test";

/// Says who the messages are from. `dir` gets the picture beside the name. Call it once, before
/// the first message.
pub fn init(dir: &Path, cx: &App) {
    cx.set_app_identity(ID, NAME);
    #[cfg(windows)]
    windows::register(ID, dir);
    #[cfg(not(windows))]
    let _ = dir;
}

/// Removes every message, also those from before a restart. Windows can't take away one of those
/// alone, because GPUI only knows the ones it showed itself.
pub fn clear(cx: &App) -> Task<()> {
    // Windows can handle messages of the window while it does this, and those need the app.
    cx.background_spawn(async {
        #[cfg(windows)]
        windows::clear(ID);
    })
}

#[cfg(windows)]
mod windows {
    use std::path::Path;

    use windows::UI::Notifications::ToastNotificationManager;

    /// Without it, the messages only have no picture.
    pub fn register(id: &str, dir: &Path) {
        let picture = dir.join("jirst.png");
        if !picture.exists()
            && std::fs::write(&picture, include_bytes!("../assets/logo.png")).is_err()
        {
            return;
        }
        let key = format!(r"Software\Classes\AppUserModelId\{id}");
        let _ = windows_registry::CURRENT_USER
            .create(key)
            .and_then(|key| key.set_string("IconUri", picture.to_string_lossy()));
    }

    /// It fails when Windows doesn't know Jirst yet, and then there are none.
    pub fn clear(id: &str) {
        let _ =
            ToastNotificationManager::History().and_then(|history| history.ClearWithId(&id.into()));
    }
}
