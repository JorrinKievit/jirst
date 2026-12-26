//! A field to write a query in, with colours, suggestions, and mistakes at the place where they
//! are.

pub mod sample;
#[cfg(test)]
mod tests;

use std::{cell::Cell, collections::HashMap, mem, ops::Range, sync::Arc, time::Duration};

use gpui_kit::{
    App, Bounds, Context, Empty, Entity, EntityId, EventEmitter, FocusHandle, Focusable, FontStyle,
    FontWeight, HighlightStyle, IntoElement, KeyBinding, MouseButton, Pixels, Render, Role,
    ScrollHandle, SharedString, Subscription, Task, TextAlign, TextRun, UnderlineStyle, WeakEntity,
    Window, actions, anchored,
    assets::IconName,
    base::{POPUP_PRIORITY, TestSupportExt, layer_priority},
    canvas,
    component::{
        ActiveTheme, Sizable, Theme, ThemeStyled,
        button::{Button, ButtonVariants},
        h_flex,
        input::{
            Enter, Escape, IndentInline, InlineToken, InputContent, InputEvent, MoveDown, MoveUp,
            OutdentInline, TextDecoration, Textarea, TextareaState,
        },
        v_flex,
    },
    deferred, div, fill, point,
    prelude::*,
    px, size,
};
use jirst_core::{
    ask::Questions,
    jql::{Piece, PieceKind, Query, parse, pieces},
    query::{Asked, PersonIn, Suggestion, SuggestionKind},
};

use crate::{
    theme::{ActiveRoles, Roles, focus_ring, input_background},
    ui::{enter_bar, name, time_until_drawn, web_link},
};

actions!(jirst, [ShowSuggestions]);

const CONTEXT: &str = "JqlEditor";
/// Jira's page about JQL.
const HELP: &str = "https://support.atlassian.com/jira-software-cloud/docs/\
                    use-advanced-search-with-jira-query-language-jql/";
/// After the last key.
const ASK_AFTER: Duration = Duration::from_millis(250);
const CHECK_AFTER: Duration = Duration::from_millis(500);
/// By itself it gets no higher than this many lines.
const GROWS_TO: usize = 6;
/// How many lines there are after "Expand", and what someone can make of that.
const EXPANDED: usize = 8;
const FEWEST: usize = 3;
const MOST: usize = 24;
/// Room for the numbers of the lines.
const NUMBERS: Pixels = px(28.);
/// How wide the list is.
const LIST: Pixels = px(280.);

pub fn init(cx: &mut App) {
    let key = KeyBinding::new("ctrl-space", ShowSuggestions, Some(CONTEXT));
    cx.bind_keys([key]);
}

