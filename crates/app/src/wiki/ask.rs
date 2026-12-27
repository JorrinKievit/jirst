//! What someone has to decide before a page can be published: a comment for the version, which text
//! stays where two changed the same, and what happens to changes in the browser.

use std::rc::Rc;

use chrono::Utc;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, Focusable, FontWeight, IntoElement, Pixels, Render,
    Role, ScrollHandle, SharedString, Stateful, WeakEntity, Window,
    assets::IconName,
    base::{TestSupportExt, actions::Cancel},
    component::{
        ActiveTheme, Disableable, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogEntrance,
        form, h_flex,
        input::{Input, InputEvent, InputState},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::wiki::{
    BrowserAnswer, LayerKind, Text,
    edits::{Why, WikiEdit, WikiState},
    merge::{Both, Choice, Merge, Place},
};
use serde_json::Value;

use super::{
    edit::{EditPage, How, NOT_NOW, as_words},
    page::PageView,
};
use crate::{
    panel::rich_text::{Around, RichText},
    theme::{ActiveRoles, ring},
    ui::chosen,
};

/// The words for yes and no when someone throws their changes away.
pub const DISCARD: (&str, &str) = ("Discard changes", "Keep them");

type Act = Rc<dyn Fn(Merge, &mut Window, &mut App)>;

fn open(
    title: impl Into<SharedString>,
    width: f32,
    view: impl Render + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let title = title.into();
    let view = cx.new(|_| view);
    window.open_dialog(cx, move |dialog, _, cx| {
        dialog
            .bg(cx.roles().menu)
            .title(title.clone())
            .w(px(width))
            .entrance(DialogEntrance::None)
            .child(view.clone())
    });
}

fn cancel(label: &'static str) -> Button {
    Button::new("cancel")
        .label(label)
        .on_click(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx))
}

const CHANGED: &str = "This changed by now. Look at it once more";

// A comment for the version.

struct CommentForm {
    editor: Entity<EditPage>,
    comment: Entity<InputState>,
}

/// "Publish with a comment".
pub fn comment(editor: Entity<EditPage>, window: &mut Window, cx: &mut App) {
    window.defer(cx, move |window, cx| {
        let hint = "What did you change?";
        let comment = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let form = cx.new(|cx: &mut Context<CommentForm>| {
            let listening = cx.subscribe_in(
                &comment,
                window,
                |this: &mut CommentForm, _, event, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.publish(window, cx);
                    }
                },
            );
            listening.detach();
            CommentForm {
                editor,
                comment: comment.clone(),
            }
        });
        window.open_dialog(cx, move |dialog, _, cx| {
            dialog
                .bg(cx.roles().menu)
                .title("Publish with a comment")
                .w(px(440.))
                .entrance(DialogEntrance::None)
                .child(form.clone())
        });
        window.defer(cx, move |window, cx| {
            comment.focus_handle(cx).focus(window, cx)
        });
    });
}

impl CommentForm {
    fn publish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let how = How {
            comment: self.comment.read(cx).value().to_string(),
            stays: false,
        };
        window.close_dialog(cx);
        let editor = self.editor.clone();
        window.defer(cx, move |window, cx| {
            editor.update(cx, |it, cx| it.publish(how, window, cx));
        });
    }
}

impl Render for CommentForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let help = div()
            .text_xs()
            .text_color(cx.roles().text_muted)
            .child("People see it in the version history of the page.");
        let input = Input::new(&self.comment).aria_label("Comment");
        let field = form::field()
            .label("Comment")
            .child(v_flex().gap_1().child(input).child(help));
        let publish = Button::new("publish-now")
            .primary()
            .label("Publish")
            .on_click(cx.listener(|this, _, window, cx| this.publish(window, cx)));
        let buttons = h_flex().justify_end().gap_2();
        v_flex()
            .gap_4()
            .child(form::v_form().child(field))
            .child(buttons.child(cancel("Cancel")).child(publish))
    }
}

// Which text stays.

