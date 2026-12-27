//! What is around an open editor: the buttons in the row above it, and the lines that say what
//! happened. And what a page says about a draft and about a publish that isn't done.

use chrono::{DateTime, Local, Utc};
use gpui_kit::{
    AnyElement, App, Context, Role, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, ElementExt, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        kbd::Kbd,
        live_region::LiveRegion,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::wiki::{
    Life,
    edits::{MakeAs, Remark, WikiEdit, WikiState},
};

use super::{
    ask,
    drafts::LOST,
    edit::{self, EditPage, How, Shows},
    page::{PageView, has_text},
};
use crate::{
    panel::{time_text, when},
    shortcuts,
    theme::{ActiveRoles, inner_ring, lifted_shadow},
    ui::{Hint, title},
};

// In the row above the editor.

/// Whether there is something that readers don't see yet.
pub fn state(it: &EditPage, _: &mut Window, cx: &mut Context<EditPage>) -> Option<AnyElement> {
    let is_live = makes(it) == Some(MakeAs::LiveDoc);
    let (words, more) = match (it.has_trouble, it.has_draft) {
        (true, _) => (
            "Not stored",
            "Jirst can't write in its copy now. It tries again by itself.",
        ),
        _ if it.is_live => saving(it, cx),
        _ if is_live => (
            "Not in Confluence yet",
            "Only you can see it, on this computer. Close it with a title, and Jirst makes it in \
             Confluence.",
        ),
        _ if it.first.is_some() => (
            "Not published yet",
            "Only you can see it, on this computer, until you publish it.",
        ),
        (_, true) => (
            "Unpublished changes",
            "They are stored on this computer until you publish.",
        ),
        _ if it.is_going => (
            "Publishing",
            "Confluence doesn't have it yet. Jirst sends it as soon as it can.",
        ),
        _ => return None,
    };
    let row = h_flex()
        .id("draft-state")
        .role(Role::Status)
        .aria_label(format!("{words}. {more}"))
        .test_support()
        .min_w_0()
        .px_1()
        .gap_1()
        .text_xs()
        .text_color(cx.roles().text_muted)
        .when(it.has_trouble, |row| {
            let icon = Icon::new(IconName::TriangleAlert).size_3p5();
            row.child(icon.text_color(cx.roles().warning))
        })
        .child(match (it.is_tight, words) {
            (true, "Unpublished changes" | "Not published yet" | "Not in Confluence yet") => {
                "Draft"
            }
            _ => words,
        })
        .tooltip(move |window, cx| Tooltip::new(more).build(window, cx));
    Some(row.into_any_element())
}

/// How far a live doc is on its way to Confluence.
fn saving(it: &EditPage, cx: &App) -> (&'static str, &'static str) {
    if it.has_bad_title(cx) {
        return ("Not saved", "Confluence takes it when the title is right.");
    }
    if it.is_conflict || it.way == Way::NeedsMe {
        return (
            "Waiting",
            "Your text is stored on this computer. The line above it says what it needs.",
        );
    }
    if it.is_back {
        return (
            "Not sent",
            "Your text is only on this computer. It goes to Confluence when you send it.",
        );
    }
    match (it.waits || it.is_typing(), it.way) {
        (false, _) => ("Saved", "Confluence has everything that you typed."),
        (true, Way::Later) => (
            "Waiting",
            "Your text is stored on this computer. It goes to Confluence as soon as that works.",
        ),
        (true, _) => (
            "Saving",
            "Your text is stored. It goes to Confluence when you stop typing for a moment.",
        ),
    }
}

/// How what is typed in a live doc gets to Confluence now.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Free,
    /// There is no connection, or Confluence gives an error.
    Later,
    NeedsMe,
}

pub fn way(publish: Option<&WikiEdit>, is_offline: bool) -> Way {
    match publish {
        Some(it) if word_of(it).1 => Way::NeedsMe,
        Some(it) if it.is_failing(Utc::now()) => Way::Later,
        _ if is_offline => Way::Later,
        _ => Way::Free,
    }
}

