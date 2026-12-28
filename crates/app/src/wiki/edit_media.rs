//! Pictures and files in the text that someone is writing: taking them in, one that the page has
//! already, what a picture looks like, and what comes along with a paste from another text.

use std::collections::HashMap;

use chrono::Utc;
use gpui_kit::{
    App, AppContext, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement, Render,
    SharedString, Subscription, Window,
    assets::IconName,
    component::{
        ActiveTheme, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogEntrance,
        h_flex,
        input::{Input, InputEvent, InputState},
        list::{List, ListState},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{self, Align, Border, Media},
    editor::{Act, MediaAt, NewMedia, OnMedia, Refused, Selection, Spot, Stands, web_address},
    edits::{is_new, mark_in, waiting_id},
    store::StoreError,
    wiki::{FileOf, FilesOf, Store, edits::FileBytes},
};
use serde_json::{Value, json};

use super::{
    choices::{Choices, Row},
    edit::{EditPage, NOT_NOW},
    file_forms, import,
    links::with_shell,
    media::media_of,
};
use crate::{
    edit::comment::{DISCARD, confirm},
    editor::{About, RichText as TextEditor, RichTextEvent, Wants, clipboard::LastCopied},
    new_files::{self, is_picture},
    shell::Shell,
    theme::ActiveRoles,
    ui::{chosen, problem},
};

/// Confluence makes no picture wider than its widest page.
const WIDEST: u32 = 1800;
const NARROWEST: u32 = 24;
const CLOSED: &str = "The editor closed before the files were in the text";
const PASTE_LOST: &str = "The editor closed before what you pasted was in the text";
pub(super) const STILL_COMING: &str = "The files of what you pasted are still coming";

/// Where files go.
#[derive(Clone)]
pub(super) enum Goes {
    /// Below this place.
    In(Spot),
    /// In the place of the one that was here, by the id that it had.
    For(Spot, Option<String>),
}

/// What Confluence calls the files of a page.
fn collection(page: u64) -> String {
    format!("contentId-{page}")
}

/// A new file as a text has it.
fn new_media(store: &Store, mark: &str, page: u64) -> Result<Option<NewMedia>, StoreError> {
    Ok(store.new_file(mark)?.map(|file| NewMedia {
        id: waiting_id(mark),
        collection: collection(page),
        size: file
            .shape
            .filter(|_| is_picture(&file.name))
            .and_then(numbers),
        name: file.name,
    }))
}

fn numbers((width, height): (usize, usize)) -> Option<(u32, u32)> {
    Some((width.try_into().ok()?, height.try_into().ok()?))
}

fn why_not(why: Refused) -> &'static str {
    match why {
        Refused::Nothing => "The picture or file isn't there any more",
        _ => "Pictures and files can't go in this place",
    }
}

impl EditPage {
    /// Does what the text can't do by itself.
    pub(super) fn does(&mut self, wants: &Wants, window: &mut Window, cx: &mut Context<Self>) {
        // Someone who goes on in the text is done with the form of a macro.
        self.end_form(window, cx);
        let editor = self.text.read(cx).editor();
        match wants.clone() {
            Wants::Files => {
                let at = editor.selection().head;
                self.choose_files(Goes::In(at), window, cx);
            }
            Wants::Replace(at) => {
                let was = editor.media_at(at).and_then(|it| it.media.media_id);
                self.choose_files(Goes::For(at, was), window, cx);
            }
            Wants::FilesOfPage => self.choose_of_page(window, cx),
            Wants::Media(at) => self.ask_look(at, window, cx),
            Wants::ShowMedia(at) => {
                let Some(it) = editor.media_at(at) else {
                    return;
                };
                let blocks = adf::read(&self.doc(cx));
                let around = adf::media_in(&blocks).into_iter().cloned().collect();
                self.in_page(
                    move |page, window, cx| {
                        let media = page.media.clone();
                        media.update(cx, |media, cx| media.open(&it.media, around, window, cx));
                    },
                    window,
                    cx,
                );
            }
            Wants::PasteWithFiles => self.paste_with_files(window, cx),
            Wants::Link { over, url } => self.ask_link(over, url, window, cx),
            Wants::Open(url) => self.open_link(url, window, cx),
            Wants::Pasted(url) => self.name_pasted(&url, window, cx),
            Wants::CopyLink { heading } => self.copy_link(heading, window, cx),
            // What stands next to them moves along.
            Wants::ToolsMoved => self.in_page(|_, _, cx| cx.notify(), window, cx),
        }
    }