/// A question for each place that two people changed.
struct Questions {
    merge: Merge,
    around: Rc<Around>,
    /// Whose text the other one is.
    theirs: SharedString,
    intro: SharedString,
    /// Both whole texts, below that.
    whole: Option<[Value; 2]>,
    /// What the button says that uses the answers.
    done: &'static str,
    act: Act,
    /// Beside it.
    others: Vec<Other>,
}

type Press = Rc<dyn Fn(&mut Window, &mut App)>;

/// Another way out.
struct Other {
    id: &'static str,
    label: &'static str,
    act: Press,
}

/// Where two people changed the same in the open page, or in what it publishes.
pub fn conflict(
    page: &WeakEntity<PageView>,
    merge: Merge,
    act: impl Fn(Merge, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(page) = page.upgrade() else { return };
    let page = page.read(cx);
    // It can also be this person, on another computer.
    let about = page.about.as_ref();
    let is_me = about.is_some_and(|it| it.content.changed_by.as_ref() == Some(&page.me));
    let changed_by = match is_me {
        true => Some("In Confluence".into()),
        false => about.and_then(|it| it.changed_by.clone()),
    };
    let questions = Questions {
        merge,
        around: page.around.clone(),
        theirs: changed_by.unwrap_or("Someone else".into()),
        intro: "You both changed the same place. Choose what stays.".into(),
        whole: None,
        done: "Use this",
        act: Rc::new(act),
        others: Vec::new(),
    };
    open("Solve the conflict", 760., questions, window, cx);
}

impl Questions {
    /// The two texts of one place, and what to do with them.
    fn question(
        &self,
        (at, count): (usize, usize),
        both: &Both,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let what = match both.place {
            Place::Title => "The title".to_string(),
            Place::Block(_) if count == 1 => "The text".into(),
            Place::Block(_) => format!("Place {}", at + 1),
        };
        let mut side = |name: SharedString, id: &'static str, value: &Option<Value>| {
            let around = &self.around;
            side(name, (id, at).into(), value.as_ref(), around, window, cx)
        };
        let texts = h_flex()
            .items_stretch()
            .gap_3()
            .child(side("Yours".into(), "mine", &both.mine))
            .child(side(self.theirs.clone(), "theirs", &both.theirs));
        let can_have_both =
            both.place != Place::Title && both.mine.is_some() && both.theirs.is_some();
        let choices = [
            ("keep-mine", "Keep yours", Choice::Mine, true),
            ("keep-theirs", "Keep theirs", Choice::Theirs, true),
            ("keep-both", "Keep both", Choice::Each, can_have_both),
        ];
        let choices = choices.into_iter().filter(|it| it.3);
        let choices = choices.map(|(id, label, choice, _)| {
            let is_on = both.choice == Some(choice);
            chosen(Button::new((id, at)), is_on, cx)
                .toggled(is_on)
                .small()
                .when(is_on, |it| it.icon(IconName::Check))
                .label(label)
                .accessibility_label(format!("{what}: {label}"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.merge.choose(at, choice);
                    cx.notify();
                }))
        });
        let choices: Vec<_> = choices.collect();
        let name = div().font_weight(FontWeight::SEMIBOLD).child(what.clone());
        v_flex()
            .id(("question", at))
            .role(Role::Group)
            .aria_label(what)
            .test_support()
            .gap_2()
            .child(name)
            .child(texts)
            .child(h_flex().gap_2().children(choices))
            .into_any_element()
    }
}

impl Questions {
    /// The two whole texts next to each other.
    fn whole(
        &self,
        [mine, theirs]: &[Value; 2],
        height: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let roles = cx.roles();
        let mut text = |name: SharedString, id: &'static str, doc: &Value| {
            let box_of = scrolls(id.into(), window, cx)
                .h(height)
                .p_3()
                .rounded(cx.theme().radius)
                .bg(roles.sunken)
                .role(Role::Document)
                .aria_label(name.clone())
                .test_support()
                .child(still((id, 0_usize).into(), doc, &self.around));
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(div().text_xs().text_color(roles.text_muted).child(name))
                .child(box_of)
        };
        h_flex()
            .gap_3()
            .child(text("Yours".into(), "my-version", mine))
            .child(text(self.theirs.clone(), "browser-version", theirs))
            .into_any_element()
    }
}

