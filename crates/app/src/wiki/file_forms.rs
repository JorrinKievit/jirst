//! What someone does with the files of a page in a dialog, and adding files: from a button, by
//! dragging and by pasting.

use std::{collections::HashSet, path::PathBuf};

use chrono::Utc;
use gpui_kit::{
    App, AppContext, Context, Entity, Focusable, FontWeight, IntoElement, PathPromptOptions,
    Render, SharedString, Subscription, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Icon, Sizable, WindowExt,
        button::{Button, ButtonVariant, ButtonVariants},
        dialog::{DialogButtonProps, DialogEntrance},
        h_flex,
        input::{Input, InputEvent, InputState},
        list::List,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    edits::name_in_jira,
    store::StoreError,
    wiki::{
        FileOf, FilesOf, Kind, Store, WikiEvent,
        edits::{
            FileBytes, FileChange, FileRow, NotNow, StoppedAbout, StoppedFile, WikiState, label,
        },
    },
};
use serde_json::Value;

use super::{
    copy::WikiCopy, edit::NOT_NOW, links::with_shell, page_files::FilesPage, screens::WikiScreen,
};
use crate::{
    editor::RichTextEvent,
    fields::choice::Pick,
    message::Notification,
    new_files,
    reports::source::Choosing,
    screens::Screen,
    shell::Shell,
    theme::ActiveRoles,
    ui::{problem, wrong},
};

const NO_FOLDERS: &str = "Confluence doesn't take folders";

/// A file that someone wants on a page.
pub(super) struct Adding {
    pub name: String,
    pub from: From,
}

pub(super) enum From {
    Path(PathBuf),
    Picture(Vec<u8>),
}

/// The files of a drop or paste, and what is wrong with the rest.
pub(super) fn read(files: RichTextEvent) -> (Vec<Adding>, Vec<String>) {
    let (mut all, mut problems) = (Vec::new(), Vec::new());
    match files {
        RichTextEvent::Files(paths) => {
            for path in paths {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let name = name_in_jira(name.trim());
                if !path.is_dir() {
                    let from = From::Path(path);
                    all.push(Adding { name, from });
                } else if !problems.iter().any(|it| it == NO_FOLDERS) {
                    problems.push(NO_FOLDERS.into());
                }
            }
        }
        RichTextEvent::Picture(image) => match new_files::name_for(&image) {
            Ok(name) => all.push(Adding {
                name,
                from: From::Picture(image.bytes),
            }),
            Err(why) => problems.push(why),
        },
        _ => {}
    }
    (all, problems)
}

impl From {
    pub fn bytes(&self) -> FileBytes<'_> {
        match self {
            From::Path(path) => FileBytes::Path(path),
            From::Picture(bytes) => FileBytes::Here(bytes),
        }
    }
}

/// Puts files in the queue, each as a new version when it says of which. Gives what went wrong.
fn store(
    store: &mut Store,
    page: u64,
    all: Vec<(Adding, Option<FileOf>)>,
) -> Result<Vec<String>, StoreError> {
    let mut problems = Vec::new();
    for (Adding { name, from }, version_of) in all {
        let bytes = from.bytes();
        let done = match &version_of {
            Some(file) => store.add_version(file, bytes, Utc::now()),
            None => store.add_file(page, &name, bytes, Utc::now()),
        };
        if let Err(error) = done {
            problems.push(format!("{name}: {error}"));
        }
    }
    Ok(problems)
}

/// What a message says of what stopped on one page.
fn said_of(all: &[StoppedFile]) -> String {
    let files: HashSet<&str> = all.iter().map(|it| &*it.file).collect();
    let (1, Some(one)) = (files.len(), all.first()) else {
        return format!(
            "Changes of {} files aren't saved in Confluence",
            files.len()
        );
    };
    let what = match one.about {
        StoppedAbout::File => format!("{} isn't saved in Confluence", one.name),
        StoppedAbout::Change => format!("The change of {} isn't saved in Confluence", one.name),
        StoppedAbout::Delete => format!("{} isn't deleted in Confluence", one.name),
    };
    match &one.state {
        WikiState::Refused(why) => format!("{what}. {why}"),
        _ => format!("{what}, as far as Jirst can see"),
    }
}