    fn choose_files(&mut self, goes: Goes, window: &mut Window, cx: &mut Context<Self>) {
        let choosing = new_files::choose(cx);
        cx.spawn_in(window, async move |this, cx| {
            let mut paths = choosing.await;
            if let Goes::For(..) = goes {
                paths.truncate(1);
            }
            let _ = this.update_in(cx, |this, window, cx| {
                if !paths.is_empty() {
                    this.take_files(RichTextEvent::Files(paths), goes, window, cx);
                }
            });
        })
        .detach();
    }

    /// Keeps these files on this computer, and puts them in the text. They go to Confluence with it.
    pub(super) fn take_files(
        &mut self,
        files: RichTextEvent,
        goes: Goes,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (page, mut marks) = (self.id, self.marks(cx));
        let keeping = self.copy.write(
            move |store| {
                let (all, mut problems) = file_forms::read(files);
                let mut new = Vec::new();
                for file in all {
                    let name = &file.name;
                    match store.keep_file_once(name, file.from.bytes(), &marks, Utc::now()) {
                        Ok(mark) => {
                            new.extend(new_media(store, &mark, page)?);
                            marks.push(mark);
                        }
                        Err(why) => problems.push(format!("{name}: {why}")),
                    }
                }
                Ok((new, problems))
            },
            cx,
        );
        let shell = self.shell.clone();
        cx.spawn_in(window, async move |this, cx| {
            let kept = keeping.await;
            if !EditPage::until_free(&this, cx).await {
                let _ = shell.update(cx, |shell, cx| shell.say(CLOSED.into(), cx));
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(Ok((new, problems))) = kept else {
                    return this.say(NOT_NOW, cx);
                };
                if let Some(note) = new_files::problem_note(problems) {
                    this.with_shell(move |shell, cx| shell.notify(note, cx), cx);
                }
                this.put_files(new, &goes, window, cx);
            });
        })
        .detach();
    }

    /// Texts that someone drops on a new page without words become pages, as in Confluence. The empty
    /// draft goes away when they leave it. With `/` they can still be added as files.
    pub(super) fn imports(
        &mut self,
        files: &RichTextEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let RichTextEvent::Files(paths) = files else {
            return false;
        };
        let is_blank = self.text.read(cx).is_empty() && self.title_now(cx).is_empty();
        if !is_new(self.id) || !is_blank || !paths.iter().all(|it| import::is_text(it)) {
            return false;
        }
        let paths = paths.clone();
        let act = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            shell.import_files(paths, None, window, cx);
        };
        with_shell(&self.shell, act, window, cx);
        true
    }

    /// The new files that the text has.
    fn marks(&self, cx: &App) -> Vec<String> {
        let blocks = adf::read(&self.doc(cx));
        let ids = adf::media_in(&blocks).into_iter();
        let marks = ids.filter_map(|it| mark_in(it.media_id.as_deref()?).map(String::from));
        marks.collect()
    }

    fn put_files(
        &mut self,
        new: Vec<NewMedia>,
        goes: &Goes,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(first) = new.first().cloned() else {
            return;
        };
        if self.is_busy() {
            return self.say(NOT_NOW, cx);
        }
        if let Goes::For(at, _) = goes
            && let Some(now) = self.text.read(cx).editor().media_at(*at)
            && !matches!(now.stands, Stands::Tile(_))
            && is_a_picture(&now)
        {
            if !is_picture(&first.name) {
                return self.say("Only another picture can take the place of this one", cx);
            }
            if first.size.is_none() && now.stands == Stands::Picture {
                return self.say("Jirst can't read how large this picture is", cx);
            }
        }
        let done = self.text.update(cx, |text, cx| {
            text.change_page(window, cx, |it| match goes {
                Goes::In(at) => it.insert_media(*at, &new),
                Goes::For(at, was) => match it.media_at(*at) {
                    Some(now) if now.media.media_id == *was => {
                        it.change_media(*at, OnMedia::File(first)).map(|_| ())
                    }
                    _ => Err(Refused::Nothing),
                },
            })
        });
        if let Err(why) = done {
            self.say(why_not(why), cx);
        }
    }

    // A file of the page.

    fn choose_of_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (page, at) = (self.id, self.text.read(cx).editor().selection().head);
        let reading = self
            .copy
            .read_soon(move |store| store.file_rows(FilesOf::Page(page)), cx);
        cx.spawn_in(window, async move |this, cx| {
            let files = reading.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Ok(Some(files)) = files else {
                    return this.say(NOT_NOW, cx);
                };
                let files = files.into_iter().filter(|it| !it.is_new());
                let files = files.map(|it| it.file).filter(|it| !it.media.is_empty());
                this.list_of_page(files.collect(), at, window, cx);
            });
        })
        .detach();
    }

    fn list_of_page(
        &mut self,
        files: Vec<FileOf>,
        at: Spot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let has_none = files.is_empty();
        let look = move |typed: &str, _: &App| {
            let typed = typed.to_lowercase();
            let fits = files
                .iter()
                .filter(|it| it.name.to_lowercase().contains(&typed));
            let rows = fits.map(|it| {
                let is_picture = is_picture(&it.name);
                Row {
                    icon: match is_picture {
                        true => IconName::Image,
                        false => IconName::Paperclip,
                    },
                    title: it.name.clone().into(),
                    about: if is_picture { "Picture" } else { "File" }.into(),
                    what: it.clone(),
                }
            });
            rows.collect()
        };
        let this = cx.weak_entity();
        let choose = move |row: Row<FileOf>, window: &mut Window, cx: &mut App| {
            window.close_dialog(cx);
            let _ = this.update(cx, |this, cx| this.use_again(row.what, at, window, cx));
        };
        let empty = move |_: &App| match has_none {
            true => "This page has no files yet. Drop one in the text to add it".into(),
            false => "This page has no files with that name".into(),
        };
        let choices = Choices::new(Box::new(look), Box::new(empty), choose, cx);
        let list = cx.new(|cx| ListState::new(choices, window, cx).searchable(true));
        self.asks = Some(list.clone().into_any().downgrade());
        window.open_dialog(cx, {
            let list = list.clone();
            move |dialog, _, cx| {
                let field = List::new(&list).search_placeholder("Search the files of this page");
                dialog
                    .bg(cx.roles().menu)
                    .title("File of this page")
                    .w(px(480.))
                    .entrance(DialogEntrance::None)
                    .on_ok(|_, _, _| false)
                    .child(div().h(px(280.)).child(field.p_1()))
            }
        });
        window.defer(cx, move |window, cx| {
            list.update(cx, |list, cx| list.focus(window, cx));
        });
    }

    fn use_again(&mut self, file: FileOf, at: Spot, window: &mut Window, cx: &mut Context<Self>) {
        let new = NewMedia {
            id: file.media.clone(),
            collection: collection(file.page),
            name: file.name.clone(),
            size: None,
        };
        let media = self.page.read_with(cx, |page, _| page.media.clone());
        let Some(media) = media.ok().filter(|_| is_picture(&file.name)) else {
            return self.put_files(vec![new], &Goes::In(at), window, cx);
        };
        // A picture needs its size. Most of the time it is here already.
        let getting = media.read(cx).whole(media_of(file.media.clone(), &file));
        let getting = cx.background_spawn(async move { getting() });
        cx.spawn_in(window, async move |this, cx| {
            let bytes = getting.await;
            EditPage::until_free(&this, cx).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let size = bytes.ok().and_then(|it| imagesize::blob_size(&it.1).ok());
                let size = size.and_then(|it| numbers((it.width, it.height)));
                if size.is_none() {
                    let name = &new.name;
                    this.say(
                        format!("Jirst can't get “{name}” now, so it shows as a file"),
                        cx,
                    );
                }
                this.put_files(vec![NewMedia { size, ..new }], &Goes::In(at), window, cx);
            });
        })
        .detach();
    }

    // A paste from another text, with its files.

    fn paste_with_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_pasting {
            return self.say(STILL_COMING, cx);
        }
        let Some(own) = cx.try_global::<LastCopied>() else {
            return;
        };
        let nodes = own.copied.nodes.clone();
        let is_of_wiki = own.item.as_ref().is_some_and(|it| it.starts_with("page "));
        let json: Vec<Value> = nodes.iter().map(|it| it.json()).collect();
        let blocks = adf::read(&json!({"type": "doc", "version": 1, "content": json}));
        type Getting = Box<dyn FnOnce() -> Result<(String, Vec<u8>), SharedString> + Send>;
        let mut getting: Vec<(String, String, Option<Getting>)> = Vec::new();
        let mut problems = Vec::new();
        let page_media = self.page.read_with(cx, |page, _| page.media.clone()).ok();
        for media in adf::media_in(&blocks) {
            let Some(id) = media.media_id.clone() else {
                continue;
            };
            if getting.iter().any(|it| it.0 == id) {
                continue;
            }
            let name = name_of(media);
            let mark = mark_in(&id).map(String::from);
            // Its file goes along by itself, whatever page has it.
            let is_here = mark.is_some_and(|mark| {
                matches!(
                    self.copy.read(|store| store.new_file(&mark)),
                    Ok(Some(Some(_)))
                )
            });
            let one: Option<Getting> = match (is_here, is_of_wiki, &page_media) {
                (true, ..) => None,
                (_, true, Some(page)) => Some(Box::new(page.read(cx).whole(media.clone()))),
                _ => {
                    let attachment = own_attachment(&id, cx);
                    match new_files::whole(&id, &name, attachment.as_ref(), cx) {
                        Some(get) => Some(Box::new(get)),
                        None => {
                            problems.push(format!("{name}: Jirst doesn't have this file"));
                            continue;
                        }
                    }
                }
            };
            getting.push((id, name, one));
        }
        match getting.iter().filter(|it| it.2.is_some()).count() {
            0 => {}
            1 => self.say("Getting the file of what you pasted…", cx),
            count => self.say(format!("Getting the {count} files of what you pasted…"), cx),
        }
        self.is_pasting = true;
        let shell = self.shell.clone();
        let over = self.text.read(cx).editor().selection();
        let before = self.doc(cx);
        let copy = self.copy.away();
        let marks = self.marks(cx);
        let bringing = cx.background_spawn(async move {
            let (mut ids, mut marks) = (HashMap::new(), marks);
            for (id, name, get) in getting {
                let Some(get) = get else {
                    ids.insert(id.clone(), id);
                    continue;
                };
                // One by one, so that not all of them are in memory.
                let kept = get()
                    .map_err(|why| why.to_string())
                    .and_then(|(name, bytes)| {
                        let kept = copy.clone().write(|store| {
                            Ok(store.keep_file_once(
                                &name,
                                FileBytes::Here(&bytes),
                                &marks,
                                Utc::now(),
                            ))
                        });
                        match kept {
                            Some(Ok(Ok(mark))) => Ok(mark),
                            Some(Ok(Err(why))) => Err(why.to_string()),
                            _ => Err(NOT_NOW.into()),
                        }
                    });
                match kept {
                    Ok(mark) => {
                        ids.insert(id, waiting_id(&mark));
                        marks.push(mark);
                    }
                    Err(why) => problems.push(format!("{name}: {why}")),
                }
            }
            (ids, problems)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (ids, problems) = bringing.await;
            if !EditPage::until_free(&this, cx).await {
                let _ = shell.update(cx, |shell, cx| shell.say(PASTE_LOST.into(), cx));
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_pasting = false;
                // What didn't come is there by its name.
                let nodes =
                    jirst_core::editor::with_new_pictures(nodes, &mut |id, _| ids.get(id).cloned());
                // What was selected can have other words now, and those stay. And its place can be gone.
                let now = this.text.read(cx).editor().selection().head;
                let over = match this.doc(cx) == before {
                    true => over,
                    false => Selection {
                        anchor: now,
                        head: now,
                    },
                };
                this.paste_at(over, nodes, window, cx);
                if let Some(note) = new_files::problem_note(problems) {
                    this.with_shell(move |shell, cx| shell.notify(note, cx), cx);
                }
            });
        })
        .detach();
    }

    /// In one step, where the caret was when someone pasted.
    fn paste_at(
        &mut self,
        over: Selection,
        nodes: Vec<jirst_core::editor::Node>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.text.update(cx, |text, cx| {
            text.change_page(window, cx, |it| it.select(over));
            text.act(Act::Paste(nodes), window, cx);
        });
    }

    // Dialogs about one thing.

    fn ask_look(&mut self, at: Spot, window: &mut Window, cx: &mut Context<Self>) {
        let Some(now) = self.text.read(cx).editor().media_at(at) else {
            return;
        };
        let people = self.page.read_with(cx, |page, cx| page.people(cx));
        let editor = cx.entity();
        let title = match is_a_picture(&now) {
            true => "Picture options",
            false => "File options",
        };
        let form =
            cx.new(|cx| MediaForm::new(editor, (at, now), people.ok().flatten(), window, cx));
        self.asks = Some(form.clone().into_any().downgrade());
        window.open_dialog(cx, {
            let form = form.clone();
            move |dialog, _, cx| {
                let closing = form.clone();
                dialog
                    .bg(cx.roles().menu)
                    .title(title)
                    .w(px(520.))
                    .entrance(DialogEntrance::None)
                    .overlay_closable(false)
                    .on_cancel(move |_, window, cx| {
                        let is_changed = closing.read(cx).is_changed(cx);
                        if is_changed {
                            ask_close(window, cx);
                        }
                        !is_changed
                    })
                    .on_ok(|_, _, _| false)
                    .child(form.clone())
            }
        });
        window.defer(cx, move |window, cx| {
            let first = form.read(cx).first(cx);
            first.focus(window, cx);
        });
    }
}

