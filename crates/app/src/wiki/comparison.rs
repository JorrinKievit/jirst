//! Two texts of a page as one: what was added and removed stands in it, and what stayed the same is
//! folded. Used for two versions, for a draft with what is published, and for what someone else
//! changed.

use std::{cell::Cell, collections::HashSet, rc::Rc, sync::Arc};

use chrono::{DateTime, Utc};
use gpui_kit::{
    AnyElement, App, Context, Div, FocusHandle, Focusable, Hsla, IntoElement, KeyDownEvent,
    ListAlignment, ListOffset, ListState, Pixels, Render, Role, SharedString, Task, Window,
    actions,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Disableable, ElementExt, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        live_region::LiveRegion,
        scroll::ScrollableElement,
        spinner::Spinner,
        tooltip::Tooltip,
        v_flex,
    },
    div, list,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{self, Block},
    site::SiteUrl,
    wiki::{
        Text,
        calls::versions::Published,
        compare::{self, Change},
        links::make_whole,
    },
};
use serde_json::{Value, json};
use url::Url;

use super::{keys::Keys, side::Side};
use crate::{
    editor::place::Bring,
    panel::{
        rich_text::{Around, RichText, layouts},
        time_text,
    },
    shell::Shell,
    shortcuts::{self, Group, Place, Shortcut},
    theme::{ActiveRoles, inner_ring},
    ui,
};

/// With this much, the two texts can stand next to each other.
const ROOM_FOR_TWO: Pixels = px(760.);
/// Fewer unchanged parts than this in a row all show.
const FEW: usize = 4;
/// Drawn beyond what is in view.
const AROUND: Pixels = px(600.);
/// What shows of the text above a change that someone goes to.
const ABOVE: Pixels = px(56.);
/// With less, who made a change stands below it.
const ROOM_FOR_WHO: Pixels = px(560.);
/// Both texts next to each other, at most.
const BESIDE: Pixels = px(1400.);
/// Of the signs in front of a part.
const GUTTER: Pixels = px(28.);

actions!(wiki_comparison, [NextChange, PreviousChange]);

pub const KEYS: Keys = Keys {
    group: Group {
        name: "Compare versions",
        shortcuts: &[
            Shortcut {
                name: "Next change",
                side: Some(Side::Confluence),
                place: Place::Main,
                keys: &["n"],
                action: || Box::new(NextChange),
            },
            Shortcut {
                name: "Previous change",
                side: Some(Side::Confluence),
                place: Place::Main,
                keys: &["p"],
                action: || Box::new(PreviousChange),
            },
        ],
    },
    act: |root, cx| {
        root.on_action(cx.listener(|shell, _: &NextChange, window, cx| {
            shell.step_in_comparison(true, window, cx);
        }))
        .on_action(cx.listener(|shell, _: &PreviousChange, window, cx| {
            shell.step_in_comparison(false, window, cx);
        }))
    },
};

impl Shell {
    fn step_in_comparison(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.read_page(window, cx);
        match page.and_then(|it| it.read(cx).comparison(cx)) {
            Some(it) => it.update(cx, |it, cx| it.step(on, window, cx)),
            None => cx.propagate(),
        }
    }
}

/// One of the two texts, and what it is called on the screen.
#[derive(Clone)]
pub struct Named {
    pub name: SharedString,
    pub text: Arc<Text>,
}

/// Who published what between the two texts, for on a change.
#[derive(Clone, Default)]
pub struct Recent {
    /// Oldest first, from the first after the older text up to the newer one.
    pub made: Vec<(Published, Arc<Text>)>,
    /// Something before the first of these isn't known, so nobody is named for what is in there.
    pub has_gap: bool,
    /// The newer text is what this person has here, on the last of these.
    pub is_draft: bool,
    pub names: Vec<(String, SharedString)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Same,
    Added,
    Removed,
    Changed,
}

impl What {
    fn word(self) -> &'static str {
        match self {
            What::Same => "Unchanged",
            What::Added => "Added",
            What::Removed => "Removed",
            What::Changed => "Changed",
        }
    }
}

/// A block of the two texts as it is worked out on another thread.
struct Part {
    what: What,
    both: Vec<Block>,
    old: Vec<Block>,
    new: Vec<Block>,
    spoken: String,
    settings: Vec<&'static str>,
}