impl Shell {
    /// Adds dropped or pasted files to a page. Asks what to do with those whose name is there.
    pub(super) fn add_wiki_files(
        &mut self,
        page: u64,
        files: RichTextEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let there = self
            .wiki
            .copy
            .read_soon(move |store| store.file_rows(FilesOf::Page(page)), cx);
        let reading = cx.background_spawn(async move { read(files) });
        cx.spawn_in(window, async move |shell, cx| {
            let (all, problems) = reading.await;
            let there = there.await;
            let _ = shell.update_in(cx, |shell, window, cx| {
                if let Some(note) = new_files::problem_note(problems) {
                    shell.notify(note, cx);
                }
                let Ok(Some(there)) = there else {
                    return shell.notify(Notification::error(NOT_NOW), cx);
                };
                // One that isn't there yet has no versions, so then there are two of them.
                let there: Vec<FileOf> = there
                    .into_iter()
                    .filter(|it| !it.is_new())
                    .map(|it| it.file)
                    .collect();
                let same = |name: &str| {
                    let name = name.to_lowercase();
                    there.iter().find(|it| it.name.to_lowercase() == name)
                };
                let all: Vec<_> = all
                    .into_iter()
                    .map(|it| {
                        let same = same(&it.name).cloned();
                        (it, same)
                    })
                    .collect();
                match all.iter().any(|it| it.1.is_some()) {
                    true => ask_same_name(page, all, window, cx),
                    false => shell.store_wiki_files(page, all, cx),
                }
            });
        })
        .detach();
    }

    fn store_wiki_files(
        &mut self,
        page: u64,
        all: Vec<(Adding, Option<FileOf>)>,
        cx: &mut Context<Self>,
    ) {
        if all.is_empty() {
            return;
        }
        let added = match &all[..] {
            [(one, _)] => format!("Added {}", one.name),
            all => format!("Added {} files", all.len()),
        };
        self.change_wiki_files(
            move |it| store(it, page, all),
            move |shell, problems, cx| {
                if problems.is_empty() && !shell.shows_files_of(page, cx) {
                    let note = shell.with_files_of(page, Notification::success(added), cx);
                    shell.notify(note.autohide(true), cx);
                }
                if let Some(note) = new_files::problem_note(problems) {
                    shell.notify(note, cx);
                }
            },
            cx,
        );
    }

    /// Whether the list with the files of this page is on the screen, which says how they are.
    fn shows_files_of(&self, page: u64, cx: &App) -> bool {
        let list = self.screens.view();
        let list = list.and_then(|it| it.downcast::<FilesPage>().ok());
        list.is_some_and(|it| it.read(cx).page() == Some(page))
    }