/// Before a dialog goes that someone filled in.
fn ask_close(window: &mut Window, cx: &mut App) {
    let close = |window: &mut Window, cx: &mut App| window.close_dialog(cx);
    confirm("Discard your changes?", DISCARD, close, window, cx);
}

fn own_attachment(id: &str, cx: &App) -> Option<String> {
    let own = cx.try_global::<LastCopied>()?;
    own.attachments.get(id).cloned()
}

fn name_of(media: &Media) -> String {
    let file = media.file.as_ref().and_then(|it| it.name.clone());
    file.or_else(|| media.name.clone())
        .unwrap_or("Picture".into())
}

/// Whether it can show as a picture.
fn is_a_picture(it: &MediaAt) -> bool {
    it.stands == Stands::Picture || is_picture(&name_of(&it.media)) || it.media.width.is_some()
}

fn label(text: &'static str) -> gpui_kit::Div {
    let line = div().text_sm().font_weight(FontWeight::SEMIBOLD);
    line.child(text)
}

pub(super) fn cancel() -> Button {
    Button::new("cancel-form")
        .label("Cancel")
        .on_click(|_, window, cx| window.close_dialog(cx))
}

/// The borders that Confluence offers, in its own colours.
const BORDERS: [(&str, Option<(f32, &str)>); 4] = [
    ("None", None),
    ("Thin", Some((1., "#091e4224"))),
    ("Medium", Some((2., "#758195"))),
    ("Thick", Some((3., "#172b4d"))),
];