/// What the screen around the editor knows of the site. The editor doesn't call it while it is
/// being made, so that screen can make it.
pub trait Knows {
    fn suggest(&self, jql: &str, caret: usize, cx: &App) -> Option<Asked>;
    /// Where the query names a person.
    fn people(&self, jql: &str, cx: &App) -> Vec<PersonIn>;
    /// Whether Jirst can answer it. Then nothing in it is unknown, and Jira isn't asked.
    fn can_answer(&self, query: &Query, cx: &App) -> bool;
    /// `None` while nothing can be asked.
    fn questions(&self, cx: &App) -> Option<Arc<dyn Questions>>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JqlEvent {
    /// There is another text, or something else to say about it.
    Changed,
    /// Someone wants the results, and there is no mistake in it.
    Run,
    /// The focus went somewhere else. Also this one waits for what Jira says about the query.
    Left,
}

/// The list under the caret.
struct Suggestions {
    /// The part of the text that one of them takes the place of.
    replaces: Range<usize>,
    all: Vec<Suggestion>,
    /// `None` while nothing is typed that one of them completes. Then Enter runs the query.
    chosen: Option<usize>,
    /// Someone asked for the list or chose in it, so the choice stays.
    is_theirs: bool,
    scroll: ScrollHandle,
}

/// The grip under an editor, while it is dragged.
struct Grip {
    editor: EntityId,
    /// How many lines there were, and where the pointer was.
    lines: usize,
    from: Cell<Pixels>,
}

struct Mistake {
    range: Range<usize>,
    message: &'static str,
}

pub struct JqlEditor {
    /// For screen readers.
    name: SharedString,
    knows: Box<dyn Knows>,
    input: Entity<TextareaState>,
    /// The text and caret that everything below is about.
    text: SharedString,
    caret: usize,
    /// Someone tried to run it, so a mistake shows also while the caret is at it.
    tried: bool,
    mistake: Option<Mistake>,
    /// Why Jira refuses it.
    refused: Option<SharedString>,
    /// The last query that was fine, so Jira isn't asked again.
    accepted: SharedString,
    list: Option<Suggestions>,
    /// The next change comes from a suggestion that ends the word.
    is_done: bool,
    /// People that Jira suggested and no work item here has, by account id.
    people: HashMap<String, String>,
    /// How many lines, when it is expanded.
    expanded: Option<usize>,
    /// Where the list goes, in the last frame.
    anchor: Option<Bounds<Pixels>>,
    resizes: FocusHandle,
    asking: Task<()>,
    checking: Task<()>,
    _subscriptions: [Subscription; 3],
}

impl EventEmitter<JqlEvent> for JqlEditor {}

impl Focusable for JqlEditor {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

/// How a part of a query looks. No two are the same without colour.
fn look(kind: PieceKind, roles: &Roles) -> HighlightStyle {
    let bold = Some(FontWeight::SEMIBOLD);
    let slanted = Some(FontStyle::Italic);
    let (color, weight, style) = match kind {
        PieceKind::Field => (roles.text, bold, None),
        PieceKind::Keyword => (roles.note, bold, slanted),
        PieceKind::Function => (roles.info, None, slanted),
        PieceKind::Value | PieceKind::Text => (roles.success, None, None),
        PieceKind::Operator | PieceKind::Bracket => (roles.text_muted, None, None),
        PieceKind::Wrong => (roles.text, None, None),
    };
    // No background: the kit doesn't draw one in a text with a person in it.
    let is_value = matches!(kind, PieceKind::Value | PieceKind::Text);
    let line = is_value.then(|| UnderlineStyle {
        thickness: px(1.),
        color: Some(roles.line_input),
        wavy: false,
    });
    HighlightStyle {
        color: Some(color),
        font_weight: weight,
        font_style: style,
        underline: line,
        ..HighlightStyle::default()
    }
}

/// Without quotes and in lower case, to compare what is typed with a suggestion.
fn plain(word: &str) -> String {
    word.trim_matches(['"', '\'']).to_lowercase()
}

/// Jira writes a person as "Name - address", and leaves the address out when it is private.
fn with_address(text: &str) -> (&str, Option<&str>) {
    match text.rsplit_once(" - ") {
        Some((name, address)) if address.contains('@') => (name, Some(address)),
        _ => (text, None),
    }
}

/// Opens Jira's page about JQL.
pub fn help(id: &'static str) -> Button {
    web_link(id, "JQL help", HELP).flex_shrink_0()
}

impl JqlEditor {
    pub fn new(
        text: &str,
        knows: impl Knows + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> JqlEditor {
        let text = SharedString::from(text.to_string());
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, GROWS_TO)
                .placeholder("JQL, such as priority = High")
                .default_value(text.clone())
        });
        let following = cx.observe_in(&input, window, |this, _, window, cx| {
            this.follow(window, cx);
        });
        let events = cx.subscribe_in(&input, window, |this, _, event, window, cx| {
            let is_left = matches!(event, InputEvent::Blur);
            if is_left || matches!(event, InputEvent::Focus) {
                this.close_list(window, cx);
                this.judge(window, cx);
            }
            if is_left {
                this.check(Some(JqlEvent::Left), window, cx);
            }
        });
        // The looks have the colours of the theme in them.
        let theme = cx.observe_global_in::<Theme>(window, |this, window, cx| {
            this.judge(window, cx);
        });
        // The screen around it is still making it.
        cx.defer_in(window, |this, window, cx| this.judge(window, cx));
        JqlEditor {
            name: "JQL".into(),
            knows: Box::new(knows),
            input,
            accepted: text.clone(),
            text,
            caret: 0,
            tried: false,
            mistake: None,
            refused: None,
            list: None,
            is_done: false,
            people: HashMap::new(),
            expanded: None,
            anchor: None,
            resizes: cx.focus_handle().tab_stop(true),
            asking: Task::ready(()),
            checking: Task::ready(()),
            _subscriptions: [following, events, theme],
        }
    }