    fn with_files_of(&self, page: u64, note: Notification, cx: &Context<Self>) -> Notification {
        let shell = cx.weak_entity();
        note.action(move |_, _, cx| {
            let shell = shell.clone();
            Button::new("show-files")
                .label("Show files")
                .on_click(cx.listener(move |note, _, window, cx| {
                    note.dismiss(window, cx);
                    let act =
                        move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                            let id = page.to_string();
                            shell.go(Screen::Wiki(WikiScreen::PageFiles { id }), window, cx);
                        };
                    with_shell(&shell, act, window, cx);
                }))
        })
    }

    /// Says what of the files doesn't go out by itself, once. Someone can be anywhere by then.
    pub(crate) fn tell_stopped_files(&self, cx: &mut Context<Self>) {
        let reading = self.wiki.copy.write(Store::files_that_stopped, cx);
        cx.spawn(async move |shell, cx| {
            let Some(Ok(all)) = reading.await else { return };
            let mut pages: Vec<(u64, Vec<StoppedFile>)> = Vec::new();
            for it in all {
                match pages.iter_mut().find(|(page, _)| *page == it.page) {
                    Some((_, files)) => files.push(it),
                    None => pages.push((it.page, vec![it])),
                }
            }
            let _ = shell.update(cx, |shell, cx| {
                for (page, files) in pages {
                    let note = Notification::error(said_of(&files));
                    shell.notify(shell.with_files_of(page, note, cx), cx);
                }
            });
        })
        .detach();
    }

    /// Changes something about files in the copy, and has sync send it.
    pub(super) fn change_wiki_files<T: Send + 'static>(
        &mut self,
        act: impl FnOnce(&mut Store) -> Result<T, StoreError> + Send + 'static,
        then: impl FnOnce(&mut Shell, T, &mut Context<Shell>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let writing = self.wiki.copy.write(act, cx);
        cx.spawn(async move |shell, cx| {
            let done = writing.await;
            let _ = shell.update(cx, |shell, cx| {
                shell.send_wiki_edits(cx);
                shell.on_wiki(WikiEvent::Edits, cx);
                match done {
                    Some(Ok(done)) => then(shell, done, cx),
                    _ => shell.notify(Notification::error(NOT_NOW), cx),
                }
            });
        })
        .detach();
    }

    /// "Add files".
    pub(super) fn choose_wiki_files(
        &mut self,
        page: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let choosing = new_files::choose(cx);
        cx.spawn_in(window, async move |shell, cx| {
            let paths = choosing.await;
            let _ = shell.update_in(cx, |shell, window, cx| {
                if !paths.is_empty() {
                    shell.add_wiki_files(page, RichTextEvent::Files(paths), window, cx);
                }
            });
        })
        .detach();
    }

    /// "Add a new version", whatever the name of the file on this computer is.
    pub(super) fn choose_wiki_version(&mut self, of: FileOf, cx: &mut Context<Self>) {
        let asking = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |shell, cx| {
            let paths = asking.await.ok().and_then(Result::ok).flatten();
            let Some(path) = paths.unwrap_or_default().pop() else {
                return;
            };
            let _ = shell.update(cx, |shell, cx| {
                let (page, name) = (of.page, of.name.clone());
                let from = From::Path(path);
                shell.store_wiki_files(page, vec![(Adding { name, from }, Some(of))], cx);
            });
        })
        .detach();
    }
}

// The questions.

fn ask_same_name(
    page: u64,
    all: Vec<(Adding, Option<FileOf>)>,
    window: &mut Window,
    cx: &mut Context<Shell>,
) {
    let names = all.iter().filter_map(|it| Some(&*it.1.as_ref()?.name));
    let names: Vec<&str> = names.collect();
    let title = match &names[..] {
        [one] => format!("{one} is on this page already"),
        all => format!("{} of these files are on this page already", all.len()),
    };
    let list = (names.len() > 1).then(|| SharedString::from(names.join(", ")));
    let shell = cx.weak_entity();
    let form = cx.new(|_| SameName {
        page,
        all: Some(all),
        list,
        shell,
    });
    window.open_dialog(cx, move |dialog, _, cx| {
        dialog
            .bg(cx.roles().menu)
            .title(title.clone())
            .entrance(DialogEntrance::None)
            .w(px(460.))
            .child(form.clone())
    });
}

struct SameName {
    page: u64,
    /// `None` after the answer.
    all: Option<Vec<(Adding, Option<FileOf>)>>,
    list: Option<SharedString>,
    shell: WeakEntity<Shell>,
}

