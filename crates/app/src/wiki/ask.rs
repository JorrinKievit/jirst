//! What someone has to decide before a page can be published: a comment for the version, which text
//! stays where two changed the same, and what happens to changes in the browser.

use std::{collections::HashMap, rc::Rc};

use chrono::Utc;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, FontWeight, IntoElement, Pixels,
    Render, Role, ScrollHandle, SharedString, Stateful, Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::{TestSupportExt, actions::Cancel},
    component::{
        ActiveTheme, Disableable, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogEntrance,
        form, h_flex,
        input::{Input, InputEvent, InputState},
        live_region::LiveRegion,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf,
    store::StoreError,
    wiki::{
        BrowserAnswer, BrowserChanges, LayerKind, Store, Text,
        compare::{Side, compare_blocks, compare_titles, marked},
        edits::{Why, WikiEdit, WikiState},
        merge::{Both, Choice, Merge, Place},
    },
};
use serde_json::{Value, json};

use super::{
    edit::{EditPage, How, NOT_NOW, as_words, problem_of_title},
    edit_bar::title_problem,
    page::PageView,
};
use crate::{
    edit::comment::confirm,
    editor::{self, Mentionable, RichText as TextEditor, RichTextEvent},
    panel::rich_text::{Around, RichText},
    theme::{ActiveRoles, ring},
    ui::chosen,
};

/// The words for yes and no when someone throws their changes away.
pub const DISCARD: (&str, &str) = ("Discard changes", "Keep them");

/// What came of the answers.
pub enum Answer {
    Done,
    /// It is another question by now, or none.
    Changed(Option<Merge>),
    /// The same for the browser, with my whole text and theirs.
    InBrowser(Box<(Merge, [Value; 2])>),
    /// Nothing is stored.
    Failed,
}

type Act = Rc<dyn Fn(Merge, &mut Window, &mut App) -> Task<Answer>>;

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

/// The steps that make a page, and a folder or smart link.
const CREATE: &str = "create";
const MAKE: &str = "make";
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
    page: WeakEntity<PageView>,
    merge: Merge,
    /// Of each question both texts, with what changed in them. `None` for one that is gone.
    drawn: Vec<[Option<Blocks>; 2]>,
    /// What someone writes themselves, by the number of the question.
    own: HashMap<usize, Own>,
    /// What someone wrote that the answers don't have, such as for a place that is no question any
    /// more.
    left: Vec<String>,
    /// The answers are on their way to the copy.
    is_busy: bool,
    /// Why they didn't get there.
    trouble: Option<&'static str>,
    /// What went to the copy of each own text.
    sent: HashMap<usize, Value>,
    /// There is nothing to answer any more.
    is_over: bool,
    focus: FocusHandle,
    people: Option<Mentionable>,
    around: Rc<Around>,
    /// Whose text the other one is.
    theirs: SharedString,
    intro: SharedString,
    /// Both whole texts, below that.
    whole: Option<[Blocks; 2]>,
    /// What the button says that uses the answers.
    done: &'static str,
    act: Act,
    /// Beside it.
    others: Vec<Other>,
}

type Blocks = Rc<[adf::Block]>;

/// A text in the place of both.
struct Own {
    editor: Entity<TextEditor>,
    /// What it started with.
    start: Value,
    /// Why it can't go there.
    problem: Option<&'static str>,
    _listening: Subscription,
}

impl Own {
    fn is_changed(&self, cx: &App) -> bool {
        written(&self.editor, cx) != self.start
    }
}

fn written(editor: &Entity<TextEditor>, cx: &App) -> Value {
    let editor = editor.read(cx);
    // A title has only a line.
    json!([editor.line(), editor.document()])
}

fn blocks(content: Vec<Value>) -> Blocks {
    adf::read(&json!({"type": "doc", "version": 1, "content": content})).into()
}

/// One of the two texts of a question, with what it changed marked in it.
fn drawn(both: &Both, side: &Option<Value>) -> Option<Blocks> {
    let side = side.as_ref()?;
    let change = match (&both.base, side) {
        (Some(Value::String(base)), Value::String(side)) => compare_titles(base, side),
        (None, Value::String(side)) => compare_titles(side, side),
        (Some(base), side) => compare_blocks(base, side),
        (None, side) => return Some(blocks(vec![side.clone()])),
    };
    Some(blocks(marked(&change, Side::Both)))
}