    pub fn text(&self) -> String {
        self.text.to_string()
    }

    /// What is wrong with it, unless someone is still typing there.
    pub fn wrong(&self) -> Option<&str> {
        let mistake = self.mistake.as_ref().map(|it| it.message);
        mistake.or(self.refused.as_deref())
    }

    /// What a screen reader calls it.
    pub fn set_name(&mut self, name: String, cx: &mut Context<Self>) {
        if self.name != name {
            self.name = name.into();
            cx.notify();
        }
    }

    /// The input says only that something about it changed.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.input.read(cx);
        let (text, caret) = (input.value(), input.cursor());
        if text != self.text {
            time_until_drawn("JQL", window);
            (self.text, self.caret) = (text, caret);
            self.tried = false;
            self.refused = None;
            self.judge(window, cx);
            let is_done = mem::take(&mut self.is_done);
            self.list = None;
            self.asking = Task::ready(());
            // An input method shows a list of its own.
            let is_composing = self.input.read(cx).is_composing();
            if !is_done && !is_composing && !self.text.trim().is_empty() {
                self.suggest(false, window, cx);
            }
            self.check(None, window, cx);
            cx.emit(JqlEvent::Changed);
            cx.notify();
        } else if caret != self.caret {
            self.caret = caret;
            self.close_list(window, cx);
            self.judge(window, cx);
        }
    }

    /// Finds the mistake, and gives every part its look.
    fn judge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was = self.wrong().map(String::from);
        let parts = pieces(&self.text);
        let is_typing = !self.tried && self.input.focus_handle(cx).is_focused(window);
        let caret = self.caret;
        self.mistake = parse(&self.text).err().and_then(|error| {
            // At the end there is nothing to draw a line under.
            let part = parts.iter().find(|part| part.range.end > error.at);
            let part = part.or(parts.last())?;
            let end = match error.at >= part.range.end {
                true => self.text.len(),
                false => part.range.end,
            };
            let is_here = is_typing && (part.range.start..=end).contains(&caret);
            (!is_here).then_some(Mistake {
                range: part.range.clone(),
                message: error.message,
            })
        });
        let roles = cx.roles();
        let line = UnderlineStyle {
            thickness: px(1.),
            color: Some(roles.danger),
            wavy: true,
        };
        let wrong = self.mistake.as_ref().map(|it| it.range.clone());
        let wrong = wrong.or_else(|| {
            // Jira starts with what it refuses, between quotes.
            let refused = self.refused.as_ref()?;
            refused.split('\'').skip(1).step_by(2).find_map(|word| {
                let is_it = |part: &&Piece| plain(&self.text[part.range.clone()]) == plain(word);
                let mut same = parts.iter().filter(is_it);
                let first = same.next()?;
                same.next().is_none().then(|| first.range.clone())
            })
        });
        let looks = parts.into_iter().map(|part| {
            let mut style = look(part.kind, roles);
            if Some(&part.range) == wrong.as_ref() {
                style.underline = Some(line);
            }
            TextDecoration::new(part.range, style)
        });
        let looks = looks.collect();
        let mut content = InputContent::new(self.text.clone());
        for person in self.knows.people(&self.text, cx) {
            let known = self.people.get(&person.id);
            let Some(name) = person.name.as_ref().or(known) else {
                continue;
            };
            let part = self.text[person.range.clone()].to_string();
            let token = InlineToken::new(person.id, part).with_label(name.clone());
            // A name that can't be shown stays an id.
            if let Ok(more) = content.clone().with_token(person.range, token) {
                content = more;
            }
        }
        self.input.update(cx, |input, cx| {
            input.set_decorations(looks, cx);
            // Not while the caret is in one, such as halfway typing an id.
            let _ = input.set_tokens(content, cx);
        });
        if self.wrong() != was.as_deref() {
            cx.emit(JqlEvent::Changed);
        }
        cx.notify();
    }

    /// Opens the list at the caret. `asked`: someone pressed the key for it.
    fn suggest(&mut self, asked: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Someone can have left before the last key was worked out.
        if !self.input.focus_handle(cx).is_focused(window) {
            return;
        }
        let Some(found) = self.knows.suggest(&self.text, self.caret, cx) else {
            return;
        };
        let typed = plain(&self.text[found.replaces.start..self.caret]);
        let is_whole = found.now.iter().any(|it| plain(&it.insert) == typed);
        let completes = asked || !typed.is_empty() && !is_whole;
        // The word that is there already helps nobody.
        let is_new = |it: &Suggestion| asked || plain(&it.insert) != typed;
        self.list = found.now.iter().any(is_new).then(|| Suggestions {
            replaces: found.replaces.clone(),
            chosen: completes.then_some(0),
            is_theirs: asked,
            all: found.now,
            scroll: ScrollHandle::new(),
        });
        cx.notify();
        let (Some(ask), Some(questions)) = (found.ask, self.knows.questions(cx)) else {
            return;
        };
        let replaces = found.replaces;
        self.asking = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(ASK_AFTER).await;
            let (field, typed, predicate) = ask;
            let answer = cx.background_spawn(async move {
                questions.suggestions(&field, &typed, predicate.as_deref())
            });
            // Offline there are the ones from here.
            let Ok(more) = answer.await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                // Someone can have left while Jira answered.
                if this.input.focus_handle(cx).is_focused(window) {
                    this.add(more, replaces, completes, asked, cx);
                }
            });
        });
    }

    /// Puts Jira's suggestions under those from here. The chosen one stays where it is.
    fn add(
        &mut self,
        more: Vec<Suggestion>,
        replaces: Range<usize>,
        completes: bool,
        asked: bool,
        cx: &mut Context<Self>,
    ) {
        let typed = plain(&self.text[replaces.start..self.caret]);
        // Only Jira knew that the word is whole. Then Enter doesn't make it another one.
        let is_whole = more.iter().any(|it| plain(&it.insert) == typed);
        if let Some(list) = &mut self.list
            && is_whole
            && !list.is_theirs
        {
            list.chosen = None;
            cx.notify();
        }
        let old = self.list.as_ref().map_or(&[][..], |list| &list.all);
        let is_new = |it: &Suggestion| {
            let insert = plain(&it.insert);
            insert != typed && old.iter().all(|old| plain(&old.insert) != insert)
        };
        let more: Vec<_> = more.into_iter().filter(is_new).collect();
        if more.is_empty() {
            return;
        }
        let list = self.list.get_or_insert_with(|| Suggestions {
            replaces,
            all: Vec::new(),
            chosen: (asked || completes && !is_whole).then_some(0),
            is_theirs: asked,
            scroll: ScrollHandle::new(),
        });
        list.all.extend(more);
        cx.notify();
    }

    fn close_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.asking = Task::ready(());
        if self.list.take().is_some() {
            // It waited for the list.
            self.check(None, window, cx);
            cx.notify();
        }
    }

    /// Asks Jira about a query that Jirst can't answer, when nothing is typed for a while. With
    /// something to say after it, right away.
    fn check(&mut self, then: Option<JqlEvent>, window: &mut Window, cx: &mut Context<Self>) {
        self.checking = Task::ready(());
        let query = parse(&self.text).ok();
        let is_known = self.refused.is_some()
            || self.text == self.accepted
            || self.text.trim().is_empty()
            || query.is_none_or(|query| self.knows.can_answer(&query, cx));
        let questions = self.knows.questions(cx).filter(|_| !is_known);
        let Some(questions) = questions else {
            if let Some(event) = then {
                cx.emit(event);
            }
            return;
        };
        let jql = self.text.clone();
        self.checking = cx.spawn_in(window, async move |this, cx| {
            if then.is_none() {
                cx.background_executor().timer(CHECK_AFTER).await;
                // Someone is still choosing. Closing the list starts this again.
                let is_choosing = this.read_with(cx, |this, _| this.list.is_some());
                if is_choosing.unwrap_or(true) {
                    return;
                }
            }
            let asked = jql.to_string();
            let answer = cx.background_spawn(async move { questions.check(&asked) });
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match answer {
                    Ok(reasons) if reasons.is_empty() => this.accepted = jql,
                    Ok(reasons) => {
                        this.refused = Some(reasons.join(" ").into());
                        this.judge(window, cx);
                        cx.emit(JqlEvent::Changed);
                        cx.notify();
                    }
                    // Offline nobody knows.
                    Err(_) => {}
                }
                let event = then.filter(|it| *it != JqlEvent::Run || this.wrong().is_none());
                if let Some(event) = event {
                    cx.emit(event);
                }
            });
        });
    }

    fn take(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(list) = self.list.take() else { return };
        self.asking = Task::ready(());
        let Some(it) = list.all.into_iter().nth(at) else {
            return;
        };
        let mut insert = it.insert.clone();
        let mut back = 0;
        match it.kind {
            SuggestionKind::Value => {
                let id = insert.trim_matches('"').to_string();
                self.people.insert(id, with_address(&it.text).0.to_string());
                self.is_done = true;
            }
            SuggestionKind::Function => {
                // Between the first quotes, where what it needs goes.
                back = insert
                    .find("\"\"")
                    .map_or(0, |quotes| insert.len() - quotes - 1);
                self.is_done = true;
            }
            SuggestionKind::Field | SuggestionKind::Operator | SuggestionKind::Keyword => {
                let after = &self.text[list.replaces.end..];
                if it.kind == SuggestionKind::Operator
                    && insert.ends_with("in")
                    && !after.trim_start().starts_with('(')
                {
                    insert += " (";
                } else if !after.starts_with(char::is_whitespace) {
                    insert.push(' ');
                }
            }
        }
        let is_same = self.text[list.replaces.clone()] == insert;
        self.input.update(cx, |input, cx| {
            input.set_selected_range(list.replaces, cx);
            input.replace(insert, window, cx);
            let caret = input.cursor() - back;
            input.set_selected_range(caret..caret, cx);
        });
        // Then nothing changes that would use it.
        self.is_done &= !is_same;
        self.check(None, window, cx);
        cx.notify();
    }

    /// Has it judged, and says [`JqlEvent::Run`] when nothing is wrong with it.
    pub fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_list(window, cx);
        self.tried = true;
        self.judge(window, cx);
        if self.wrong().is_none() {
            self.check(Some(JqlEvent::Run), window, cx);
        }
    }

    fn enter(&mut self, enter: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        // Then it belongs to the input method. With Shift it's a new line.
        if self.input.read(cx).is_composing() || enter.shift && !enter.secondary {
            return;
        }
        cx.stop_propagation();
        match self.list.as_ref().and_then(|list| list.chosen) {
            Some(chosen) if !enter.secondary => self.take(chosen, window, cx),
            _ => self.run(window, cx),
        }
    }

    fn tab(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        match self.list.as_ref().and_then(|list| list.chosen) {
            Some(chosen) if !back => self.take(chosen, window, cx),
            _ if back => window.focus_prev(cx),
            _ => window.focus_next(cx),
        }
    }

    /// Up or down in the list. Without one the caret moves.
    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(list) = &mut self.list else { return };
        cx.stop_propagation();
        let count = list.all.len();
        let next = match (list.chosen, down) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(at), true) => (at + 1) % count,
            (Some(at), false) => (at + count - 1) % count,
        };
        list.chosen = Some(next);
        list.is_theirs = true;
        list.scroll.scroll_to_item(next);
        cx.notify();
    }

    fn set_expanded(&mut self, lines: Option<usize>, cx: &mut Context<Self>) {
        self.expanded = lines.map(|lines| lines.clamp(FEWEST, MOST));
        let (least, most) = self.expanded.map_or((1, GROWS_TO), |lines| (lines, lines));
        self.input
            .update(cx, |input, cx| input.set_auto_grow(least, most, cx));
        cx.notify();
    }

    /// The numbers of the lines, and where the list goes. Both follow the text of this frame.
    fn after_text(
        this: &WeakEntity<Self>,
        area: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(this) = this.upgrade() else { return };
        let editor = this.read(cx);
        let input = editor.input.read(cx);
        if editor.expanded.is_some() {
            let text_style = window.text_style();
            let size = px(12.);
            let height = input.line_height().unwrap_or(px(20.));
            let lines = (0..input.display_map().buffer_line_count())
                .filter_map(|line| Some((line + 1, input.row_bounds(line)?.top())));
            let lines: Vec<_> = lines.collect();
            let color = cx.roles().text_muted;
            window.with_content_mask(Some(gpui_kit::ContentMask { bounds: area }), |window| {
                for (number, top) in lines {
                    let number = SharedString::from(number.to_string());
                    let run = TextRun {
                        len: number.len(),
                        font: text_style.font(),
                        color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let number = window.text_system().shape_line(number, size, &[run], None);
                    let left = area.left() + NUMBERS - number.width();
                    let _ =
                        number.paint(point(left, top), height, TextAlign::Left, None, window, cx);
                }
            });
        }
        let editor = this.read(cx);
        let anchor = editor.list.as_ref().and_then(|list| {
            let start = list.replaces.start;
            editor.input.read(cx).range_to_bounds(&(start..start))
        });
        if anchor.is_some() && anchor != editor.anchor {
            window.on_next_frame(move |_, cx| {
                this.update(cx, |this, cx| {
                    this.anchor = anchor;
                    cx.notify();
                });
            });
        }
    }

    fn draw_list(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let list = self.list.as_ref()?;
        let mut anchor = self.anchor?;
        // Under the word, but not against the edge of the window.
        let most = window.viewport_size().width - LIST - px(8.);
        anchor.origin.x = (anchor.origin.x - px(12.)).min(most);
        let roles = cx.roles();
        let rows = list.all.iter().enumerate().map(|(index, it)| {
            let is_chosen = list.chosen == Some(index);
            let (text, address) = with_address(&it.text);
            let address = address.map(|it| {
                let address = name("address", it.to_string());
                div().text_xs().text_color(roles.text_muted).child(address)
            });
            v_flex()
                .id(("jql-suggestion", index))
                .role(Role::ListBoxOption)
                .aria_label(it.text.clone())
                .aria_selected(is_chosen)
                .when(is_chosen, |row| {
                    let bar = enter_bar(cx).left(px(2.));
                    row.bg(roles.selected).aria_active_descendant().child(bar)
                })
                .relative()
                .min_h_7()
                .justify_center()
                .when(address.is_some(), |row| row.py_1())
                .px_2()
                .flex_shrink_0()
                .rounded(cx.theme().radius_tokens().sm)
                .cursor_pointer()
                // A list that opens under a mouse that lies still doesn't change.
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if let Some(list) = &mut this.list
                        && list.chosen != Some(index)
                    {
                        list.chosen = Some(index);
                        list.is_theirs = true;
                        cx.notify();
                    }
                }))
                .child(name("suggested", text.to_string()))
                .children(address)
                .on_click(cx.listener(move |this, _, window, cx| this.take(index, window, cx)))
                .test_support()
        });
        let rows: Vec<_> = rows.collect();
        let rows = v_flex()
            .id("jql-suggestions")
            .role(Role::ListBox)
            .aria_label("Suggestions")
            .occlude()
            .popover_style(cx)
            .w(LIST)
            // Half a row at the bottom shows that there are more.
            .max_h(px(278.))
            .p_1()
            .text_sm()
            .overflow_y_scroll()
            .track_scroll(&list.scroll)
            // The focus stays in the text.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .children(rows)
            .test_support();
        let rows = anchored()
            .attach(anchor, gpui_kit::Anchor::BottomLeft)
            .offset(point(px(0.), px(4.)))
            .child(rows);
        // Also above the popover or dialog that the editor is in.
        Some(deferred(rows).with_priority(layer_priority(POPUP_PRIORITY) + 1))
    }

    /// The bar under an expanded editor, with the grip that makes it higher.
    fn draw_foot(&self, lines: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let roles = cx.roles();
        let help_link = help("jql-help-foot").xsmall();
        let height = self.input.read(cx).line_height().unwrap_or(px(20.));
        let this = cx.weak_entity();
        let dragged = Grip {
            editor: cx.entity_id(),
            lines,
            from: Cell::default(),
        };
        let color = roles.line_input;
        let mark = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let line = size(px(24.), px(2.));
                let at = bounds.center() - point(line.width / 2., line.height / 2.);
                window.paint_quad(fill(Bounds::new(at, line), color));
            },
        );
        let grip = div()
            .id("jql-height")
            .role(Role::Splitter)
            .aria_label("Height of the editor")
            .aria_numeric_value(lines as f64)
            .track_focus(&self.resizes)
            .flex_1()
            .h_5()
            .cursor_row_resize()
            .rounded(cx.theme().radius)
            .focus_visible(|grip| grip.border_2().border_color(roles.accent_text))
            .child(mark.size_full())
            .on_key_down(
                cx.listener(move |this, event: &gpui_kit::KeyDownEvent, _, cx| {
                    let lines = match event.keystroke.key.as_str() {
                        "up" => lines.saturating_sub(1),
                        "down" => lines + 1,
                        _ => return,
                    };
                    cx.stop_propagation();
                    this.set_expanded(Some(lines), cx);
                }),
            )
            .on_drag(dragged, |grip, _, window, cx| {
                grip.from.set(window.mouse_position().y);
                cx.new(|_| Empty)
            })
            .on_drag_move(move |event: &gpui_kit::DragMoveEvent<Grip>, _, cx| {
                // Every editor hears about every grip.
                let grip = event.drag(cx);
                if grip.editor != this.entity_id() {
                    return;
                }
                let moved = event.event.position.y - grip.from.get();
                let lines = grip.lines as i32 + (moved / height).round() as i32;
                let _ = this.update(cx, |this, cx| {
                    this.set_expanded(Some(lines.max(0) as usize), cx);
                });
            })
            .test_support();
        let help = div().absolute().left_2().occlude();
        h_flex()
            .relative()
            .text_xs()
            .child(grip)
            .child(help.child(help_link))
    }
}