impl SameName {
    fn answer(&mut self, keeps_both: bool, window: &mut Window, cx: &mut Context<Self>) {
        window.close_dialog(cx);
        let Some(mut all) = self.all.take() else {
            return;
        };
        if keeps_both {
            all.iter_mut().for_each(|it| it.1 = None);
        }
        let page = self.page;
        let act = move |shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>| {
            shell.store_wiki_files(page, all, cx);
        };
        with_shell(&self.shell, act, window, cx);
    }
}

impl Render for SameName {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_one = self.list.is_none();
        let (label, about) = match is_one {
            true => (
                "Add as new version",
                "As a new version, it takes the place of the file in the text. You can still open \
                 the old one.",
            ),
            false => (
                "Add as new versions",
                "As new versions, they take the place of those files in the text. You can still \
                 open the old ones.",
            ),
        };
        let list = self.list.clone().map(|it| {
            div()
                .id("same-names")
                .max_h(px(120.))
                .overflow_y_scroll()
                .child(it)
        });
        v_flex()
            .gap_4()
            .text_sm()
            .children(list)
            .child(div().text_color(cx.roles().text_muted).child(about))
            .child(
                h_flex()
                    .flex_wrap()
                    .justify_end()
                    .gap_2()
                    .child(cancel())
                    .child(
                        Button::new("keep-both")
                            .label("Keep both")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.answer(true, window, cx);
                            })),
                    )
                    .child(Button::new("add-versions").primary().label(label).on_click(
                        cx.listener(|this, _, window, cx| {
                            this.answer(false, window, cx);
                        }),
                    )),
            )
    }
}

fn cancel() -> Button {
    Button::new("cancel-file")
        .ghost()
        .label("Cancel")
        .on_click(|_, window, cx| window.close_dialog(cx))
}

/// Asks before it goes to the trash, and says so when the page shows it.
pub(super) fn ask_delete(
    row: &FileRow,
    copy: &WikiCopy,
    shell: &WeakEntity<Shell>,
    window: &mut Window,
    cx: &mut App,
) {
    let (file, shell) = (row.file.clone(), shell.clone());
    let looking = copy.read_soon(
        {
            let file = file.clone();
            move |store| store.is_file_used(&file)
        },
        cx,
    );
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        let used = looking.await;
        let about = match used {
            Ok(Some(true)) => {
                "The page shows this file, and then says that it is missing. Someone who \
                 administers the space can restore it from the trash in Confluence."
            }
            Ok(_) => {
                "It goes to the trash with its older versions. Someone who administers the space \
                 can restore it there, in Confluence."
            }
            Err(_) => {
                "Jirst can't see whether the page shows this file. If it does, the page then says \
                 that it is missing."
            }
        };
        let _ = handle.update(cx, |_, window, cx| {
            window.open_alert_dialog(cx, move |dialog, _, cx| {
                let (shell, id) = (shell.clone(), file.id.clone());
                let buttons = DialogButtonProps::default()
                    .ok_text("Delete")
                    .ok_variant(ButtonVariant::Danger);
                dialog
                    .bg(cx.roles().menu)
                    .entrance(DialogEntrance::None)
                    .title(format!("Delete {}?", file.name))
                    .description(about)
                    .button_props(buttons)
                    .show_cancel(true)
                    .on_ok(move |_, window, cx| {
                        let (shell, id) = (shell.clone(), id.clone());
                        // After the dialog gave the keyboard back.
                        window.defer(cx, move |_, cx| {
                            let _ = shell.update(cx, |shell, cx| {
                                let act =
                                    move |store: &mut Store| store.delete_file(&id, Utc::now());
                                shell.change_wiki_files(act, |_, _, _| (), cx);
                            });
                        });
                        true
                    })
            });
        });
    })
    .detach();
}

/// Name, comment and labels of a file.
pub(super) struct FileForm {
    row: FileRow,
    shell: WeakEntity<Shell>,
    copy: WikiCopy,
    name: Entity<InputState>,
    comment: Entity<InputState>,
    labels: Entity<InputState>,
    /// About the name, or otherwise about the labels.
    problem: Option<(bool, SharedString)>,
    /// Whether the page shows the file, which it finds by its name. `None` when Jirst can't tell.
    is_used: Option<bool>,
    is_saving: bool,
    _typing: [Subscription; 3],
}