const PLACES: [(&str, Align); 5] = [
    ("Left", Align::Start),
    ("Center", Align::Center),
    ("Right", Align::End),
    ("Wrap left", Align::WrapStart),
    ("Wrap right", Align::WrapEnd),
];

const SHOWS: [(&str, Stands); 3] = [
    ("Picture", Stands::Picture),
    ("Tile", Stands::Tile(1)),
    ("In the line", Stands::InLine),
];

/// How a picture or file looks, and what belongs to it.
struct MediaForm {
    editor: Entity<EditPage>,
    at: Spot,
    was: MediaAt,
    is_picture: bool,
    stands: Stands,
    align: Align,
    border: Option<Border>,
    caption: Entity<TextEditor>,
    /// The caption as it was when it opened, as the field gives it.
    caption_was: Vec<Value>,
    width: Entity<InputState>,
    height: Entity<InputState>,
    alt: Entity<InputState>,
    link: Entity<InputState>,
    problem: Option<SharedString>,
    /// Of the first button, for when there is no field to start in.
    start: FocusHandle,
    _hears: Vec<Subscription>,
}

fn text_of(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().trim().to_string()
}

impl MediaForm {
    fn new(
        editor: Entity<EditPage>,
        (at, was): (Spot, MediaAt),
        people: Option<crate::editor::Mentionable>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> MediaForm {
        let is_picture = is_a_picture(&was);
        let about = About {
            name: "Caption".into(),
            hint: "Say what is on it".into(),
            people,
            no_files: true,
            grows: true,
            ..About::default()
        };
        let doc = json!({"type": "doc", "version": 1, "content": [
            {"type": "paragraph", "content": was.caption}]});
        let caption = cx.new(|cx| {
            let mut text = TextEditor::new(Some(&doc), about, window, cx);
            // Without the row of buttons: a caption is one or two lines.
            text.set_small(true, cx);
            text
        });
        let media = &was.media;
        let ratio = media
            .height
            .zip(media.width)
            .filter(|it| it.0 >= 1. && it.1 >= 1.);
        let ratio = ratio.map(|(height, width)| height / width);
        let wide = media.look.size.or(media.width).map(f32::round);
        let mut input = |text: String, hint: &'static str| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(hint)
                    .default_value(text)
            })
        };
        let shown = |it: Option<f32>| it.map_or(String::new(), |it| format!("{}", it.round()));
        let width = input(shown(wide), "Width");
        let height = input(
            shown(wide.zip(ratio).map(|(wide, ratio)| wide * ratio)),
            "Height",
        );
        let alt = input(
            media.name.clone().unwrap_or_default(),
            "For who can't see the picture",
        );
        let link = input(
            media.link.clone().unwrap_or_default(),
            "https://example.com",
        );
        // One follows the other.
        let follows = |from: &Entity<InputState>,
                       to: &Entity<InputState>,
                       by: Option<f32>,
                       window: &mut Window,
                       cx: &mut Context<Self>| {
            let to = to.clone();
            cx.subscribe_in(
                from,
                window,
                move |this: &mut Self, from, event, window, cx| match event {
                    InputEvent::Change => {
                        this.problem = None;
                        let now = from.read(cx).value().trim().parse::<f32>();
                        if let (Ok(now), Some(by)) = (now, by) {
                            let text = format!("{}", (now * by).round());
                            to.update(cx, |it, cx| it.set_value(text, window, cx));
                        }
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => this.apply(window, cx),
                    _ => {}
                },
            )
        };
        let mut hears = vec![
            follows(&width, &height, ratio, window, cx),
            follows(&height, &width, ratio.map(|it| 1. / it), window, cx),
        ];
        for it in [&alt, &link] {
            hears.push(
                cx.subscribe_in(
                    it,
                    window,
                    |this: &mut Self, _, event, window, cx| match event {
                        InputEvent::PressEnter { .. } => this.apply(window, cx),
                        InputEvent::Change if this.problem.take().is_some() => cx.notify(),
                        _ => {}
                    },
                ),
            );
        }
        hears.push(
            cx.subscribe_in(&caption, window, |this, _, event, window, cx| match event {
                RichTextEvent::Save => this.apply(window, cx),
                RichTextEvent::Leave if this.is_changed(cx) => ask_close(window, cx),
                RichTextEvent::Leave => window.close_dialog(cx),
                _ => {}
            }),
        );
        let caption_was = inline_of(&caption, cx);
        MediaForm {
            editor,
            at,
            is_picture,
            stands: was.stands,
            align: was.media.look.align,
            border: was.media.border.clone(),
            was,
            caption,
            caption_was,
            width,
            height,
            alt,
            link,
            problem: None,
            start: cx.focus_handle(),
            _hears: hears,
        }
    }

    fn has_block(&self) -> bool {
        self.was.stands == Stands::Picture
    }

    /// Where the keyboard starts.
    fn first(&self, cx: &App) -> FocusHandle {
        match (self.has_block(), self.was.stands) {
            (true, _) => self.caption.focus_handle(cx),
            (_, Stands::InLine) if self.is_picture => self.alt.focus_handle(cx),
            _ => self.start.clone(),
        }
    }

    fn is_changed(&self, cx: &App) -> bool {
        self.changes(cx).map_or(true, |it| !it.is_empty())
    }

    /// What is different, or what is wrong.
    fn changes(&self, cx: &App) -> Result<Vec<OnMedia>, SharedString> {
        let (mut all, media) = (Vec::new(), &self.was.media);
        if self.has_block() {
            // In the line it goes on as words behind the picture.
            let caption = inline_of(&self.caption, cx);
            if caption != self.caption_was {
                all.push(OnMedia::Caption(caption));
            }
        }
        // In the line it has none of these.
        if self.has_block() && self.stands == Stands::Picture {
            if self.align != media.look.align {
                all.push(OnMedia::Align(self.align));
            }
            let width = text_of(&self.width, cx);
            let was = media.look.size.or(media.width);
            if was.map(|it| format!("{}", it.round())).unwrap_or_default() != width {
                let width = width.parse::<u32>().ok();
                let width = width.filter(|it| (NARROWEST..=WIDEST).contains(it));
                let why = format!("The width is a number from {NARROWEST} to {WIDEST}");
                all.push(OnMedia::Width(width.ok_or(why)? as f32));
            }
        }
        if self.has_block() || self.is_picture && self.was.stands == Stands::InLine {
            if self.border != media.border {
                all.push(OnMedia::Border(self.border.clone()));
            }
            let alt = text_of(&self.alt, cx);
            if alt != media.name.as_deref().unwrap_or_default().trim() {
                all.push(OnMedia::Alt(alt));
            }
            let link = text_of(&self.link, cx);
            if link != media.link.as_deref().unwrap_or_default() {
                let is_good = link.is_empty()
                    || web_address(&link).is_some()
                    || link.strip_prefix('#').is_some_and(|it| !it.is_empty());
                if !is_good {
                    return Err("The link isn't an address that Jirst can open".into());
                }
                all.push(OnMedia::Link(Some(link).filter(|it| !it.is_empty())));
            }
        }
        // Last, because it isn't the same block after that.
        if self.stands != self.was.stands {
            all.push(match self.stands {
                Stands::Picture => OnMedia::Block(true),
                Stands::Tile(_) => OnMedia::Block(false),
                Stands::InLine => OnMedia::InLine(self.is_picture),
            });
        }
        Ok(all)
    }

    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let changes = match self.changes(cx) {
            Ok(it) => it,
            Err(why) => return self.problem = Some(why),
        };
        if !changes.is_empty() {
            let (at, id) = (self.at, self.was.media.media_id.clone());
            let text = self.editor.read(cx).text.clone();
            let done = text.update(cx, |text, cx| {
                text.change_page(window, cx, |it| {
                    // Something of someone else can have come in.
                    let now = it.media_at(at).and_then(|it| it.media.media_id);
                    match now == id {
                        true => it.change_media_at_once(at, changes).map(|_| ()),
                        false => Err(Refused::Nothing),
                    }
                })
            });
            if let Err(why) = done {
                return self.problem = Some(why_not(why).into());
            }
        }
        window.close_dialog(cx);
    }

    /// Buttons of which one is on.
    fn one_of<T: Copy + PartialEq + 'static>(
        &self,
        name: &'static str,
        all: impl Iterator<Item = (&'static str, T)>,
        is_on: impl Fn(T) -> bool,
        set: fn(&mut Self, T),
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let buttons = all.enumerate().map(|(at, (words, it))| {
            let is_on = is_on(it);
            let is_first = at == 0 && name == "Show as";
            let id = format!("{name}-{words}")
                .to_lowercase()
                .replace([' ', ','], "-");
            chosen(Button::new(SharedString::from(id)), is_on, cx)
                .toggled(is_on)
                .small()
                .label(words)
                .accessibility_label(format!("{name}: {words}"))
                .when(is_first, |it| it.track_focus(&self.start))
                .on_click(cx.listener(move |this, _, _, cx| {
                    set(this, it);
                    this.problem = None;
                    cx.notify();
                }))
        });
        let buttons: Vec<_> = buttons.collect();
        let row = h_flex().flex_wrap().gap_2().children(buttons);
        v_flex().gap_1().child(label(name)).child(row)
    }
}