/// A box with a text that can be too long for it. Then Tab goes there, and the keys scroll it.
fn scrolls(id: gpui_kit::ElementId, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let scroll = window.use_keyed_state((id.clone(), "scroll"), cx, |_, _| ScrollHandle::new());
    let scroll = scroll.read(cx).clone();
    let roles = cx.roles();
    let (is_long, line) = (scroll.max_offset().y > px(0.), roles.accent_text);
    let keys = scroll.clone();
    div()
        .id(id)
        .overflow_y_scroll()
        .track_scroll(&scroll)
        .when(is_long, |it| it.tab_index(0))
        .focus_visible(|it| it.shadow(vec![ring(line, 2.)]))
        .on_key_down(move |event, window, cx| {
            let page = keys.bounds().size.height * 0.9;
            let by = match event.keystroke.key.as_str() {
                "down" => px(40.),
                "up" => px(-40.),
                "pagedown" => page,
                "pageup" => -page,
                _ => return,
            };
            let mut at = keys.offset();
            at.y = (at.y - by).clamp(-keys.max_offset().y, px(0.));
            keys.set_offset(at);
            window.refresh();
            cx.stop_propagation();
        })
}

/// One of the two texts, in a box with its owner above it.
fn side(
    name: SharedString,
    id: gpui_kit::ElementId,
    value: Option<&Value>,
    around: &Rc<Around>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let roles = cx.roles();
    let text = match value {
        None => {
            let gone = div().text_sm().text_color(roles.text_muted);
            gone.child("Removed").into_any_element()
        }
        Some(Value::String(title)) => div().child(title.clone()).into_any_element(),
        Some(block) => {
            let doc = serde_json::json!({"type": "doc", "version": 1, "content": [block]});
            still(id.clone(), &doc, around)
        }
    };
    v_flex()
        .flex_1()
        .min_w_0()
        .gap_1()
        .child(
            div()
                .text_xs()
                .text_color(roles.text_muted)
                .child(name.clone()),
        )
        .child(
            scrolls(id, window, cx)
                .role(Role::Document)
                .aria_label(name)
                .max_h(px(240.))
                .p_2()
                .rounded(cx.theme().radius)
                .bg(roles.sunken)
                .child(text),
        )
        .into_any_element()
}

fn still(id: gpui_kit::ElementId, doc: &Value, around: &Rc<Around>) -> AnyElement {
    let id = gpui_kit::ElementId::from((id, "text"));
    let blocks = jirst_core::adf::read(doc).into();
    let text = RichText::new(id, blocks, around.clone()).still();
    text.into_any_element()
}

impl Render for Questions {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let intro = div().text_sm().child(self.intro.clone());
        let both = std::mem::take(&mut self.merge.both);
        let questions = both.iter().enumerate();
        let questions: Vec<_> = questions
            .map(|(at, it)| self.question((at, both.len()), it, window, cx))
            .collect();
        self.merge.both = both;
        let use_them = Button::new("use-answers")
            .primary()
            .label(self.done)
            .disabled(!self.merge.is_answered())
            .on_click(cx.listener(|this, _, window, cx| {
                let (merge, act) = (this.merge.clone(), this.act.clone());
                window.close_dialog(cx);
                window.defer(cx, move |window, cx| act(merge, window, cx));
            }));
        let others = self.others.iter().map(|other| {
            let act = other.act.clone();
            Button::new(other.id)
                .label(other.label)
                .on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    let act = act.clone();
                    window.defer(cx, move |window, cx| act(window, cx));
                })
        });
        let others: Vec<_> = others.collect();
        let high = window.viewport_size().height;
        // In a low window the texts make room for the answers.
        let whole_height = (high * 0.25).min(px(220.));
        let whole = self
            .whole
            .as_ref()
            .map(|it| self.whole(it, whole_height, window, cx));
        // What is above and below the questions.
        let around = match whole {
            Some(_) => whole_height + px(280.),
            None => px(240.),
        };
        let questions = v_flex()
            .id("questions")
            .test_support()
            .max_h((high - around).clamp(px(120.), px(480.)))
            // For the ring around a button at the edge.
            .p_1()
            .m(px(-4.))
            .overflow_y_scroll()
            .gap_5()
            .children(questions);
        let buttons = h_flex()
            .flex_wrap()
            .justify_end()
            .gap_2()
            .child(cancel("Not now"))
            .children(others)
            .child(use_them);
        v_flex()
            .gap_4()
            .child(intro)
            .children(whole)
            .child(questions)
            .child(buttons)
    }
}