impl Part {
    fn of(change: &Change, is_title: bool) -> Part {
        let what = match change {
            Change::Same(_) => What::Same,
            Change::Added(_) => What::Added,
            Change::Removed(_) => What::Removed,
            Change::Changed { .. } => What::Changed,
        };
        let read = |side| {
            let mut blocks = compare::marked(change, side);
            for title in blocks.iter_mut().filter(|_| is_title) {
                title["type"] = "heading".into();
                title["attrs"] = json!({"level": 1});
            }
            adf::read(&json!({"type": "doc", "version": 1, "content": blocks}))
        };
        let (old, new) = match what {
            What::Changed => (read(compare::Side::Old), read(compare::Side::New)),
            _ => (Vec::new(), Vec::new()),
        };
        Part {
            what,
            both: read(compare::Side::Both),
            old,
            new,
            spoken: compare::spoken(change),
            settings: compare::settings(change),
        }
    }
}

/// The same, ready to draw.
struct Shown {
    what: What,
    both: Rc<[Block]>,
    old: Rc<[Block]>,
    new: Rc<[Block]>,
    spoken: SharedString,
    also: Option<SharedString>,
    /// Who made this change, and when.
    who: Option<SharedString>,
}

impl From<Part> for Shown {
    fn from(it: Part) -> Shown {
        let also = it.settings.join(", ");
        let nothing: Rc<[Block]> = Rc::new([]);
        let both: Rc<[Block]> = it.both.into();
        let (old, new) = match it.what {
            What::Same => (both.clone(), both.clone()),
            What::Added => (nothing, both.clone()),
            What::Removed => (both.clone(), nothing),
            What::Changed => (it.old.into(), it.new.into()),
        };
        Shown {
            what: it.what,
            both,
            old,
            new,
            spoken: it.spoken.into(),
            also: (!also.is_empty()).then(|| format!("Changed: {also}").into()),
            who: None,
        }
    }
}

/// What a row of the list shows.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Row {
    /// The title is part 0.
    Part(usize),
    /// So many unchanged ones from there.
    Folded(usize, usize),
}

fn rows(all: &[Shown], open: &HashSet<usize>) -> Vec<Row> {
    let mut rows = Vec::new();
    // The title is always there.
    rows.extend(all.first().map(|_| Row::Part(0)));
    let mut at = 1;
    while at < all.len() {
        let count = all[at..].iter().take_while(|it| it.what == What::Same);
        let count = count.count();
        if count == 0 {
            rows.push(Row::Part(at));
            at += 1;
            continue;
        }
        // One stays beside each change, to see where it is.
        let before = usize::from(at > 1);
        let after = usize::from(at + count < all.len());
        let hidden = count.saturating_sub(before + after);
        if count < FEW || hidden < 2 || open.contains(&(at + before)) {
            rows.extend((at..at + count).map(Row::Part));
        } else {
            rows.extend((at..at + before).map(Row::Part));
            rows.push(Row::Folded(at + before, hidden));
            rows.extend((at + before + hidden..at + count).map(Row::Part));
        }
        at += count;
    }
    rows
}

/// What was compared. The changes stay for finding out who made them.
struct Worked {
    parts: Vec<Part>,
    changes: Vec<Change>,
    texts: [Arc<Text>; 2],
}

fn work(from: &Arc<Text>, to: &Arc<Text>, page: Option<&Url>, site: &SiteUrl) -> Worked {
    let whole = |text: &Text| {
        let mut doc = text.doc.clone();
        if let Some(page) = page {
            make_whole(&mut doc, page, site);
        }
        doc
    };
    let mut parts = vec![Part::of(
        &compare::compare_titles(&from.title, &to.title),
        true,
    )];
    let changes = compare::compare(&whole(from), &whole(to));
    parts.extend(changes.iter().map(|it| Part::of(it, false)));
    Worked {
        parts,
        changes,
        texts: [from.clone(), to.clone()],
    }
}