/// Whether someone can write another text there. What only some blocks can be in takes no others.
fn can_write(both: &Both) -> bool {
    match &both.place {
        Place::Title => true,
        Place::Block(place) if place.len() == 1 => true,
        Place::Block(_) => {
            let mut sides = [&both.mine, &both.theirs].into_iter().flatten();
            sides.all(|it| adf::kind(it) == "paragraph")
        }
    }
}

type Press = Rc<dyn Fn(&mut Window, &mut App)>;

/// Another way out.
struct Other {
    id: &'static str,
    label: &'static str,
    /// Whether the questions go away with it.
    closes: bool,
    act: Press,
}

/// Where two people changed the same in the open page, or in what it publishes.
pub fn conflict(
    page: &WeakEntity<PageView>,
    merge: Merge,
    done: &'static str,
    act: impl Fn(Merge, &mut Window, &mut App) -> Task<Answer> + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(shown) = page.upgrade() else { return };
    let (this, page) = (page.clone(), shown.read(cx));
    let questions = Questions {
        page: this,
        drawn: all_drawn(&merge),
        merge,
        own: HashMap::new(),
        left: Vec::new(),
        is_busy: false,
        trouble: None,
        is_over: false,
        sent: HashMap::new(),
        focus: cx.focus_handle(),
        people: page.people(cx),
        around: page.around_still.clone(),
        theirs: who_changed(page),
        intro: "You both changed the same place. Choose what stays. Where only a part is \
                different, underlined words are new, and words with a line through them were there \
                before."
            .into(),
        whole: None,
        done,
        act: Rc::new(act),
        others: Vec::new(),
    };
    open_questions("Solve the conflict", questions, window, cx);
}

/// Whose text the published one is.
fn who_changed(page: &PageView) -> SharedString {
    let about = page.about.as_ref();
    // It can also be this person, on another computer.
    let is_me = about.is_some_and(|it| it.content.changed_by.as_ref() == Some(&page.me));
    let changed_by = match is_me {
        true => Some("In Confluence".into()),
        false => about.and_then(|it| it.changed_by.clone()),
    };
    changed_by.unwrap_or("Someone else".into())
}

fn all_drawn(merge: &Merge) -> Vec<[Option<Blocks>; 2]> {
    let all = merge.both.iter();
    all.map(|it| [&it.mine, &it.theirs].map(|side| drawn(it, side)))
        .collect()
}

/// What someone wrote in it isn't lost without a question.
fn open_questions(title: &'static str, view: Questions, window: &mut Window, cx: &mut App) {
    let view = cx.new(|_| view);
    window.open_dialog(cx, move |dialog, _, cx| {
        let closing = view.clone();
        dialog
            .bg(cx.roles().menu)
            .title(title)
            .w(px(760.))
            .entrance(DialogEntrance::None)
            .overlay_closable(false)
            .on_cancel(move |_, window, cx| {
                let view = closing.read(cx);
                if view.is_busy {
                    return false;
                }
                let has_own = view.has_own(cx);
                if has_own {
                    let close = |window: &mut Window, cx: &mut App| window.close_dialog(cx);
                    throw_away(close, window, cx);
                }
                !has_own
            })
            .child(view.clone())
    });
}

fn throw_away(act: impl Fn(&mut Window, &mut App) + 'static, window: &mut Window, cx: &mut App) {
    let words = ("Throw away", "Go on writing");
    confirm("Throw away what you wrote here?", words, act, window, cx);
}

impl Questions {
    /// Whether someone wrote something here.
    fn has_own(&self, cx: &App) -> bool {
        !self.left.is_empty() || self.own.values().any(|it| it.is_changed(cx))
    }

