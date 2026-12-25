//! Keeps the screen on. What GPUI has for that only keeps the computer from sleeping, and the
//! screen still goes off.

use std::process::{Child, Command, Stdio};

use gpui_kit::{App, Task};

/// The screen stays on for as long as this is there.
pub struct Awake {
    /// Of the computer itself.
    _computer: Task<()>,
    /// A program of the system that does it, and stops by itself when Jirst does.
    screen: Option<Child>,
    /// Gone together with this, which ends what Linux was asked.
    _asked: Option<async_channel::Sender<()>>,
}

const WHY: &str = "A wallboard is on the screen";

impl Awake {
    pub fn start(cx: &App) -> Awake {
        let computer = cx.prevent_idle_sleep(WHY);
        let computer = cx.spawn(async move |_| {
            let _computer = computer.await;
            std::future::pending::<()>().await
        });
        // A test must not start programs.
        let command = match cfg!(test) {
            true => None,
            false => command(),
        };
        let screen = command.and_then(|mut command| {
            let command = command.stdin(Stdio::null()).stdout(Stdio::null());
            command.stderr(Stdio::null()).spawn().ok()
        });
        Awake {
            _computer: computer,
            screen,
            _asked: ask(cx),
        }
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        if let Some(mut screen) = self.screen.take() {
            let _ = screen.kill();
            let _ = screen.wait();
        }
    }
}

/// 0x80000003 is on until further notice, for the computer and the screen. It counts as long as
/// that program runs.
#[cfg(windows)]
fn command() -> Option<Command> {
    use std::os::windows::process::CommandExt;

    const NO_WINDOW: u32 = 0x0800_0000;
    let script = format!(
        "$it = Add-Type -PassThru -Name Screen -Namespace Jirst -MemberDefinition \
         '[DllImport(\"kernel32.dll\")] public static extern uint SetThreadExecutionState(uint f);'; \
         [void]$it::SetThreadExecutionState(2147483651); Wait-Process -Id {}",
        std::process::id()
    );
    let mut command = Command::new("powershell.exe");
    command.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
    command.creation_flags(NO_WINDOW);
    Some(command)
}

#[cfg(target_os = "macos")]
fn command() -> Option<Command> {
    let mut command = Command::new("caffeinate");
    command.args(["-di", "-w", &std::process::id().to_string()]);
    Some(command)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn command() -> Option<Command> {
    None
}

/// Asks the desktop.
#[cfg(target_os = "linux")]
fn ask(cx: &App) -> Option<async_channel::Sender<()>> {
    use ashpd::desktop::inhibit::{InhibitFlags, InhibitOptions, InhibitProxy};

    if cfg!(test) {
        return None;
    }
    let (sender, over) = async_channel::bounded::<()>(1);
    let asking = cx.background_executor().spawn(async move {
        let proxy = InhibitProxy::new().await?;
        let options = InhibitOptions::default().set_reason(WHY);
        let request = proxy.inhibit(None, InhibitFlags::Idle.into(), options);
        let request = request.await?;
        // Nobody sends anything. It ends when the other side is gone.
        let _ = over.recv().await;
        request.close().await
    });
    // A desktop without this can't be told.
    asking.detach();
    Some(sender)
}

#[cfg(not(target_os = "linux"))]
fn ask(_: &App) -> Option<async_channel::Sender<()>> {
    None
}