pub fn preview(it: &EditPage, _: &mut Window, cx: &mut Context<EditPage>) -> Option<AnyElement> {
    // Readers see the same as who types.
    if it.is_live {
        return None;
    }
    let is_editor = matches!(it.shows, Shows::Editor);
    let button = Button::new("preview").ghost().small();
    let button = match is_editor {
        true => button
            .icon(IconName::Eye)
            .accessibility_label("Preview")
            .tooltip("See the page as readers will see it")
            .on_click(cx.listener(|this, _, window, cx| this.show_preview(window, cx))),
        false => button
            .icon(IconName::Pencil)
            .label("Go on editing")
            .on_click(cx.listener(|this, _, window, cx| this.show_editor(window, cx))),
    };
    Some(button.into_any_element())
}

/// As what a page is published that is only here.
fn makes(it: &EditPage) -> Option<MakeAs> {
    Some(it.first?.spot.make)
}

/// What a page can be until it is published.
pub const MAKES: [(MakeAs, &str); 3] = [
    (MakeAs::Page, "Page"),
    (MakeAs::LiveDoc, "Live doc"),
    (MakeAs::BlogPost, "Blog post"),
];

/// For a page that is only here.
fn more_of_new(now: MakeAs, cx: &mut Context<EditPage>) -> AnyElement {
    let view = cx.weak_entity();
    let button = Button::new("more-publishing")
        .ghost()
        .small()
        .icon(IconName::Ellipsis)
        .accessibility_label("Publish as something else, or delete")
        .hint("Publish as something else, or delete")
        .dropdown_menu(move |menu: PopupMenu, _, _| {
            let menu = MAKES.into_iter().fold(menu, |menu, (make, name)| {
                let view = view.clone();
                let name = format!("Publish as {}", name.to_lowercase());
                let item = PopupMenuItem::new(name).checked(make == now);
                menu.item(item.on_click(move |_, _, cx| {
                    let _ = view.update(cx, |this, cx| this.becomes(make, cx));
                }))
            });
            let (view, list) = (view.clone(), view.clone());
            let templates = PopupMenuItem::new("Start from a template").icon(IconName::LayoutGrid);
            let templates = templates.on_click(move |_, window, cx| {
                // After the menu gave the keyboard back.
                let list = list.clone();
                window.defer(cx, move |window, cx| {
                    let _ = list.update(cx, |this, cx| this.open_templates(window, cx));
                });
            });
            let delete = PopupMenuItem::new("Delete draft").icon(IconName::Trash);
            menu.separator()
                .item(templates)
                .item(delete.on_click(move |_, window, cx| {
                    let _ = view.update(cx, |this, cx| this.ask_discard(window, cx));
                }))
        });
    button.into_any_element()
}

pub fn more(it: &EditPage, _: &mut Window, cx: &mut Context<EditPage>) -> Option<AnyElement> {
    if it.is_live {
        return None;
    }
    if let Some(now) = makes(it) {
        return Some(more_of_new(now, cx));
    }
    type Act = fn(&mut EditPage, &mut Window, &mut Context<EditPage>);
    let view = cx.weak_entity();
    let item = move |name: &'static str, icon: IconName, act: Act| {
        let view = view.clone();
        let item = PopupMenuItem::new(name).icon(Icon::new(icon));
        item.on_click(move |_, window, cx| {
            // After the menu gave the keyboard back.
            let view = view.clone();
            window.defer(cx, move |window, cx| {
                let _ = view.update(cx, |this, cx| act(this, window, cx));
            });
        })
    };
    let button = Button::new("more-publishing")
        .ghost()
        .small()
        .icon(IconName::Ellipsis)
        .tooltip("More ways to publish, and discard")
        .accessibility_label("More ways to publish, and discard")
        .dropdown_menu(move |menu: PopupMenu, _, _| {
            menu.item(
                item(
                    "Publish with a comment",
                    IconName::Upload,
                    EditPage::ask_comment,
                )
                .action(Box::new(edit::PublishWithComment)),
            )
            .item(item(
                "Publish and keep editing",
                IconName::Upload,
                |this, window, cx| {
                    let how = How {
                        stays: true,
                        ..How::default()
                    };
                    this.publish(how, window, cx);
                },
            ))
            .item(item(
                "Start from a template",
                IconName::LayoutGrid,
                EditPage::open_templates,
            ))
            .separator()
            .item(item(
                "See your changes",
                IconName::GitCompare,
                EditPage::show_my_changes,
            ))
            .item(item(
                "Discard changes",
                IconName::Trash,
                EditPage::ask_discard,
            ))
        });
    Some(button.into_any_element())
}