    /// The questions stay until the copy has the answers, because someone can have written one.
    fn use_answers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy {
            return;
        }
        (self.is_busy, self.trouble) = (true, None);
        let own = self.own.iter();
        self.sent = own.map(|it| (*it.0, written(&it.1.editor, cx))).collect();
        cx.notify();
        let answering = (self.act)(self.merge.clone(), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let answer = answering.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_busy = false;
                this.answered(answer, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn answered(&mut self, answer: Answer, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.page.clone();
        match answer {
            Answer::Failed => return self.trouble = Some(NOT_NOW),
            Answer::InBrowser(question) => {
                let (merge, whole) = *question;
                self.whole = Some(whole.map(|it| adf::read(&it).into()));
                self.ask_again(Some(merge), window, cx);
                return self.trouble = Some(CHANGED);
            }
            Answer::Changed(question) => {
                if self.whole.is_none()
                    && let Some(page) = page.upgrade()
                {
                    self.theirs = who_changed(page.read(cx));
                }
                let is_gone = question.is_none();
                self.ask_again(question, window, cx);
                if !is_gone || self.has_own(cx) {
                    return self.trouble = Some(CHANGED);
                }
                let _ = page.update(cx, |page, cx| page.say(CHANGED, cx));
            }
            Answer::Done => {
                self.keep_unsent(cx);
                if !self.left.is_empty() {
                    self.focus.focus(window, cx);
                    return self.trouble = Some("Your answers are used, but not this text");
                }
            }
        }
        window.close_dialog(cx);
        window.defer(cx, move |window, cx| {
            let _ = page.update(cx, |page, cx| page.focus(cx).focus(window, cx));
        });
    }

    /// The questions are answered. What someone typed after that isn't in the answers.
    fn keep_unsent(&mut self, cx: &App) {
        let both = std::mem::take(&mut self.merge.both);
        for (at, own) in self.own.drain() {
            let is_used = both[at].choice == Some(Choice::Own);
            if is_used && self.sent.get(&at) != Some(&written(&own.editor, cx)) {
                self.left.push(words_of(&own.editor, &both[at], cx));
            }
        }
        self.drawn.clear();
        self.is_over = true;
    }

    /// Other questions, with what someone wrote for the ones before.
    fn ask_again(&mut self, question: Option<Merge>, window: &mut Window, cx: &mut Context<Self>) {
        self.is_over = question.is_none();
        let old = std::mem::take(&mut self.merge.both);
        if let Some(question) = question {
            self.merge = question;
        }
        self.drawn = all_drawn(&self.merge);
        let mut all: Vec<_> = self.own.drain().collect();
        all.sort_by_key(|it| it.0);
        for (at, own) in all {
            let was = &old[at];
            // Places move, so it goes by what I had there, or else by what we both started from.
            let is_free = |new: &usize| {
                let (is_title, it) = (was.place == Place::Title, &self.merge.both[*new]);
                !self.own.contains_key(new)
                    && (it.place == Place::Title) == is_title
                    && can_write(it)
            };
            let find = |same: fn(&Both, &Both) -> bool| {
                let all = 0..self.merge.both.len();
                let all = all.filter(|new| is_free(new) && same(was, &self.merge.both[*new]));
                // Two paragraphs can have the same words.
                all.min_by_key(|new| (self.merge.both[*new].theirs != was.theirs, new.abs_diff(at)))
            };
            let new = find(|a, b| a.mine == b.mine && a.base == b.base)
                .or_else(|| find(|a, b| a.mine.is_some() && a.mine == b.mine))
                .or_else(|| find(|a, b| a.base.is_some() && a.base == b.base));
            let Some(new) = new else {
                if own.is_changed(cx) {
                    self.left.push(words_of(&own.editor, was, cx));
                }
                continue;
            };
            self.own.insert(new, own);
            if was.choice == Some(Choice::Own) {
                self.take_own(new, cx);
            }
        }
        // What asks the same keeps its answer.
        for was in &old {
            let same = |it: &Both| {
                it.choice.is_none()
                    && (&it.base, &it.mine, &it.theirs) == (&was.base, &was.mine, &was.theirs)
            };
            let at = self.merge.both.iter().position(same);
            if let (Some(at), Some(choice)) = (at, was.choice)
                && choice != Choice::Own
            {
                self.merge.choose(at, choice);
            }
        }
        // The button that had it is off now.
        let both = self.merge.both.iter().enumerate();
        let mut shown = both.filter(|it| it.1.choice == Some(Choice::Own));
        let own = shown.find_map(|it| self.own.get(&it.0));
        let focus = own.map_or(self.focus.clone(), |it| it.editor.focus_handle(cx));
        focus.focus(window, cx);
    }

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
        let [mine, theirs] = &self.drawn[at];
        let is_title = both.place == Place::Title;
        let mut side = |name: SharedString, id: &'static str, text: &Option<Blocks>| {
            let text = text
                .as_ref()
                .map(|it| still((id, at).into(), it, &self.around));
            side(name, (id, at).into(), text, window, cx)
        };
        let texts = h_flex()
            .items_stretch()
            .gap_3()
            .child(side("Yours".into(), "mine", mine))
            .child(side(self.theirs.clone(), "theirs", theirs));
        let can_have_both = !is_title && both.mine.is_some() && both.theirs.is_some();
        let choices = [
            ("keep-mine", "Keep yours", Choice::Mine, true),
            ("keep-theirs", "Keep theirs", Choice::Theirs, true),
            ("keep-both", "Keep both", Choice::Each, can_have_both),
            ("write-own", "Edit", Choice::Own, can_write(both)),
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
                .on_click(cx.listener(move |this, _, window, cx| {
                    match choice {
                        Choice::Own => this.write_own(at, window, cx),
                        _ => this.merge.choose(at, choice),
                    }
                    cx.notify();
                }))
        });
        let choices: Vec<_> = choices.collect();
        let own = self.own.get(&at);
        let own = own.filter(|_| both.choice == Some(Choice::Own)).map(|own| {
            let problem = own.problem.map(|it| title_problem(it.into(), cx));
            v_flex().child(own.editor.clone()).children(problem)
        });
        let name = div().font_weight(FontWeight::SEMIBOLD).child(what.clone());
        v_flex()
            .id(("question", at))
            .role(Role::Group)
            .aria_label(what)
            .test_support()
            .gap_2()
            .child(name)
            .child(texts)
            .child(h_flex().flex_wrap().gap_2().children(choices))
            .children(own)
            .into_any_element()
    }

    /// Opens a text of their own for this place, which starts with what is there now.
    fn write_own(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(own) = self.own.get(&at) {
            own.editor.focus_handle(cx).focus(window, cx);
            return self.take_own(at, cx);
        }
        let both = &self.merge.both[at];
        let is_title = both.place == Place::Title;
        let start = match both.choice {
            Some(Choice::Theirs) => vec![&both.theirs],
            Some(Choice::Each) => vec![&both.mine, &both.theirs],
            _ if both.mine.is_none() => vec![&both.theirs],
            _ => vec![&both.mine],
        };
        let start: Vec<_> = start.into_iter().flatten().cloned().collect();
        let doc = match is_title {
            true => start.into_iter().next().unwrap_or_default(),
            false => json!({"type": "doc", "version": 1, "content": start}),
        };
        let about = editor::About {
            name: "Your text for this place".into(),
            hint: "Write what stays here".into(),
            plain: is_title,
            people: self.people.clone(),
            pictures: self.around.clone(),
            no_files: true,
            grows: true,
            ..editor::About::default()
        };
        let editor = cx.new(|cx| TextEditor::new(Some(&doc), about, window, cx));
        let hear = move |this: &mut Questions,
                         editor: &Entity<TextEditor>,
                         event: &RichTextEvent,
                         window: &mut Window,
                         cx: &mut Context<Questions>| {
            match event {
                // Its number changes with the questions.
                RichTextEvent::Changed => {
                    let at = this.own.iter().find(|it| it.1.editor == *editor);
                    if let Some(at) = at.map(|it| *it.0) {
                        this.take_own(at, cx);
                    }
                }
                // Of the dialog, which asks before this text goes.
                RichTextEvent::Leave => window.dispatch_action(Box::new(Cancel), cx),
                _ => {}
            }
        };
        let listening = cx.subscribe_in(&editor, window, hear);
        editor.focus_handle(cx).focus(window, cx);
        let own = Own {
            start: written(&editor, cx),
            editor,
            problem: None,
            _listening: listening,
        };
        self.own.insert(at, own);
        self.take_own(at, cx);
    }

    fn take_own(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(own) = self.own.get_mut(&at) else {
            return;
        };
        let text = own.editor.read(cx);
        let (blocks, problem) = match &self.merge.both[at].place {
            Place::Title => {
                let title = text.line().trim().to_string();
                (vec![Value::String(title.clone())], problem_of_title(&title))
            }
            Place::Block(place) => {
                let doc = text.document().unwrap_or_default();
                let blocks = adf::content(&doc).to_vec();
                let is_nested = place.len() > 1;
                let mut kinds = blocks.iter().map(adf::kind);
                let problem = match is_nested {
                    true if blocks.is_empty() => Some("Write something here"),
                    true if kinds.any(|it| it != "paragraph") => {
                        Some("Only plain paragraphs fit in this place")
                    }
                    _ => None,
                };
                (blocks, problem)
            }
        };
        own.problem = problem;
        // One that can't go there keeps the button off.
        if problem.is_none() {
            self.merge.write(at, blocks);
        } else if self.merge.both[at].choice != Some(Choice::Own) {
            let old = self.merge.both[at].shown_now();
            self.merge.write(at, old);
        }
        cx.notify();
    }

    fn is_answered(&self) -> bool {
        let is_own = |at: &usize| self.merge.both[*at].choice == Some(Choice::Own);
        let mut own = self.own.iter().filter(|it| is_own(it.0));
        self.merge.is_answered() && own.all(|it| it.1.problem.is_none())
    }
}