// A publish that waits or didn't work.

/// A publish in words, with what someone can do about it.
struct State {
    page: WeakEntity<PageView>,
    edit: WikiEdit,
}

impl PageView {
    /// Opens what fits how the publish is getting on.
    pub fn ask_about_publish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.publish.clone() else {
            return;
        };
        let (id, this) = (self.id, cx.weak_entity());
        match edit.state {
            WikiState::Conflict => {
                let question = self.copy.read(|store| store.conflict(id));
                let Some(merge) = question.ok().flatten().flatten() else {
                    return self.look_again(cx);
                };
                let page = this.clone();
                let act = move |merge: Merge, window: &mut Window, cx: &mut App| {
                    change(&page, window, cx, move |store| {
                        Ok(store.solve(id, &merge)?.is_some())
                    });
                };
                window.defer(cx, move |window, cx| {
                    conflict(&this, merge, act, window, cx)
                });
            }
            WikiState::Asks => self.ask_about_browser(edit.id, window, cx),
            _ => {
                let state = State { page: this, edit };
                window.defer(cx, move |window, cx| {
                    let title = match state.edit.state {
                        WikiState::Waiting | WikiState::Sending => "Publishing this page",
                        WikiState::Unsure => "Did this arrive?",
                        _ => "This isn't published",
                    };
                    open(title, 440., state, window, cx);
                });
            }
        }
    }

    /// Someone has changes in the browser that publishing would take away.
    fn ask_about_browser(&mut self, edit: i64, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.id;
        let read = self
            .copy
            .read(|store| Ok((store.browser_changes(edit)?, store.layers(id)?)));
        let Ok(Some((Some(changes), mine))) = read else {
            return self.look_again(cx);
        };
        let (this, theirs) = (cx.weak_entity(), changes.text);
        // The one that asks is the first, and another one can wait behind it.
        let mine = mine.into_iter().find(|it| it.kind == LayerKind::Publish);
        let mine = mine.map_or(Value::Null, |it| it.text.doc);
        let take = this.clone();
        let act: Act = Rc::new(move |merge, window, cx| {
            change(&take, window, cx, move |store| {
                store.answer_browser(edit, BrowserAnswer::Take(&merge), Utc::now())
            });
        });
        let publish = this.clone();
        let others = vec![
            Other {
                id: "copy-theirs",
                label: "Copy their text",
                act: copies(this, theirs.clone()),
            },
            Other {
                id: "publish-mine",
                label: "Publish yours",
                act: Rc::new(move |window, cx| {
                    change(&publish, window, cx, move |store| {
                        store.answer_browser(edit, BrowserAnswer::Mine, Utc::now())
                    });
                }),
            },
        ];
        let questions = Questions {
            merge: changes.merge,
            around: self.around.clone(),
            theirs: "In the browser".into(),
            intro: "Someone has changes to this page in the browser that aren't published. If you \
                    publish yours, theirs go. You can also take them along."
                .into(),
            whole: Some([mine, theirs.doc]),
            done: "Take them along",
            act,
            others,
        };
        window.defer(cx, move |window, cx| {
            open(
                "There are changes in the browser",
                760.,
                questions,
                window,
                cx,
            );
        });
    }

    fn look_again(&mut self, cx: &mut Context<Self>) {
        self.say(CHANGED, cx);
        self.read(cx);
    }

    pub fn clear_remarks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.id;
        self.remarks.clear();
        self.focus(cx).focus(window, cx);
        let clearing = self.copy.write(move |store| store.clear_remarks(id), cx);
        cx.spawn(async move |page, cx| {
            clearing.await;
            // The same page can be open beside this one.
            let _ = page.update(cx, |page, cx| {
                page.shell_later(move |shell, cx| shell.read_page_again(id, cx), cx);
            });
        })
        .detach();
        cx.notify();
    }
}