pub fn close(it: &EditPage, _: &mut Window, cx: &mut Context<EditPage>) -> Option<AnyElement> {
    if it.is_live {
        let button = Button::new("only-read")
            .small()
            .icon(IconName::BookOpen)
            .accessibility_label("Only read")
            .when(!it.is_tight, |button| button.label("Only read"))
            .tooltip_with_action("Read it without changing it", &edit::OnlyRead, None)
            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        return Some(button.into_any_element());
    }
    let button = Button::new("close-editor")
        .ghost()
        .small()
        .label("Close")
        .tooltip(match makes(it) {
            Some(MakeAs::LiveDoc) => "Stop editing. With a title it goes to Confluence",
            _ => "Stop editing. Your draft stays",
        })
        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
    Some(button.into_any_element())
}

pub fn publish(it: &EditPage, _: &mut Window, cx: &mut Context<EditPage>) -> Option<AnyElement> {
    if it.is_live {
        return None;
    }
    let (label, tooltip) = match makes(it) {
        // It has no versions to publish.
        Some(MakeAs::LiveDoc) => ("Create live doc", "Make it in Confluence"),
        Some(_) => ("Publish…", "Choose where it goes and publish it"),
        None => ("Publish", "Publish"),
    };
    let button = Button::new("publish")
        .primary()
        .small()
        .label(label)
        .on_click(cx.listener(|this, _, window, cx| this.publish(How::default(), window, cx)));
    // The button itself looks for its key around the tooltip, where there is no editor.
    let around = div()
        .id("publish-key")
        .child(button)
        .tooltip(move |window, cx| {
            let keys = shortcuts::keys_of(&edit::Publish, true);
            let keys = keys.map(|it| Kbd::label(shortcuts::spoken(it)));
            Tooltip::new(tooltip).key_binding(keys).build(window, cx)
        });
    Some(around.into_any_element())
}

// Over the text, so nothing moves when one comes. The text keeps room for them at its top.

/// One line: what it says, and its buttons.
struct Line {
    id: &'static str,
    text: SharedString,
    is_warning: bool,
    buttons: Vec<Button>,
}

fn button(
    id: &'static str,
    label: &'static str,
    act: fn(&mut EditPage, &mut Window, &mut Context<EditPage>),
    cx: &Context<EditPage>,
) -> Button {
    let button = Button::new(id).small().label(label);
    button.on_click(cx.listener(move |this, _, window, cx| act(this, window, cx)))
}

fn dismiss(id: &'static str, act: fn(&mut EditPage), cx: &Context<EditPage>) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .icon(IconName::X)
        .tooltip("Close this line")
        .accessibility_label("Close this line")
        .on_click(cx.listener(move |this, _, window, cx| {
            act(this);
            // The button that had it is gone.
            this.focus(cx).focus(window, cx);
            cx.notify();
        }))
}