impl FileForm {
    pub fn open(
        row: FileRow,
        copy: WikiCopy,
        shell: WeakEntity<Shell>,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.defer(cx, move |window, cx| {
            let title = format!("Properties of {}", row.file.name);
            let form = cx.new(|cx| FileForm::new(row, copy, shell, window, cx));
            let first = form.read(cx).name.clone();
            window.open_dialog(cx, move |dialog, _, cx| {
                dialog
                    .bg(cx.roles().menu)
                    .title(title.clone())
                    .entrance(DialogEntrance::None)
                    // A click next to it would throw away what someone typed.
                    .overlay_closable(false)
                    // Enter saves, and that closes it when nothing is wrong.
                    .on_ok(|_, _, _| false)
                    .w(px(460.))
                    .child(form.clone())
            });
            window.defer(cx, move |window, cx| {
                first.focus_handle(cx).focus(window, cx);
            });
        });
    }

    fn new(
        row: FileRow,
        copy: WikiCopy,
        shell: WeakEntity<Shell>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FileForm {
        let mut input = |hint: &'static str, value: String| {
            cx.new(|cx| {
                let input = InputState::new(window, cx).placeholder(hint);
                input.default_value(value)
            })
        };
        let name = input("", row.file.name.clone());
        let comment = input("What is this file for?", row.file.about.comment.clone());
        let labels = input("Such as contract signed", row.labels.join(" "));
        let typing = [&name, &comment, &labels].map(|input| {
            cx.subscribe_in(
                input,
                window,
                |this: &mut Self, _, event, window, cx| match event {
                    InputEvent::Change if this.problem.take().is_some() => cx.notify(),
                    InputEvent::PressEnter { .. } => this.save(window, cx),
                    _ => {}
                },
            )
        });
        let file = row.file.clone();
        let looking = copy.read_soon(move |store| store.is_file_used(&file), cx);
        cx.spawn(async move |this, cx| {
            let is_used = looking.await.ok().flatten();
            let _ = this.update(cx, |this, cx| {
                this.is_used = is_used;
                cx.notify();
            });
        })
        .detach();
        FileForm {
            row,
            shell,
            copy,
            name,
            comment,
            labels,
            problem: None,
            is_used: None,
            is_saving: false,
            _typing: typing,
        }
    }