impl Render for JqlEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = cx.roles();
        let is_wrong = self.wrong().is_some();
        let edge = if is_wrong {
            roles.danger
        } else {
            roles.line_input
        };
        let ring = if is_wrong { roles.danger } else { roles.focus };
        let is_focused = self.input.focus_handle(cx).is_focused(window);
        let is_expanded = self.expanded.is_some();
        let (icon, label) = match is_expanded {
            true => (IconName::Minimize2, "Collapse the editor"),
            false => (IconName::Maximize2, "Expand the editor"),
        };
        let expand = Button::new("expand-jql")
            .ghost()
            .xsmall()
            .icon(icon)
            .tooltip(label)
            .accessibility_label(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                // It would lie over the grip.
                this.close_list(window, cx);
                this.set_expanded((!is_expanded).then_some(EXPANDED), cx);
                this.input.focus_handle(cx).focus(window, cx);
            }));
        // The focus is in the text, so only its name can tell which suggestion is chosen.
        let chosen = self.list.as_ref().and_then(|list| {
            let at = list.chosen?;
            let (text, count) = (&list.all[at].text, list.all.len());
            Some(format!("{}. {text}, {} of {count}", self.name, at + 1).into())
        });
        let text = Textarea::new(&self.input)
            .appearance(false)
            .aria_label(chosen.unwrap_or(self.name.clone()))
            // The kit gives it 8 above and below. With 5 it is as high as an input.
            .my(px(-3.))
            .text_sm();
        let this = cx.weak_entity();
        let after = canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| JqlEditor::after_text(&this, bounds, window, cx),
        );
        let text = h_flex()
            .relative()
            .items_start()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .when(is_expanded, |text| text.pl(NUMBERS))
                    .child(text),
            )
            .child(div().flex_shrink_0().p(px(5.)).pl_0().child(expand))
            // Drawn after the text, whose place it asks.
            .child(after.absolute().inset_0());
        let foot = self.expanded.map(|lines| self.draw_foot(lines, cx));
        v_flex()
            .id("jql-editor")
            .key_context(CONTEXT)
            .relative()
            .w_full()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(edge)
            .bg(input_background(cx))
            .text_color(roles.text)
            .capture_action(cx.listener(Self::enter))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                this.tab(false, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &OutdentInline, window, cx| {
                this.tab(true, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.step(false, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.step(true, cx)))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                if this.list.is_some() {
                    cx.stop_propagation();
                    this.close_list(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ShowSuggestions, window, cx| {
                this.suggest(true, window, cx);
            }))
            .child(text)
            .children(foot)
            .children(self.draw_list(window, cx))
            .when(is_focused, |editor| editor.child(focus_ring(ring, cx)))
            .test_support()
    }
}