fn all_lines(it: &EditPage, cx: &Context<EditPage>) -> Vec<Line> {
    let mut all = Vec::new();
    match &it.shows {
        Shows::Preview(_) => return Vec::new(),
        // It says above it what these are.
        Shows::Changes(_) => return Vec::new(),
        Shows::Editor => {}
    }
    if it.is_gone {
        all.push(Line {
            id: "page-gone",
            text: "This page was deleted, or you can't see it any more".into(),
            is_warning: true,
            buttons: vec![button(
                "copy-my-text",
                "Copy my text",
                |it, _, cx| it.copy_text(cx),
                cx,
            )],
        });
    }
    if it.first.is_some_and(|it| it.is_lost) && !it.knows_lost {
        all.push(Line {
            id: "place-lost",
            text: LOST.into(),
            is_warning: true,
            buttons: vec![dismiss("close-lost-place", |it| it.knows_lost = true, cx)],
        });
    }
    let page = it.page.upgrade();
    let page = page.as_ref().map(|it| it.read(cx));
    if let Some(publish) = page.and_then(|it| it.publish.as_ref()) {
        all.extend(about_publish(publish, it.is_conflict, cx));
    }
    if let Some(text) = page.and_then(|it| remark_text(&it.remarks)) {
        let ok = button(
            "read-remarks",
            "OK",
            |it, window, cx| {
                it.in_page(
                    |page, window, cx| page.clear_remarks(window, cx),
                    window,
                    cx,
                );
            },
            cx,
        );
        all.push(Line {
            id: "remarks",
            text,
            is_warning: false,
            buttons: vec![ok],
        });
    }
    if it.is_back && !it.is_conflict {
        all.push(Line {
            id: "not-sent",
            text: "What you wrote is only on this computer. Everyone who can open this live doc \
                   sees it when you send it."
                .into(),
            is_warning: true,
            buttons: vec![
                button("discard-live", "Discard", EditPage::ask_discard, cx),
                button(
                    "send-live",
                    "Send",
                    |it, window, cx| {
                        it.publish(How::default(), window, cx);
                        // The button goes with the line.
                        it.focus(cx).focus(window, cx);
                    },
                    cx,
                ),
            ],
        });
    }
    let news = it.news.as_ref();
    if it.is_conflict {
        let about = page.and_then(|it| it.about.as_ref());
        let is_me = about
            .zip(page)
            .is_some_and(|(it, page)| it.content.changed_by.as_ref() == Some(&page.me));
        let who = news.map(|it| it.who.clone());
        let who = who.or_else(|| about?.changed_by.clone());
        let what = match (is_me, who) {
            (true, _) => "You changed the same place somewhere else".into(),
            (_, Some(who)) => format!("{who} changed the same place as you"),
            (_, None) => "Someone changed the same place as you".into(),
        };
        let text = format!("{what}. Your text stays until you solve it.");
        all.push(Line {
            id: "conflict",
            text: text.into(),
            is_warning: true,
            buttons: vec![
                button(
                    "show-news",
                    "See what changed",
                    EditPage::show_their_changes,
                    cx,
                ),
                button("solve", "Solve", EditPage::solve, cx),
            ],
        });
    } else if let Some(news) = news {
        let ago = when(news.at, Utc::now());
        let did = if it.is_live { "changed" } else { "published" };
        let merged = match it.came_in {
            true => ". It is in your text now, and undo starts again.",
            false => "",
        };
        all.push(Line {
            id: "news",
            text: format!("{} {did} this {ago}{merged}", news.who).into(),
            is_warning: false,
            buttons: vec![
                button(
                    "show-news",
                    "See what changed",
                    EditPage::show_their_changes,
                    cx,
                ),
                dismiss("close-news", EditPage::knows_all, cx),
            ],
        });
    } else if it.came_in {
        all.push(Line {
            id: "came-in",
            text: "Something from Confluence is in your text now. Undo starts again.".into(),
            is_warning: false,
            buttons: vec![dismiss("close-news", |it| it.came_in = false, cx)],
        });
    }
    if let Some(lost) = &it.lost {
        let undo = it.can_undo_lost();
        let undo = undo.then(|| button("undo-lost", "Undo", EditPage::undo_lost, cx));
        let close = dismiss("close-lost", |it| it.lost = None, cx);
        all.push(Line {
            id: "comment-lost",
            text: lost.text.clone(),
            is_warning: true,
            buttons: undo.into_iter().chain([close]).collect(),
        });
    }
    all
}