/// For each part who made it, or nothing when that isn't known.
fn who_made(changes: &[Change], from: &Text, to: &Text, recent: &Recent) -> Vec<Option<String>> {
    let docs: Vec<&Value> = std::iter::once(&from.doc)
        .chain(recent.made.iter().map(|it| &it.1.doc))
        .chain(recent.is_draft.then_some(&to.doc))
        .collect();
    let name = |at: usize| match recent.made.get(at - 1) {
        // The draft.
        None => Some("You".to_string()),
        // This has what happened before it too.
        Some(_) if at == 1 && recent.has_gap => None,
        Some((made, _)) => {
            let by = made.by.as_ref()?;
            let name = recent.names.iter().find(|it| it.0 == *by);
            let name = name.map_or("Someone", |it| &*it.1);
            Some(format!("{name}, {}", time_text(made.version.at)))
        }
    };
    let titles: Vec<&str> = std::iter::once(&*from.title)
        .chain(recent.made.iter().map(|it| &*it.1.title))
        .chain(recent.is_draft.then_some(&*to.title))
        .collect();
    let renamed = (1..titles.len()).filter(|at| titles[*at] != titles[at - 1]);
    let renamed: Vec<usize> = renamed.collect();
    let each = compare::who(&docs, changes);
    let all = std::iter::once(renamed).chain(each);
    all.map(|at| {
        let mut names: Vec<String> = Vec::new();
        for at in at {
            // One that isn't known makes the others half of the story.
            let name = name(at)?;
            if !names.contains(&name) {
                names.push(name);
            }
        }
        (!names.is_empty()).then(|| names.join("\n"))
    })
    .collect()
}

pub struct Comparison {
    pub names: [SharedString; 2],
    around: Rc<Around>,
    /// Empty while it is worked out.
    parts: Vec<Shown>,
    rows: Vec<Row>,
    /// The folded ones that someone opened, by their first part.
    open: HashSet<usize>,
    list: ListState,
    focus: FocusHandle,
    /// The change that someone is at, as a part.
    at: Option<usize>,
    /// On its way into view, and whether it was drawn since.
    bring: Option<(Bring, bool)>,
    /// Next to each other, when there is room.
    pub is_beside: bool,
    width: Rc<Cell<Pixels>>,
    worked: Option<Arc<Worked>>,
    recent: Option<Recent>,
    _working: Option<Task<()>>,
    _finding: Option<Task<()>>,
}

impl Comparison {
    /// `page` is the address of the page, for the links to its own headings.
    pub fn new(
        [from, to]: [Named; 2],
        around: Rc<Around>,
        (page, site): (Option<Url>, SiteUrl),
        cx: &mut Context<Self>,
    ) -> Comparison {
        let names = [from.name, to.name];
        let (from, to) = (from.text, to.text);
        let working =
            cx.background_spawn(async move { Arc::new(work(&from, &to, page.as_ref(), &site)) });
        let working = cx.spawn(async move |this, cx| {
            let worked = working.await;
            let _ = this.update(cx, |this: &mut Comparison, cx| this.take(worked, cx));
        });
        Comparison {
            names,
            around,
            parts: Vec::new(),
            rows: Vec::new(),
            open: HashSet::new(),
            list: ListState::new(0, ListAlignment::Top, AROUND),
            focus: cx.focus_handle().tab_stop(true),
            at: None,
            bring: None,
            is_beside: false,
            width: Rc::default(),
            worked: None,
            recent: None,
            _working: Some(working),
            _finding: None,
        }
    }

    fn take(&mut self, worked: Arc<Worked>, cx: &mut Context<Self>) {
        // Nobody else has it yet.
        let (parts, worked) = match Arc::try_unwrap(worked) {
            Ok(mut it) => (std::mem::take(&mut it.parts), Arc::new(it)),
            Err(it) => (Vec::new(), it),
        };
        self.parts = parts.into_iter().map(Shown::from).collect();
        self.worked = Some(worked);
        self.rows = rows(&self.parts, &self.open);
        self.list.reset(self.rows.len());
        self.find_who(cx);
        cx.notify();
    }

    /// Numbers moved, so the versions have other names.
    pub fn rename(&mut self, names: [SharedString; 2], cx: &mut Context<Self>) {
        if self.names != names {
            self.names = names;
            cx.notify();
        }
    }