    fn fails(&mut self, why: NotNow, window: &mut Window, cx: &mut Context<Self>) {
        let is_label = matches!(why, NotNow::InLabel(_));
        self.problem = Some((!is_label, why.to_string().into()));
        let input = match is_label {
            true => &self.labels,
            false => &self.name,
        };
        input.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_saving {
            return;
        }
        let typed = |input: &Entity<InputState>| input.read(cx).value().trim().to_string();
        let (name, comment) = (typed(&self.name), typed(&self.comment));
        let mut labels = Vec::new();
        for it in typed(&self.labels).split([' ', ',']) {
            match label(it) {
                Ok(it) if it.is_empty() || labels.contains(&it) => {}
                Ok(it) => labels.push(it),
                Err(why) => return self.fails(why, window, cx),
            }
        }
        let was = &self.row;
        let new = FileChange {
            name: (name != was.file.name).then_some(name),
            comment: (comment != was.file.about.comment).then_some(comment),
            page: None,
        };
        let other = |all: &[String], than: &[String]| -> Vec<String> {
            all.iter()
                .filter(|it| !than.contains(it))
                .cloned()
                .collect()
        };
        let add = other(&labels, &was.labels);
        let remove = other(&was.labels, &labels);
        let id = was.file.id.clone();
        let act = move |store: &mut Store| {
            let now = Utc::now();
            if new != FileChange::default()
                && let Err(why) = store.change_file(&id, new, now)?
            {
                return Ok(Err(why));
            }
            let add: Vec<&str> = add.iter().map(|it| &**it).collect();
            let remove: Vec<&str> = remove.iter().map(|it| &**it).collect();
            store.label_file(&id, &add, &remove, now)
        };
        self.is_saving = true;
        let (writing, shell) = (self.copy.write(act, cx), self.shell.clone());
        cx.spawn_in(window, async move |this, cx| {
            let done = writing.await;
            let _ = shell.update(cx, |shell, cx| {
                shell.send_wiki_edits(cx);
                shell.on_wiki(WikiEvent::Edits, cx);
            });
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_saving = false;
                match done {
                    Some(Ok(Ok(()))) => window.close_dialog(cx),
                    Some(Ok(Err(why))) => this.fails(why, window, cx),
                    // What was typed stays.
                    _ => {
                        this.problem = Some((true, NOT_NOW.into()));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}

impl Render for FileForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_renamed = self.name.read(cx).value().trim() != self.row.file.name;
        let breaks = is_renamed && self.is_used != Some(false);
        let title = |text: &'static str| {
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
        };
        let muted = |text: &'static str| {
            div()
                .text_xs()
                .text_color(cx.roles().text_muted)
                .child(text)
        };
        let field = |id: &'static str,
                     name: &'static str,
                     input: &Entity<InputState>,
                     about: &'static str,
                     why: Option<SharedString>| {
            let said = match &why {
                Some(why) => format!("{name}, {why}"),
                None => format!("{name}, {about}"),
            };
            let is_focused = input.focus_handle(cx).is_focused(window);
            let input = Input::new(input).id(id).aria_label(said);
            let input = match why.is_some() {
                true => wrong(input, is_focused, cx).into_any_element(),
                false => input.into_any_element(),
            };
            v_flex()
                .gap_1()
                .child(title(name))
                .child(input)
                // Both take one line, so nothing moves.
                .child(match why {
                    Some(why) => problem(why, cx).into_any_element(),
                    None if id == "file-name" && breaks => h_flex()
                        .gap_1()
                        .text_xs()
                        .child(
                            Icon::new(IconName::TriangleAlert)
                                .size_3()
                                .text_color(cx.roles().warning),
                        )
                        .child(about)
                        .into_any_element(),
                    None => muted(about).into_any_element(),
                })
        };
        let why = |of_name: bool| {
            let why = self.problem.as_ref().filter(|it| it.0 == of_name);
            why.map(|it| it.1.clone())
        };
        let about_name = match self.is_used {
            Some(true) => "The page shows this file, and loses it when the name changes.",
            None => "If the page shows this file, it loses it when the name changes.",
            Some(false) => "Keep the ending, so computers know what kind of file it is.",
        };
        let labels = match self.row.knows_labels {
            true => "With a space between them.",
            false => "Jirst doesn't know the ones it has now. What you type here is added.",
        };
        v_flex()
            .gap_4()
            .child(field(
                "file-name",
                "Name",
                &self.name,
                about_name,
                why(true),
            ))
            .child(field(
                "file-comment",
                "Comment",
                &self.comment,
                "Everyone who can see the page can read it.",
                None,
            ))
            .child(field(
                "file-labels",
                "Labels",
                &self.labels,
                labels,
                why(false),
            ))
            .child(
                h_flex().justify_end().gap_2().child(cancel()).child(
                    Button::new("save-file")
                        .primary()
                        .label("Save")
                        .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                ),
            )
    }
}

/// To which page a file moves.
pub(super) struct MoveForm {
    choosing: Option<Choosing>,
    problem: Option<SharedString>,
    shell: WeakEntity<Shell>,
    id: String,
}

impl MoveForm {
    // ponytail: makes a list of every page. With 20,000 of them that takes some 100 ms, away from
    // the screen. Search while typing when a site needs it.
    pub fn open(
        row: FileRow,
        copy: WikiCopy,
        shell: WeakEntity<Shell>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let own = row.file.page;
        let reading = copy.read_soon(
            move |store| {
                let spaces = store.spaces()?;
                let mut all: Vec<_> = store.current()?;
                all.retain(|it| matches!(it.kind, Kind::Page | Kind::Blog) && it.id != own);
                all.sort_by_cached_key(|it| it.title.to_lowercase());
                let picks = all.into_iter().map(|it| {
                    let space = spaces.iter().find(|space| space.id == it.space);
                    (it.id, it.title, space.map(|it| it.name.clone()))
                });
                Ok(picks.collect::<Vec<_>>())
            },
            cx,
        );
        let handle = window.window_handle();
        cx.spawn(async move |cx| {
            let pages = reading.await.ok().flatten();
            let _ = handle.update(cx, |_, window, cx| {
                let Some(pages) = pages else {
                    let _ = shell.update(cx, |shell, cx| {
                        shell.notify(
                            Notification::error("Jirst can't read its copy now. Try it again"),
                            cx,
                        );
                    });
                    return;
                };
                let picks = pages.into_iter().map(|(id, title, space)| Pick {
                    detail: space.map(Into::into),
                    ..Pick::new(id.to_string(), title, Value::Null)
                });
                let (picks, title) = (picks.collect(), format!("Move {}", row.file.name));
                let form = cx.new(|cx| MoveForm {
                    choosing: Some(Choosing::new(picks, &[], "", Self::chose, window, cx)),
                    problem: None,
                    shell,
                    id: row.file.id,
                });
                let first = form.focus_handle(cx);
                window.open_dialog(cx, move |dialog, _, cx| {
                    dialog
                        .bg(cx.roles().menu)
                        .title(title.clone())
                        .entrance(DialogEntrance::None)
                        .on_ok(|_, _, _| false)
                        .w(px(460.))
                        .child(form.clone())
                });
                window.defer(cx, move |window, cx| first.focus(window, cx));
            });
        })
        .detach();
    }