/// What someone has to do about what they published, for as long as they go on editing.
fn about_publish(edit: &WikiEdit, is_conflict: bool, cx: &Context<EditPage>) -> Option<Line> {
    let (what, about) = match edit.is_live() {
        true => ("What you typed", "what you typed"),
        false => ("What you published", "what you published"),
    };
    let (text, label) = match &edit.state {
        WikiState::Waiting | WikiState::Sending => return None,
        // The line of the editor says it.
        WikiState::Conflict if is_conflict => return None,
        WikiState::Conflict => (
            format!("The same place as {about} was changed in Confluence too"),
            "Solve",
        ),
        WikiState::Asks => (
            format!("{what} waits for an answer about changes in the browser"),
            "Answer",
        ),
        WikiState::Unsure => (
            format!("Confluence didn't say whether it got {about}"),
            "See what to do",
        ),
        WikiState::Refused(why) => (format!("{what} didn't arrive: {why}"), "See what to do"),
    };
    let ask = button(
        "publish-needs",
        label,
        |it, window, cx| {
            it.in_page(
                |page, window, cx| page.ask_about_publish(window, cx),
                window,
                cx,
            );
        },
        cx,
    );
    Some(Line {
        id: "publish-line",
        text: text.into(),
        is_warning: true,
        buttons: vec![ask],
    })
}

/// Below the title, because that is what it's about.
pub fn title_problem(problem: SharedString, cx: &App) -> AnyElement {
    let icon = Icon::new(IconName::CircleX).size_4().flex_shrink_0();
    h_flex()
        .id("title-problem")
        .role(Role::Group)
        .aria_label(problem.clone())
        .test_support()
        .pt_1()
        .gap_2()
        .text_sm()
        .text_color(cx.roles().danger)
        .child(icon)
        .child(
            div()
                .min_w_0()
                .child(LiveRegion::new("title-problem-says", problem)),
        )
        .into_any_element()
}

pub fn lines(it: &EditPage, _: &mut Window, cx: &mut Context<EditPage>) -> Option<AnyElement> {
    let all = all_lines(it, cx);
    let text = it.text.downgrade();
    let free = it.text.read(cx).free();
    if all.is_empty() {
        if free > px(0.) {
            cx.defer(move |cx| _ = text.update(cx, |it, cx| it.keep_free(px(0.), cx)));
        }
        return None;
    }
    let roles = cx.roles();
    let lines = all.into_iter().map(|line| {
        let words = LiveRegion::new((line.id, 0_usize), line.text.clone());
        let icon = Icon::new(IconName::TriangleAlert).size_4().flex_shrink_0();
        h_flex()
            .id(line.id)
            .role(Role::Group)
            .aria_label(line.text)
            .test_support()
            .max_w_full()
            .occlude()
            .pl_3()
            .pr_1()
            .py_1()
            .min_h_9()
            .gap_2()
            .rounded(cx.theme().radius)
            .bg(roles.menu)
            .shadow(lifted_shadow(cx))
            .text_sm()
            .when(line.is_warning, |row| {
                row.child(icon.text_color(roles.warning))
            })
            .child(div().min_w_0().child(words))
            .children(line.buttons)
    });
    let lines: Vec<_> = lines.collect();
    let is_editor = matches!(it.shows, Shows::Editor);
    // Such a line is there until someone chose.
    let stays = it.is_conflict || it.is_back;
    let all = v_flex()
        .id("lines")
        .on_prepaint(move |bounds, window, _| {
            let room = bounds.size.height + px(8.);
            if is_editor && room != free {
                let text = text.clone();
                window.on_next_frame(move |_, cx| {
                    let _ = text.update(cx, |it, cx| {
                        let was_at_top = it.is_at_top();
                        it.keep_free(room, cx);
                        // The title and what it is about would be below it.
                        if was_at_top && stays {
                            it.go_to_top(cx);
                        }
                    });
                });
            }
        })
        .absolute()
        // Below the buttons for the text.
        .top(px(41.))
        .left_4()
        .right_4()
        .gap_2()
        .items_center()
        .test_support();
    Some(all.children(lines).into_any_element())
}

/// The title above the page as readers will see it.
pub fn above_preview(name: Option<String>) -> impl Fn(&mut Window, &mut App) -> AnyElement {
    let name = name.map(SharedString::from);
    move |_, _| {
        let name = name.clone().map(|name| {
            title(div().id("preview-title"))
                .role(Role::Heading)
                .aria_level(1)
                .aria_label(name.clone())
                .child(name)
                .test_support()
        });
        let room = div().pt_10().pb_4();
        room.children(name).into_any_element()
    }
}