fn copies(page: WeakEntity<PageView>, text: Text) -> Press {
    Rc::new(move |window, cx| {
        let words = as_words(&text);
        let _ = page.update(cx, |page, cx| {
            page.with_shell(
                move |shell, _, cx| shell.copy_text(words, "Copied the text".into(), cx),
                window,
                cx,
            );
        });
    })
}

/// Does something about a publish. `false` from the store means that the question changed.
fn change(
    page: &WeakEntity<PageView>,
    window: &mut Window,
    cx: &mut App,
    act: impl FnOnce(&mut jirst_core::wiki::Store) -> Result<bool, jirst_core::store::StoreError>
    + Send
    + 'static,
) {
    let _ = page.update(cx, |page, cx| {
        // The button that asked for it can go away.
        page.focus(cx).focus(window, cx);
        let changing = page.copy.write(act, cx);
        let shell = page.shell.clone();
        cx.spawn(async move |page, cx| {
            let done = changing.await;
            // Also when the page is gone from the screen by then.
            let _ = shell.update(cx, |shell, cx| shell.send_wiki_edits(cx));
            let _ = page.update(cx, |page, cx| {
                match done {
                    Some(Ok(true)) => {}
                    Some(Ok(false)) => page.say(CHANGED, cx),
                    _ => page.say(NOT_NOW, cx),
                }
                page.read(cx);
                // What it lies on can be another text now.
                page.tell_editor(cx);
            });
        })
        .detach();
    });
}

impl Render for State {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let edit = self.edit.id;
        let words: SharedString = match &self.edit.state {
            WikiState::Refused(why) => {
                let said = why.to_string();
                let end = if said.ends_with(['.', '!', '?']) {
                    ""
                } else {
                    "."
                };
                format!("{said}{end} Your text is still here.").into()
            }
            WikiState::Unsure => {
                "Confluence didn't say whether it got this. Trying again can make a second version \
                 of the page."
                    .into()
            }
            _ => "Confluence doesn't have it yet. Jirst sends it as soon as it can.".into(),
        };
        let button = |id: &'static str, label: &'static str| Button::new(id).label(label);
        let is_waiting = matches!(self.edit.state, WikiState::Waiting | WikiState::Sending);
        let page = self.page.clone();
        let take_back = button("take-back", "Back to draft").on_click(move |_, window, cx| {
            window.close_dialog(cx);
            change(&page, window, cx, move |store| {
                Ok(store.back_to_draft(edit)?.is_ok())
            });
        });
        let page = self.page.clone();
        let again = (!is_waiting).then(|| {
            button("retry-publish", "Try again").on_click(move |_, window, cx| {
                window.close_dialog(cx);
                change(&page, window, cx, move |store| {
                    store.retry(edit).map(|()| true)
                });
            })
        });
        let page = self.page.clone();
        let is_trashed = self.edit.state == WikiState::Refused(Why::Trashed);
        let restore = is_trashed.then(|| {
            let restore = button("restore-and-publish", "Restore and publish").primary();
            restore.on_click(move |_, window, cx| {
                window.close_dialog(cx);
                change(&page, window, cx, move |store| {
                    store.restore_and_publish(edit).map(|()| true)
                });
            })
        });
        let page = self.page.clone();
        let copy = (!is_waiting).then(|| {
            button("copy-mine", "Copy my text").on_click(move |_, window, cx| {
                let text = page.read_with(cx, |page, _| page.text_of_publish());
                if let Ok(Some(text)) = text {
                    copies(page.clone(), text)(window, cx);
                }
            })
        });
        let text = div()
            .id("publish-says")
            .role(Role::Note)
            .aria_label(words.clone())
            .test_support()
            .text_sm()
            .child(words);
        let buttons = h_flex()
            .flex_wrap()
            .justify_end()
            .gap_2()
            .children(copy)
            .child(take_back)
            .children(again)
            .children(restore);
        v_flex().gap_4().child(text).child(buttons)
    }
}