    pub fn take_recent(&mut self, recent: Recent, cx: &mut Context<Self>) {
        self.recent = Some(recent);
        self.find_who(cx);
    }

    fn find_who(&mut self, cx: &mut Context<Self>) {
        let (Some(worked), Some(recent)) = (self.worked.clone(), self.recent.clone()) else {
            return;
        };
        let finding = cx.background_spawn(async move {
            let [from, to] = &worked.texts;
            who_made(&worked.changes, from, to, &recent)
        });
        self._finding = Some(cx.spawn(async move |this, cx| {
            let who = finding.await;
            let _ = this.update(cx, |this: &mut Comparison, cx| {
                for (part, who) in this.parts.iter_mut().zip(who) {
                    part.who = who.map(SharedString::from);
                }
                cx.notify();
            });
        }));
    }

    fn changes(&self) -> impl Iterator<Item = usize> + '_ {
        let all = self.parts.iter().enumerate();
        all.filter(|it| it.1.what != What::Same).map(|it| it.0)
    }

    /// To the next or previous change. At the last one it stays there.
    pub fn step(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let next = match (on, self.at) {
            (true, None) => self.changes().next(),
            (true, Some(at)) => self.changes().find(|it| *it > at),
            (false, None) => None,
            (false, Some(at)) => self.changes().take_while(|it| *it < at).last(),
        };
        self.focus.focus(window, cx);
        // At the end it comes back into view.
        let Some(next) = next.or(self.at) else {
            return;
        };
        self.at = Some(next);
        if let Some(row) = self.rows.iter().position(|it| *it == Row::Part(next)) {
            // A bit of what stands above it says where this is.
            let top = self.list.viewport_bounds().top() + ABOVE;
            self.bring = Some((Bring::new(&self.list, row, top), false));
        }
        cx.notify();
    }

    /// How high the rows above it are is only known once they are drawn, so the first frame has the
    /// change at the top.
    fn come_closer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((bring, is_drawn)) = self.bring.take() else {
            return;
        };
        let next = match is_drawn {
            true => bring.next(&self.list),
            false => Some(bring),
        };
        if let Some(next) = next {
            self.bring = Some((next, true));
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
    }

    fn unfold(&mut self, first: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.open.insert(first);
        let Some(row) = self
            .rows
            .iter()
            .position(|it| matches!(it, Row::Folded(at, _) if *at == first))
        else {
            return;
        };
        let Row::Folded(_, count) = self.rows[row] else {
            return;
        };
        self.rows = rows(&self.parts, &self.open);
        self.list.splice(row..row + 1, count);
        // The button is gone.
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn press(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() || !self.focus.is_focused(window) {
            return;
        }
        self.bring = None;
        let page = self.list.viewport_bounds().size.height * 0.9;
        match event.keystroke.key.as_str() {
            "down" => self.list.scroll_by(px(40.)),
            "up" => self.list.scroll_by(px(-40.)),
            "pagedown" => self.list.scroll_by(page),
            "pageup" => self.list.scroll_by(-page),
            "home" => self.list.scroll_to(ListOffset::default()),
            "end" => self.list.scroll_to_end(),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn has_room(&self) -> bool {
        self.width.get() >= ROOM_FOR_TWO
    }

    fn text(&self, id: (&'static str, usize), blocks: &Rc<[Block]>) -> AnyElement {
        let text = RichText::new(id, blocks.clone(), self.around.clone()).still();
        text.into_any_element()
    }

    fn row(&mut self, row: usize, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let is_beside = self.is_beside && self.has_room();
        let centred = |inside: AnyElement| {
            let width = if is_beside {
                BESIDE
            } else {
                layouts::TEXT + GUTTER
            };
            let inside = div().w_full().max_w(width).child(inside);
            div().w_full().px_4().flex().justify_center().child(inside)
        };
        let at = match self.rows.get(row) {
            None => return div().into_any_element(),
            Some(Row::Part(at)) => *at,
            Some(Row::Folded(first, count)) => {
                let first = *first;
                let button = Button::new(("unfold", first))
                    .ghost()
                    .small()
                    .icon(IconName::ChevronsUpDown)
                    .label(format!("Show {count} unchanged parts"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.unfold(first, window, cx);
                    }));
                let line = || div().flex_1().h(px(1.)).bg(roles.line);
                let inside = h_flex().w_full().py_2().gap_2().child(line()).child(button);
                return centred(inside.child(line()).into_any_element()).into_any_element();
            }
        };
        let part = &self.parts[at];
        let is_here = self.at == Some(at);
        let (icon, colour, tint) = look(part.what, cx);
        // Words that came and went have their own colour in a block that stays.
        let whole = matches!(part.what, What::Added | What::Removed);
        let boxed = |inside: Option<AnyElement>, tinted: bool| {
            div()
                .flex_1()
                .min_w_0()
                .px_2()
                .py_1()
                .rounded(cx.theme().radius)
                .when(tinted && whole, |it| it.bg(tint))
                .children(inside)
        };
        let texts = match is_beside {
            true => {
                let has = |it: &Rc<[Block]>| !it.is_empty();
                let old = has(&part.old).then(|| self.text(("old-part", at), &part.old));
                let new = has(&part.new).then(|| self.text(("new-part", at), &part.new));
                h_flex()
                    .w_full()
                    .items_start()
                    .gap_4()
                    .child(boxed(old, has(&part.old)))
                    .child(boxed(new, has(&part.new)))
            }
            false => h_flex()
                .w_full()
                .child(boxed(Some(self.text(("part", at), &part.both)), true)),
        };
        let sign = icon.map(|it| Icon::new(it).size_4().text_color(colour));
        let mut said = part.what.word().to_string();
        if !part.spoken.is_empty() {
            said = part.spoken.to_string();
        }
        if let Some(who) = &part.who {
            said = format!("{said}. By {}", who.replace('\n', " and "));
        }
        // Above the texts there is no room for it then.
        let is_low = is_here && self.width.get() < ROOM_FOR_WHO;
        let by = part.who.as_ref().filter(|_| is_low).map(|who| {
            let by = div().px_2().text_xs().text_color(roles.text_muted);
            by.child(format!("By {}", who.replace('\n', ", ")))
        });
        let hint = part.who.clone().filter(|_| part.what != What::Same);
        let also = part.also.clone().map(|also| {
            let also = div()
                .px_2()
                .text_xs()
                .text_color(roles.text_muted)
                .child(also);
            also.into_any_element()
        });
        let inside = h_flex()
            .id(("change", at))
            .when(part.what != What::Same, |it| {
                it.role(Role::Group).aria_label(said)
            })
            .test_support()
            .w_full()
            .items_start()
            .my_1()
            .border_l_2()
            .border_color(match is_here {
                true => roles.accent_text,
                false => roles.page,
            })
            .child(div().w(GUTTER).pt_2().pl_1().flex_none().children(sign))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(texts)
                    .children(also)
                    .children(by),
            )
            .when_some(hint, |it, hint| {
                it.tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
            });
        centred(inside.into_any_element()).into_any_element()
    }

    /// Which text is on which side.
    fn sides(&self, cx: &App) -> Option<AnyElement> {
        if !self.is_beside || !self.has_room() || self.rows.is_empty() {
            return None;
        }
        // As wide as the rows, so that each stands above its text.
        let [from, to] = self.names.clone().map(|it| {
            let mut words = it.to_string();
            // Such as "version 3".
            if let Some(first) = words.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            div().flex_1().min_w_0().px_2().child(words)
        });
        let inside = h_flex()
            .w_full()
            .max_w(BESIDE)
            .pl(GUTTER + px(2.))
            .gap_4()
            .child(from)
            .child(to);
        let line = div().flex().flex_none().justify_center().px_4().py_1();
        let line = line.text_xs().text_color(cx.roles().text_muted);
        Some(line.child(inside).into_any_element())
    }

    /// Above the texts: which they are, and the way from change to change.
    fn top(&self, cx: &mut Context<Self>) -> AnyElement {
        let roles = cx.roles();
        let count = self.changes().count();
        let at = self
            .at
            .and_then(|at| self.changes().position(|it| it == at));
        let words: SharedString = match (at, count) {
            (_, 0) => "No changes".into(),
            (None, 1) => "1 change".into(),
            (None, _) => format!("{count} changes").into(),
            (Some(at), _) => format!("{} of {count}", at + 1).into(),
        };
        let here = self.at.map(|it| &self.parts[it]);
        let who = here.and_then(|it| it.who.clone());
        let heard = here.map(|it| {
            let who = who.as_ref().map(|it| format!(". By {it}"));
            format!("{words}. {}{}", it.spoken, who.unwrap_or_default())
        });
        let step = |id: &'static str, name: &'static str, icon: IconName, on: bool| {
            let is_end = match (on, at) {
                (true, None) => count == 0,
                (true, Some(at)) => at + 1 >= count,
                (false, at) => at.is_none_or(|at| at == 0),
            };
            let action: Box<dyn gpui_kit::Action> = match on {
                true => Box::new(NextChange),
                false => Box::new(PreviousChange),
            };
            Button::new(id)
                .ghost()
                .small()
                .icon(icon)
                .disabled(is_end)
                .accessibility_label(name)
                .tooltip_with_action(name, &*action, None)
                .on_click(cx.listener(move |this, _, window, cx| this.step(on, window, cx)))
        };
        let beside = self.has_room().then(|| {
            ui::chosen(Button::new("beside").small(), self.is_beside, cx)
                .icon(IconName::Columns2)
                .toggled(self.is_beside)
                .accessibility_label("Next to each other")
                .tooltip("Show both texts next to each other")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.is_beside = !this.is_beside;
                    this.list.remeasure();
                    cx.notify();
                }))
        });
        let [from, to] = &self.names;
        let names = format!("From {from} to {to}");
        h_flex()
            .flex_none()
            .h_9()
            .px_3()
            .gap_2()
            .border_b_1()
            .border_color(roles.line)
            .text_sm()
            .child(
                div()
                    .id("compared")
                    .role(Role::Label)
                    .aria_label(names.clone())
                    .test_support()
                    .min_w_0()
                    .child(ui::name("compared-name", names)),
            )
            .child(div().flex_1())
            .when_some(
                who.filter(|_| self.width.get() >= ROOM_FOR_WHO),
                |it, who| {
                    let who = who.replace('\n', ", ");
                    it.child(
                        div()
                            .min_w_0()
                            .text_color(roles.text_muted)
                            .child(ui::name("change-by", who)),
                    )
                },
            )
            .child(
                div()
                    .id("change-count")
                    .role(Role::Label)
                    .aria_label(words.clone())
                    .test_support()
                    .flex_none()
                    .text_color(roles.text_muted)
                    .child(words),
            )
            .child(step(
                "previous-change",
                "Previous change",
                IconName::ArrowUp,
                false,
            ))
            .child(step(
                "next-change",
                "Next change",
                IconName::ArrowDown,
                true,
            ))
            .children(beside)
            .child(
                div()
                    .absolute()
                    .size_0()
                    .overflow_hidden()
                    .child(LiveRegion::new("change-heard", heard.unwrap_or_default())),
            )
            .into_any_element()
    }
}