// On a page that someone reads.

pub fn edit(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    if !page.offers_edit() {
        return None;
    }
    let button = Button::new("edit-page-button")
        .small()
        .icon(IconName::Pencil)
        .accessibility_label("Edit")
        .when(!page.is_tight(), |it| it.label("Edit"))
        .tooltip_with_action("Edit the page", &edit::Edit, None)
        .on_click(cx.listener(|page, _, window, cx| page.start_edit(window, cx)));
    Some(button.into_any_element())
}

/// Of today only the time.
fn moment(at: DateTime<Utc>) -> String {
    let local = at.with_timezone(&Local);
    match local.date_naive() == Local::now().date_naive() {
        true => local.format("%H:%M").to_string(),
        false => time_text(at),
    }
}

fn note(id: &'static str, text: SharedString, buttons: Vec<Button>, cx: &App) -> AnyElement {
    let roles = cx.roles();
    h_flex()
        .id(id)
        .role(Role::Note)
        .aria_label(text.clone())
        .test_support()
        .mt_4()
        .pl_3()
        .pr_1p5()
        .py_1p5()
        .gap_2()
        .flex_wrap()
        .rounded(cx.theme().radius)
        .bg(roles.sunken)
        .text_sm()
        .child(div().flex_1().min_w(px(200.)).child(text))
        .child(h_flex().gap_2().children(buttons))
        .into_any_element()
}

/// "You have unpublished changes from 14:20", also after a crash.
pub fn draft(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    if page.first.is_some() {
        return Some(new_draft(page, cx));
    }
    let at = page.draft?;
    let is_live = page.about.as_ref().is_some_and(|it| it.content.live);
    let text = match is_live {
        true => format!(
            "What you wrote here at {} isn't in Confluence. When you go on, everyone can see it.",
            moment(at)
        ),
        false => format!("You have unpublished changes from {}", moment(at)),
    };
    let discard = Button::new("discard-draft")
        .ghost()
        .small()
        .label("Discard")
        .on_click(cx.listener(|_, _, window, cx| {
            let this = cx.weak_entity();
            let act = move |window: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.discard_draft(window, cx));
            };
            let title = "Discard your changes to this page?";
            crate::edit::comment::confirm(title, ask::DISCARD, act, window, cx);
        }));
    let go_on = Button::new("edit-draft")
        .small()
        .label("Go on editing")
        .on_click(cx.listener(|page, _, window, cx| page.go_on_with_draft(window, cx)));
    Some(note("draft-note", text.into(), vec![discard, go_on], cx))
}

/// The same for a page that is only here.
fn new_draft(page: &PageView, cx: &mut Context<PageView>) -> AnyElement {
    let what = page.kind().to_lowercase();
    let is_live = page.first.is_some_and(|it| it.spot.make == MakeAs::LiveDoc);
    let mut text = format!("This {what} is a draft. Only you can see it, on this computer.");
    if page.first.is_some_and(|it| it.is_lost) {
        text += &format!(" {LOST}");
    }
    let button = |id: &'static str, label: &'static str| Button::new(id).small().label(label);
    let delete = button("delete-draft", "Delete")
        .ghost()
        .accessibility_label("Delete this draft")
        .on_click(cx.listener(|page, _, window, cx| page.discard_draft(window, cx)));
    let label = match is_live {
        true => "Create live doc",
        false => "Publish…",
    };
    let publish = button("publish-draft", label)
        .on_click(cx.listener(|page, _, window, cx| page.publish_draft(window, cx)));
    let go_on = button("edit-draft", "Go on editing")
        .on_click(cx.listener(|page, _, window, cx| page.start_edit(window, cx)));
    note("draft-note", text.into(), vec![delete, publish, go_on], cx)
}

/// What there is to know about what this person published.
fn remark_text(remarks: &[Remark]) -> Option<SharedString> {
    let text = remarks.iter().filter_map(|it| match it {
        Remark::ChangedByConfluence => Some(
            "Confluence changed something in what you published. What it left out is still in your \
             draft.",
        ),
        Remark::OldChangesInBrowser => Some(
            "Someone has changes in the browser from before your version. Publishing those can undo \
             yours.",
        ),
        // The line about the draft says it.
        Remark::TakenBack => None,
    });
    let text = text.collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then(|| text.into())
}

