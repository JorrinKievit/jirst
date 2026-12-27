//! Several files on their way to a new folder in Downloads, and the line that says how far that is.

use std::path::PathBuf;

use gpui_kit::{
    App, AppContext, Context, Entity, IntoElement, Render, Role, SharedString, Task, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
    },
    div,
    prelude::*,
};
use jirst_core::files;

use crate::theme::ActiveRoles;

/// Gets the bytes of a file away from the screen, or says why not.
pub(crate) type Reading = Box<dyn FnOnce() -> Result<Vec<u8>, String> + Send>;
/// Asked when it is the turn of the file, because it can be somewhere else by then.
pub(crate) type Get = Box<dyn FnOnce(&App) -> Reading>;

pub(crate) struct SavingAll {
    folder: Option<PathBuf>,
    done: usize,
    total: usize,
    /// The names of those that aren't there, and why the last one isn't.
    failed: Vec<SharedString>,
    why: SharedString,
    state: Saving,
    _task: Task<()>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Saving {
    Busy,
    Stopped,
    Ended,
    /// Someone read how it went.
    Closed,
}

impl SavingAll {
    /// `name` is for the folder.
    pub fn start(
        name: &str,
        downloads: Option<PathBuf>,
        all: Vec<(SharedString, Get)>,
        cx: &mut App,
    ) -> Entity<SavingAll> {
        let made = downloads.ok_or("Jirst can't find Downloads".to_string());
        let made = made.and_then(|downloads| {
            files::new_folder(&downloads, name)
                .map_err(|error| format!("Can't make a folder in Downloads: {error}"))
        });
        cx.new(|cx| {
            let mut saving = SavingAll {
                folder: None,
                done: 0,
                total: all.len(),
                failed: Vec::new(),
                why: SharedString::default(),
                state: Saving::Busy,
                _task: Task::ready(()),
            };
            match made {
                Ok(folder) => saving.save(folder, all, cx),
                Err(why) => (saving.state, saving.why) = (Saving::Ended, why.into()),
            }
            saving
        })
    }

    pub fn is_busy(&self) -> bool {
        self.state == Saving::Busy
    }

    fn save(&mut self, folder: PathBuf, all: Vec<(SharedString, Get)>, cx: &mut Context<Self>) {
        self.folder = Some(folder.clone());
        self._task = cx.spawn(async move |this, cx| {
            for (name, get) in all {
                let Ok(reading) = this.update(cx, |_, cx| get(cx)) else {
                    return;
                };
                let (folder, file) = (folder.clone(), name.clone());
                let saved = cx.background_spawn(async move {
                    files::save(&folder, &file, &reading()?).map_err(|error| error.to_string())
                });
                let saved = saved.await;
                let told = this.update(cx, |this, cx| {
                    this.done += 1;
                    if let Err(why) = saved {
                        this.failed.push(name);
                        this.why = why.into();
                    }
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.state = Saving::Ended;
                match this.failed.len() < this.total {
                    true => cx.open_with_system(&folder),
                    // It is empty, or it wouldn't go.
                    false => drop(std::fs::remove_dir(&folder)),
                }
                cx.notify();
            });
        });
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        self.state = Saving::Stopped;
        self._task = Task::ready(());
        if let Some(folder) = self.folder.as_ref().filter(|_| self.done == 0) {
            let _ = std::fs::remove_dir(folder);
        }
        cx.notify();
    }

    fn text(&self) -> String {
        let folder = self.folder.as_ref().and_then(|it| it.file_name());
        let folder = folder.unwrap_or_default().to_string_lossy();
        let (saved, total) = (self.done - self.failed.len(), self.total);
        match self.state {
            Saving::Closed => String::new(),
            Saving::Busy => format!("Downloading {} of {total}", (self.done + 1).min(total)),
            Saving::Stopped => match saved {
                0 => "Stopped".into(),
                _ => format!("Stopped. {saved} of {total} are in {folder}"),
            },
            Saving::Ended if self.failed.is_empty() => match &*self.why {
                "" => format!("Saved in {folder}"),
                why => why.into(),
            },
            Saving::Ended => {
                let names = self.failed.join(", ");
                let rest = match saved {
                    0 => String::new(),
                    _ => format!(". The rest is in {folder}"),
                };
                format!("Can't download {names}: {}{rest}", self.why)
            }
        }
    }
}

impl Render for SavingAll {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.state == Saving::Closed {
            return div().into_any_element();
        }
        let text = SharedString::from(self.text());
        let is_wrong = self.state == Saving::Ended && !self.why.is_empty();
        let button = |id: &'static str, label: &'static str| {
            Button::new(id).link().xsmall().flex_shrink_0().label(label)
        };
        let act = match self.state {
            Saving::Busy => {
                button("stop-all", "Stop").on_click(cx.listener(|this, _, _, cx| this.stop(cx)))
            }
            // The same button, so it keeps the keyboard.
            _ => button("stop-all", "Close").on_click(cx.listener(|this, _, window, cx| {
                // It goes away.
                window.focus_next(cx);
                this.state = Saving::Closed;
                cx.notify();
            })),
        };
        let icon = Icon::new(IconName::CircleX).size_3().flex_shrink_0();
        let line = h_flex()
            .gap_2()
            .text_xs()
            .text_color(cx.roles().text_muted)
            .when(is_wrong, |line| {
                line.text_color(cx.roles().danger).child(icon)
            })
            .child(
                div()
                    .id("saving-all")
                    .role(Role::Status)
                    .aria_label(text.clone())
                    .test_support()
                    .min_w_0()
                    .child(text),
            )
            .child(act);
        line.into_any_element()
    }
}