/// The sign in front of a part, its colour, and what is behind the text.
fn look(what: What, cx: &App) -> (Option<IconName>, Hsla, Hsla) {
    let roles = cx.roles();
    match what {
        What::Same => (None, roles.text_muted, roles.page),
        What::Added => (Some(IconName::Plus), roles.success, roles.success_tint),
        What::Removed => (Some(IconName::Minus), roles.danger, roles.danger_tint),
        What::Changed => (Some(IconName::Pencil), roles.text_muted, roles.page),
    }
}

/// In the place of a text that isn't here yet.
pub fn busy(id: &'static str, words: &'static str) -> impl IntoElement {
    h_flex()
        .id(id)
        .role(Role::Status)
        .aria_label(words)
        .test_support()
        .p_6()
        .gap_2()
        .text_sm()
        .child(Spinner::new().small())
        .child(words)
        .child(
            div()
                .absolute()
                .size_0()
                .overflow_hidden()
                .child(LiveRegion::new((id, 0_usize), words)),
        )
}

/// A sentence in the place of a text, with a way on.
pub fn sentence(id: &'static str, text: impl Into<SharedString>, cx: &App) -> Div {
    let text = text.into();
    let words = div()
        .id(id)
        .role(Role::Status)
        .aria_label(text.clone())
        .test_support()
        .child(LiveRegion::new((id, 0_usize), text));
    v_flex()
        .p_6()
        .gap_3()
        .items_start()
        .text_sm()
        .text_color(cx.roles().text_muted)
        .child(words)
}