    fn chose(&mut self, pick: Option<Pick>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = pick.and_then(|it| it.id.parse().ok()) else {
            return window.close_dialog(cx);
        };
        let new = FileChange {
            page: Some(page),
            ..FileChange::default()
        };
        let (id, this) = (self.id.clone(), cx.weak_entity());
        let handle = window.window_handle();
        let _ = self.shell.update(cx, |shell, cx| {
            shell.change_wiki_files(
                move |store| store.change_file(&id, new, Utc::now()),
                move |_, done, cx| {
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, cx| match done {
                            Ok(_) => window.close_dialog(cx),
                            Err(why) => {
                                let _ = this.update(cx, |this, cx| {
                                    this.problem = Some(why.to_string().into());
                                    cx.notify();
                                });
                            }
                        });
                    });
                },
                cx,
            );
        });
    }
}

impl Focusable for MoveForm {
    fn focus_handle(&self, cx: &App) -> gpui_kit::FocusHandle {
        match &self.choosing {
            Some(it) => it.list.focus_handle(cx),
            None => cx.focus_handle(),
        }
    }
}

impl Render for MoveForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = self.choosing.as_ref().map(|it| {
            List::new(&it.list)
                .search_placeholder("Search pages")
                .h(px(320.))
        });
        let about = "Its versions, comment and labels go along, and the page it was on still \
                     shows it.";
        let line = match self.problem.clone() {
            Some(why) => problem(why, cx).into_any_element(),
            None => div()
                .text_xs()
                .text_color(cx.roles().text_muted)
                .child(about)
                .into_any_element(),
        };
        v_flex()
            .id("move-file")
            .test_support()
            .gap_3()
            .child(line)
            .children(list)
            .child(h_flex().justify_end().child(cancel().small()))
    }
}