pub fn remarks(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let text = remark_text(&page.remarks)?;
    let ok = Button::new("read-remarks")
        .small()
        .label("OK")
        .on_click(cx.listener(|page, _, window, cx| page.clear_remarks(window, cx)));
    Some(note("remarks", text, vec![ok], cx))
}

/// Over a live doc that opened by itself. The keyboard is on it and not in the text, so it says how
/// to get there.
pub fn at_rest(page: &PageView, window: &Window, cx: &App) -> Option<AnyElement> {
    let editor = page.editor.as_ref()?.read(cx);
    let shell = page.shell.upgrade()?;
    let shell = shell.read(cx);
    let has_ring = page.focus(cx).is_focused(window);
    // In a field elsewhere the key is a letter.
    if !editor.is_resting || !(has_ring || shell.focus.is_focused(window)) {
        return None;
    }
    let has_keys = shell.has_shortcuts;
    let key = shortcuts::keys_of(&edit::Edit, has_keys)?;
    let roles = cx.roles();
    let hint = h_flex()
        .id("rest-hint")
        .test_support()
        .absolute()
        .bottom_3()
        .right_4()
        .px_2()
        .py_1()
        .gap_1p5()
        .rounded(cx.theme().radius)
        .bg(roles.menu)
        .shadow(lifted_shadow(cx))
        .text_xs()
        .text_color(roles.text_muted)
        .child(Kbd::label(shortcuts::spoken(key)))
        .child("to type");
    let ring = div()
        .absolute()
        .size_full()
        .top_0()
        .left_0()
        .when(has_ring && window.last_input_was_keyboard(), |it| {
            it.shadow(vec![inner_ring(roles.accent_text, 2.)])
        })
        .child(hint);
    Some(ring.into_any_element())
}

/// In a word, and whether someone has to do something.
pub fn word_of(edit: &WikiEdit) -> (&'static str, bool) {
    // A folder or smart link, which has nothing to publish.
    let is_made = edit.step == "make";
    match edit.state {
        WikiState::Waiting | WikiState::Sending if is_made => ("Not in Confluence yet", false),
        WikiState::Refused(_) if is_made => ("Not made", true),
        WikiState::Waiting | WikiState::Sending if edit.is_live() => ("Saving", false),
        WikiState::Waiting | WikiState::Sending => ("Publishing", false),
        WikiState::Asks => ("Needs an answer", true),
        WikiState::Conflict => ("Conflict", true),
        WikiState::Unsure => ("Not sure it arrived", true),
        WikiState::Refused(_) if edit.is_live() => ("Not saved", true),
        WikiState::Refused(_) => ("Not published", true),
    }
}

/// How a publish is getting on. It stands in the row that is always there.
pub fn waiting(page: &PageView, _: &mut Window, cx: &mut Context<PageView>) -> Option<AnyElement> {
    let edit = page.publish.as_ref()?;
    let (word, needs_me) = word_of(edit);
    let icon = Icon::new(match needs_me {
        true => IconName::TriangleAlert,
        false => IconName::RefreshCw,
    });
    let button = Button::new("publish-state")
        .ghost()
        .small()
        .icon(icon.when(needs_me, |it| it.text_color(cx.roles().warning)))
        .when(!page.is_tight(), |it| it.label(word))
        .accessibility_label(word)
        .tooltip(match needs_me {
            true => "See what this publish needs",
            false => "Confluence doesn't have it yet",
        })
        .on_click(cx.listener(|page, _, window, cx| page.ask_about_publish(window, cx)));
    Some(button.into_any_element())
}

impl PageView {
    /// Whether "Edit" is there. What is in the way for a text that has it, is said after a press.
    pub fn offers_edit(&self) -> bool {
        let content = self.about.as_ref().map(|it| &it.content);
        let is_here = |status| matches!(status, Life::Current | Life::Draft);
        self.editor.is_none() && content.is_some_and(|it| has_text(it.kind) && is_here(it.status))
    }
}