impl Questions {
    /// The two whole texts next to each other.
    fn whole(
        &self,
        [mine, theirs]: &[Blocks; 2],
        height: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let roles = cx.roles();
        let mut text = |name: SharedString, id: &'static str, text: &Blocks| {
            let box_of = scrolls(id.into(), window, cx)
                .h(height)
                .p_3()
                .rounded(cx.theme().radius)
                .bg(roles.sunken)
                .role(Role::Document)
                .aria_label(name.clone())
                .test_support()
                .child(still((id, 0_usize).into(), text, &self.around));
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
    text: Option<AnyElement>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let roles = cx.roles();
    let text = text.unwrap_or_else(|| {
        let gone = div().text_sm().text_color(roles.text_muted);
        gone.child("Removed").into_any_element()
    });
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

fn still(id: gpui_kit::ElementId, blocks: &Blocks, around: &Rc<Around>) -> AnyElement {
    let id = gpui_kit::ElementId::from((id, "text"));
    let text = RichText::new(id, blocks.clone(), around.clone()).still();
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
            .disabled(self.is_busy || !self.is_answered())
            .on_click(cx.listener(|this, _, window, cx| this.use_answers(window, cx)));
        let has_own = self.has_own(cx);
        let others = self.others.iter().map(|other| {
            let (act, closes) = (other.act.clone(), other.closes);
            let button = Button::new(other.id)
                .label(other.label)
                .disabled(self.is_busy);
            button.on_click(move |_, window, cx| {
                if !closes {
                    return act(window, cx);
                }
                let act = act.clone();
                let leave = move |window: &mut Window, cx: &mut App| {
                    window.close_dialog(cx);
                    let act = act.clone();
                    window.defer(cx, move |window, cx| act(window, cx));
                };
                match has_own {
                    true => throw_away(leave, window, cx),
                    false => leave(window, cx),
                }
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
            .track_focus(&self.focus)
            .test_support()
            .max_h((high - around).clamp(px(120.), px(480.)))
            // For the ring around a button at the edge.
            .p_1()
            .m(px(-4.))
            .overflow_y_scroll()
            .gap_5()
            .children(questions)
            .children(self.left.iter().enumerate().map(|(at, words)| {
                let (page, copied) = (self.page.clone(), words.clone());
                let copy = Button::new(("copy-own", at))
                    .small()
                    .label("Copy it")
                    .accessibility_label("Copy what you wrote")
                    .on_click(move |_, window, cx| copy_words(&page, copied.clone(), window, cx));
                v_flex()
                    .id(("left", at))
                    .test_support()
                    .gap_2()
                    .items_start()
                    .text_sm()
                    .child("You wrote this, but it isn't in the page:")
                    .child(
                        div()
                            .w_full()
                            .p_2()
                            .rounded(cx.theme().radius)
                            .bg(cx.roles().sunken)
                            .child(words.clone()),
                    )
                    .child(copy)
            }));
        // In the row of the buttons, so that nothing moves.
        let trouble = div()
            .id("answers-trouble")
            .role(Role::Status)
            .aria_label(self.trouble.unwrap_or_default())
            .test_support()
            .flex_1()
            .min_w_0()
            .text_sm()
            .child(LiveRegion::new(
                "answers-heard",
                self.trouble.unwrap_or_default(),
            ))
            .children(self.trouble);
        let buttons = h_flex()
            .flex_wrap()
            .justify_end()
            .gap_2()
            .child(trouble)
            .child(cancel(if self.is_over { "Close" } else { "Not now" }).disabled(self.is_busy))
            .children(others)
            .when(!self.is_over, |it| it.child(use_them));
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
                let done = if edit.is_live() {
                    "Use this"
                } else {
                    "Publish"
                };
                let act = move |merge: Merge, _: &mut Window, cx: &mut App| {
                    answer(&page, cx, move |store| {
                        Ok(match store.solve(id, &merge)? {
                            Some(_) => Answer::Done,
                            None => Answer::Changed(store.conflict(id)?),
                        })
                    })
                };
                window.defer(cx, move |window, cx| {
                    conflict(&this, merge, done, act, window, cx)
                });
            }
            WikiState::Asks => self.ask_about_browser(edit.id, window, cx),
            _ => {
                let state = State { page: this, edit };
                window.defer(cx, move |window, cx| {
                    let title = match state.edit.state {
                        _ if state.edit.step == MAKE => "This isn't in Confluence",
                        WikiState::Waiting | WikiState::Sending if state.edit.is_live() => {
                            "Saving this live doc"
                        }
                        WikiState::Waiting | WikiState::Sending => "Publishing this page",
                        WikiState::Unsure => "Did this arrive?",
                        _ if state.edit.is_live() => "This isn't saved in Confluence",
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
        let read = self.copy.read(|store| browser_question(store, edit, id));
        let Ok(Some(Some((changes, mine)))) = read else {
            return self.look_again(cx);
        };
        let (this, theirs) = (cx.weak_entity(), changes.text);
        let take = this.clone();
        let act: Act = Rc::new(move |merge, _, cx| {
            answer(&take, cx, move |store| {
                let is_done =
                    store.answer_browser(edit, BrowserAnswer::Take(&merge), Utc::now())?;
                Ok(match is_done {
                    true => Answer::Done,
                    false => match browser_question(store, edit, id)? {
                        Some((changes, mine)) => {
                            Answer::InBrowser(Box::new((changes.merge, [mine, changes.text.doc])))
                        }
                        None => Answer::Changed(None),
                    },
                })
            })
        });
        let publish = this.clone();
        let others = vec![
            Other {
                id: "copy-theirs",
                label: "Copy their text",
                closes: false,
                act: copies(this.clone(), edit, theirs.clone()),
            },
            Other {
                id: "publish-mine",
                label: "Publish yours",
                closes: true,
                act: Rc::new(move |window, cx| {
                    change(&publish, window, cx, move |store| {
                        store.answer_browser(edit, BrowserAnswer::Mine, Utc::now())
                    });
                }),
            },
        ];
        let whole = [&mine, &theirs.doc].map(|it| adf::read(it).into());
        let questions = Questions {
            page: this,
            drawn: all_drawn(&changes.merge),
            merge: changes.merge,
            own: HashMap::new(),
            left: Vec::new(),
            is_busy: false,
            trouble: None,
            is_over: false,
            sent: HashMap::new(),
            focus: cx.focus_handle(),
            people: self.people(cx),
            around: self.around_still.clone(),
            theirs: "In the browser".into(),
            intro: "Someone has changes to this page in the browser that aren't published. If you \
                    publish yours, theirs go. You can also take them along."
                .into(),
            whole: Some(whole),
            done: "Take them along",
            act,
            others,
        };
        window.defer(cx, move |window, cx| {
            open_questions("There are changes in the browser", questions, window, cx);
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

/// What the browser has, and my whole text.
fn browser_question(
    store: &Store,
    edit: i64,
    id: u64,
) -> Result<Option<(BrowserChanges, Value)>, StoreError> {
    let Some(changes) = store.browser_changes(edit)? else {
        return Ok(None);
    };
    // The one that asks is the first, and another one can wait behind it.
    let mut mine = store.layers(id)?.into_iter();
    let mine = mine.find(|it| it.kind == LayerKind::Publish);
    Ok(Some((changes, mine.map_or(Value::Null, |it| it.text.doc))))
}

/// `text` is for when the copy can't say what the browser has by now.
fn copies(page: WeakEntity<PageView>, edit: i64, text: Text) -> Press {
    Rc::new(move |window, cx| {
        let now = page.upgrade().and_then(|page| {
            let copy = &page.read(cx).copy;
            copy.read(|store| store.browser_changes(edit)).ok()??
        });
        let words = as_words(&now.map_or_else(|| text.clone(), |it| it.text));
        copy_words(&page, words, window, cx);
    })
}

fn copy_words(page: &WeakEntity<PageView>, words: String, window: &mut Window, cx: &mut App) {
    let _ = page.update(cx, |page, cx| {
        page.with_shell(
            move |shell, _, cx| shell.copy_text(words, "Copied the text".into(), cx),
            window,
            cx,
        );
    });
}

/// What someone wrote for a place.
fn words_of(editor: &Entity<TextEditor>, both: &Both, cx: &App) -> String {
    let text = editor.read(cx);
    if both.place == Place::Title {
        return text.line().trim().into();
    }
    let doc = text.document().unwrap_or_default();
    adf::to_markdown(&doc).unwrap_or_else(|| adf::plain(&doc))
}

/// Changes the copy, and shows and sends what came of it.
fn store_it<T: Send + 'static>(
    page: &mut PageView,
    act: impl FnOnce(&mut Store) -> Result<T, StoreError> + Send + 'static,
    cx: &mut Context<PageView>,
) -> Task<Option<Result<T, StoreError>>> {
    let changing = page.copy.write(act, cx);
    let shell = page.shell.clone();
    cx.spawn(async move |page, cx| {
        let done = changing.await;
        // Also when the page is gone from the screen by then.
        let _ = shell.update(cx, |shell, cx| shell.send_wiki_edits(cx));
        let _ = page.update(cx, |page, cx| {
            page.read(cx);
            // What it lies on can be another text now.
            page.tell_editor(cx);
        });
        done
    })
}

/// The answers to the questions about a publish.
fn answer(
    page: &WeakEntity<PageView>,
    cx: &mut App,
    act: impl FnOnce(&mut Store) -> Result<Answer, StoreError> + Send + 'static,
) -> Task<Answer> {
    let Ok(storing) = page.update(cx, |page, cx| store_it(page, act, cx)) else {
        return Task::ready(Answer::Failed);
    };
    cx.spawn(async move |_| match storing.await {
        Some(Ok(answer)) => answer,
        _ => Answer::Failed,
    })
}

/// Does something about a publish. `false` from the store means that the question changed.
fn change(
    page: &WeakEntity<PageView>,
    window: &mut Window,
    cx: &mut App,
    act: impl FnOnce(&mut Store) -> Result<bool, StoreError> + Send + 'static,
) {
    let _ = page.update(cx, |page, cx| {
        // The button that asked for it can go away.
        page.focus(cx).focus(window, cx);
        let storing = store_it(page, act, cx);
        cx.spawn(async move |page, cx| {
            let done = storing.await;
            let _ = page.update(cx, |page, cx| match done {
                Some(Ok(true)) => {}
                Some(Ok(false)) => page.say(CHANGED, cx),
                _ => page.say(NOT_NOW, cx),
            });
        })
        .detach();
    });
}

impl Render for State {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let edit = self.edit.id;
        // A folder or smart link has no text, so taking it back takes all of it.
        let is_made = self.edit.step == MAKE;
        let words: SharedString = match &self.edit.state {
            WikiState::Refused(why) => {
                let said = why.to_string();
                let end = if said.ends_with(['.', '!', '?']) {
                    ""
                } else {
                    "."
                };
                let mine = if is_made {
                    ""
                } else {
                    " Your text is still here."
                };
                format!("{said}{end}{mine}").into()
            }
            WikiState::Unsure if is_made || self.edit.step == CREATE => {
                "Confluence didn't say whether it got this. Trying again can make it twice.".into()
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
        let (page, id) = (self.page.clone(), self.edit.content);
        let words_back = match is_made {
            true => "Delete",
            false if self.edit.is_live() => "Don't send",
            false => "Back to draft",
        };
        let take_back = button("take-back", words_back).on_click(move |_, window, cx| {
            window.close_dialog(cx);
            if is_made {
                let _ = page.update(cx, |page, cx| {
                    page.with_shell(move |shell, _, cx| shell.delete_unmade(id, cx), window, cx);
                });
                return;
            }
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
        let copy = (!is_waiting && !is_made).then(|| {
            button("copy-mine", "Copy my text").on_click(move |_, window, cx| {
                let text = page.read_with(cx, |page, _| page.text_of_publish());
                if let Ok(Some(text)) = text {
                    copy_words(&page, as_words(&text), window, cx);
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