impl Focusable for Comparison {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Comparison {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.come_closer(window, cx);
        let has_keyboard = self.focus.is_focused(window) && window.last_input_was_keyboard();
        let ring = cx.roles().accent_text;
        let is_same = self.worked.is_some() && self.changes().next().is_none();
        let body = match (self.worked.is_some(), is_same) {
            (false, _) => busy("comparing", "Comparing").into_any_element(),
            (_, true) => {
                let text = "Nothing is different between these two";
                sentence("no-difference", text, cx).into_any_element()
            }
            _ => {
                let rows =
                    cx.processor(|this: &mut Comparison, row: usize, _, cx| this.row(row, cx));
                let rows = list(self.list.clone(), rows).size_full().py_4();
                div()
                    .id("changes")
                    .size_full()
                    .child(rows)
                    .vertical_scrollbar(&self.list)
                    .into_any_element()
            }
        };
        let (width, this) = (self.width.clone(), cx.weak_entity());
        v_flex()
            .id("comparison")
            .role(Role::Document)
            .aria_label(format!(
                "Changes from {} to {}",
                self.names[0], self.names[1]
            ))
            .test_support()
            .track_focus(&self.focus)
            .key_context(shortcuts::LIST)
            .on_key_down(cx.listener(Self::press))
            .relative()
            .size_full()
            .when(has_keyboard, |it| it.shadow(vec![inner_ring(ring, 2.)]))
            .on_prepaint(move |bounds, window, _| {
                if width.replace(bounds.size.width) != bounds.size.width {
                    let this = this.clone();
                    window.on_next_frame(move |_, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.list.remeasure();
                            cx.notify();
                        });
                    });
                }
            })
            .child(self.top(cx))
            .children(self.sides(cx))
            .child(div().flex_1().min_h_0().child(body))
    }
}