/// What is in the field, in one line.
fn inline_of(text: &Entity<TextEditor>, cx: &App) -> Vec<Value> {
    let doc = text.read(cx).document().unwrap_or_default();
    let mut all: Vec<Value> = Vec::new();
    for block in doc["content"].as_array().into_iter().flatten() {
        // Only lines of text fit in a caption.
        let is_line = matches!(block["type"].as_str(), Some("paragraph" | "heading"));
        let content = block["content"].as_array().filter(|_| is_line);
        for (at, it) in content.into_iter().flatten().enumerate() {
            if at == 0 && !all.is_empty() {
                all.push(json!({"type": "hardBreak"}));
            }
            all.push(it.clone());
        }
    }
    all
}

impl Render for MediaForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let was = self.was.stands;
        let is_ours = self.was.media.media_id.is_some();
        let is_picture = self.is_picture;
        // A picture with its size and caption can't become a tile, and one of another site can't
        // stand in the line.
        let shows = SHOWS.into_iter().filter(move |(_, it)| match it {
            Stands::Picture => is_picture,
            Stands::Tile(_) => was != Stands::Picture,
            Stands::InLine => is_ours,
        });
        let stands = self.stands;
        let shows = self.one_of(
            "Show as",
            shows,
            |it| it == stands,
            |this, it| this.stands = it,
            cx,
        );
        let field = |name: &'static str, id: &'static str, input: &Entity<InputState>| {
            let input = Input::new(input).id(id).aria_label(name);
            v_flex().flex_1().gap_1().child(label(name)).child(input)
        };
        let about_block = (self.has_block() && self.stands == Stands::Picture).then(|| {
            let align = self.align;
            let place = self.one_of(
                "Place",
                PLACES.into_iter(),
                |it| it == align,
                |this, it| this.align = it,
                cx,
            );
            let size = h_flex()
                .gap_4()
                .child(field("Width in pixels", "picture-width", &self.width))
                .child(field("Height in pixels", "picture-height", &self.height));
            let caption = div()
                .rounded(cx.theme().radius)
                .border_1()
                .border_color(cx.roles().line)
                .child(self.caption.clone());
            v_flex()
                .gap_4()
                .child(v_flex().gap_1().child(label("Caption")).child(caption))
                .child(place)
                .child(size)
        });
        let about_picture = (is_picture && !matches!(was, Stands::Tile(_))).then(|| {
            let size = self.border.as_ref().map(|it| it.size);
            let is_on = move |it: Option<(f32, &str)>| it.map(|it| it.0) == size;
            let set = |this: &mut Self, it: Option<(f32, &'static str)>| {
                this.border = it.map(|(size, colour)| Border {
                    size,
                    colour: colour.into(),
                });
            };
            v_flex()
                .gap_4()
                .child(self.one_of("Border", BORDERS.into_iter(), is_on, set, cx))
                .child(field(
                    "Description for screen readers",
                    "picture-alt",
                    &self.alt,
                ))
                .child(field("Link", "picture-link", &self.link))
        });
        let why = self.problem.clone().map(|it| problem(it, cx));
        v_flex()
            .gap_3()
            .child(shows)
            .children(about_block)
            .children(about_picture)
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    // Next to the buttons, so nothing moves when it comes.
                    .child(div().flex_1().min_w_0().min_h_10().children(why))
                    .child(cancel())
                    .child(
                        Button::new("save-media")
                            .primary()
                            .label("Save")
                            .on_click(cx.listener(|this, _, window, cx| this.apply(window, cx))),
                    ),
            )
    }
}