/// The versions between two texts, for [`Comparison::take_recent`]. `recent` are those of the last
/// weeks, the newest first, and `all` is the list of the page.
pub fn between(
    recent: &[(Published, Arc<Text>)],
    all: &[Published],
    from: Option<DateTime<Utc>>,
    to: Option<DateTime<Utc>>,
    names: Vec<(String, SharedString)>,
) -> Recent {
    let is_in = |it: &Published| {
        let at = it.version.at;
        from.is_none_or(|from| at > from) && to.is_none_or(|to| at <= to)
    };
    let mut made: Vec<_> = recent.iter().filter(|it| is_in(&it.0)).cloned().collect();
    made.reverse();
    let first = made.first().map(|it| it.0.version.at);
    // The one before the first is the older text itself, or something in between is missing.
    let mut before = all.iter().filter(|it| Some(it.version.at) < first);
    let before = before.next().map(|it| it.version.at);
    let is_whole = first.is_some() && from.is_some() && before == from;
    // Without any of them, only a draft on the newest version is sure.
    let newest = all.first().map(|it| it.version.at);
    Recent {
        has_gap: !is_whole,
        made,
        is_draft: to.is_none() && (first.is_some() || from == newest),
        names,
    }
}

#[cfg(test)]
impl Comparison {
    /// What each row says: a sign with the words, or how many are folded.
    pub fn lines(&self) -> Vec<String> {
        let line = |row: &Row| match row {
            Row::Folded(_, count) => format!("… {count}"),
            Row::Part(at) => {
                let part = &self.parts[*at];
                match (part.what, &part.also) {
                    (What::Same, _) => "=".into(),
                    (_, Some(also)) if part.spoken.starts_with("Changed") => also.to_string(),
                    _ => part.spoken.to_string(),
                }
            }
        };
        self.rows.iter().map(line).collect()
    }

    pub fn whos(&self) -> Vec<Option<String>> {
        let all = self.parts.iter().filter(|it| it.what != What::Same);
        all.map(|it| it.who.as_ref().map(|it| it.to_string()))
            .collect()
    }

    pub fn place(&self) -> Option<usize> {
        let at = self.at?;
        self.changes().position(|it| it == at)
    }
}
