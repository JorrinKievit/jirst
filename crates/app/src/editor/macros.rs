//! Macros in the text of a page: putting one in, and what can be done with one that is there. The
//! form for its settings is next to the text, see [`crate::wiki::macro_form`].

use std::collections::BTreeMap;

use gpui_kit::{
    AnyElement, App, Context, IntoElement, Role, SharedString, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Sizable, WindowExt,
        button::{Button, ButtonVariants},
        h_flex,
        list::List,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf::{self, Inline, Macro, Width},
    editor::{ATOM, Act, By, Copied, Holder, NewBlock, Node, Refused, Selection, Spot, Whole},
    wiki::macros::forms::{self, Offer, Settings},
};
use serde_json::Value;

use super::{
    After, RichText, RichTextEvent, clipboard,
    popup::{LinkTo, Popup},
    templates, whole,
};
use crate::{
    message::Notification, panel::rich_text::variable_of, theme::ActiveRoles, wiki::macro_browser,
};

/// Whether the address of a video becomes the video itself, by the name of the site.
const SHOWN: &str = "app.wiki_shown_addresses";

/// How a macro came in the text, for taking it out again.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Came {
    /// It was there already.
    Before,
    /// `step`: how many steps of undo there were with it.
    New { step: usize },
    /// Around text that was there.
    Around { step: usize },
}

/// `None` when they can't be read.
fn shown_addresses(cx: &App) -> Option<BTreeMap<String, bool>> {
    let copy = templates::copy(cx)?;
    match copy.store.borrow().as_ref()?.setting(SHOWN).ok()? {
        Some(read) => serde_json::from_str(&read).ok(),
        None => Some(BTreeMap::new()),
    }
}

/// What someone chose for this site counts from now on.
fn remember(site: &str, shows: bool, cx: &App) {
    let Some(mut all) = shown_addresses(cx) else {
        return;
    };
    all.insert(site.into(), shows);
    if let Some(copy) = templates::copy(cx)
        && let Some(store) = copy.store.borrow_mut().as_mut()
        && let Ok(all) = serde_json::to_string(&all)
    {
        // Without it, Jirst asks again.
        let _ = store.set_setting(SHOWN, &all);
    }
}

impl RichText {
    /// The macros that fit where the caret is. Only a page of Confluence has them.
    pub fn macro_offers(&self) -> Vec<Offer> {
        if !self.about.page || self.about.plain {
            return Vec::new();
        }
        let is_code = matches!(self.around().last(), Some(Node::Text(it)) if it.is_code());
        let fits = self.editor.can_put("extension") && !is_code;
        let fits_with_text = self.editor.can_put("bodiedExtension") && !is_code;
        let fits = |it: &Offer| if it.has_body { fits_with_text } else { fits };
        forms::offers().filter(fits).collect()
    }

    /// Puts in a macro and opens its form. One with text goes around what is selected. What was
    /// typed to find it, from `over` to the caret, goes away.
    pub fn add_macro(
        &mut self,
        offer: &Offer,
        over: Option<Spot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        let attrs = forms::attrs(offer.about, &[]);
        let Selection { anchor, head } = self.editor.selection();
        let known = self.editor.macros();
        // An anchor is a place in a line.
        let is_inline = offer.about.key == "anchor";
        if let Some(from) = over {
            // A step of its own, so that taking the macro back doesn't bring the letters back.
            self.editor.select(Selection { anchor: from, head });
            self.act(Act::Back(By::Letter), window, cx);
        }
        let is_around = offer.has_body && over.is_none() && anchor != head;
        match is_around {
            true => {
                if !self.wrap(window, cx, |it| it.wrap_in_macro(attrs)) {
                    return;
                }
            }
            false => {
                let act = match is_inline {
                    true => Act::Insert(Inline::Macro(Macro::of(&attrs))),
                    false => Act::InsertBlock(NewBlock::Macro {
                        attrs,
                        body: offer.has_body,
                    }),
                };
                self.act(act, window, cx);
            }
        }
        let step = self.editor.steps();
        let came = match is_around {
            true => Came::Around { step },
            false => Came::New { step },
        };
        let at = match is_inline {
            true => self
                .editor
                .step(self.editor.selection().head, By::Letter, false),
            false => {
                let now = self.editor.macros();
                let Some(new) = now.into_iter().find(|it| !known.contains(it)) else {
                    return;
                };
                Spot { text: new, at: 0 }
            }
        };
        self.set_up(at, came, window, cx);
    }

    /// Puts a variable or an instruction in a template, and asks for its settings.
    pub(super) fn add_part(&mut self, part: Inline, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.act(Act::Insert(part), window, cx);
        let step = self.editor.steps();
        let head = self.editor.selection().head;
        let at = self.editor.step(head, By::Letter, false);
        self.set_up(at, Came::New { step }, window, cx);
    }

    /// Puts something around the blocks that are selected. Says when that can't be.
    pub fn wrap(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        wrap: impl FnOnce(&mut jirst_core::editor::Editor) -> Result<(), Refused>,
    ) -> bool {
        let mut done = Ok(());
        self.change(window, cx, |it| done = wrap(it));
        if done.is_err() {
            let why = "This can't go around everything that is selected";
            window.push_notification(Notification::warning(why), cx);
        }
        done.is_ok()
    }

    /// Opens the form of a macro.
    pub fn set_up(&mut self, at: Spot, came: Came, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = None;
        let is_block = self
            .leaf(at.text)
            .is_some_and(|it| matches!(it, Node::Whole(_)));
        if is_block {
            self.select(at, Spot { at: 1, ..at }, false, window, cx);
        }
        cx.emit(RichTextEvent::SetUp(at, came));
        cx.notify();
    }

    pub fn macro_at(&self, at: Spot) -> Option<Macro> {
        self.editor.macro_at(at)
    }

    /// Gives a macro other settings. `goes_on`: as one step of undo with the change before it. The
    /// keyboard stays where it is.
    pub fn set_macro(
        &mut self,
        at: Spot,
        parameters: Value,
        goes_on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut done = Ok(());
        self.change(window, cx, |it| {
            done = it.set_macro(at, parameters, goes_on)
        });
        done.is_ok()
    }

    /// Takes out a macro that was just put in, so that the text is as it was before.
    pub fn take_back(&mut self, at: Spot, came: Came, window: &mut Window, cx: &mut Context<Self>) {
        let (Came::New { step } | Came::Around { step }) = came else {
            return;
        };
        // Since then only its form changed something. What someone else published starts undo
        // again.
        if self.editor.steps() >= step {
            return self.change(window, cx, |it| while it.steps() >= step && it.undo() {});
        }
        match came {
            Came::Around { .. } => self.take_out(at.text, window, cx),
            _ => self.delete_macro(at, window, cx),
        }
    }

    /// Whether the caret is in this macro, or on it.
    pub fn is_at_macro(&self, at: Spot) -> bool {
        self.around().iter().any(|node| node.key() == at.text)
    }

    /// The macro that is selected as one, or a block that the caret is on, and nothing else.
    pub fn selected_macro(&self) -> Option<Spot> {
        if !self.about.page {
            return None;
        }
        let Selection { anchor, head } = self.editor.selection();
        if anchor.text != head.text {
            return None;
        }
        let first = match self.leaf(head.text)? {
            // It has a form of its own.
            Node::Whole(it) if it.kind() == Whole::Chart => return None,
            Node::Whole(_) => Spot { at: 0, ..head },
            _ if anchor.at.abs_diff(head.at) != ATOM.len_utf8() => return None,
            _ if anchor.at < head.at => anchor,
            _ => head,
        };
        self.macro_at(first).map(|_| first)
    }

    /// A press on what a macro in a line shows.
    pub(super) fn press_macro(
        &mut self,
        at: Spot,
        clicks: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        window.prevent_default();
        cx.stop_propagation();
        self.popup = None;
        if self.finish_composing(After::Macro(at, clicks), window, cx) {
            return;
        }
        if clicks == 2 {
            return self.set_up(at, Came::Before, window, cx);
        }
        let after = Spot {
            at: at.at + ATOM.len_utf8(),
            ..at
        };
        self.select(at, after, false, window, cx);
        self.open_macro(window, cx);
    }

    /// Opens what can be done with the macro that is selected.
    pub fn open_macro(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(at) = self.selected_macro() else {
            return false;
        };
        self.popup = Some(Popup::Macro { at });
        window.refresh();
        cx.notify();
        true
    }

    /// The macro that the caret is in or on, from the inside out.
    pub fn macro_here(&self) -> Option<Spot> {
        if !self.about.page {
            return None;
        }
        let around = self.around();
        let mut around = around.iter().rev();
        let holder = around.find(|it| matches!(it.kind(), Some(Holder::Macro(_))));
        let holder = holder.map(|it| Spot {
            text: it.key(),
            at: 0,
        });
        self.selected_macro().or(holder)
    }

    fn delete_macro(&mut self, at: Spot, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        if self.text(at.text).is_some() {
            self.editor.select(Selection {
                anchor: at,
                head: Spot {
                    at: at.at + ATOM.len_utf8(),
                    ..at
                },
            });
            return self.act(Act::Back(By::Letter), window, cx);
        }
        self.act(Act::Remove(at.text), window, cx);
    }

    /// Takes the text out of the macro around it.
    fn take_out(&mut self, key: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let mut done = Ok(());
        self.change(window, cx, |it| done = it.unwrap(key));
        if done.is_err() {
            let why = "Something in it can only be in a macro";
            window.push_notification(Notification::warning(why), cx);
        }
    }

    fn copy_macro(&mut self, at: Spot, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = None;
        self.focus.focus(window, cx);
        cx.notify();
        if self.text(at.text).is_some() {
            return self.copy(cx);
        }
        let Some(node) = self.block_with(at.text).cloned() else {
            return;
        };
        let content = serde_json::json!({"type": "doc", "content": [node.json()]});
        let words = adf::plain(&content);
        let name = self.macro_at(at).map(|it| name_of(&it).to_string());
        // Another program gets its text, or its name when it has none.
        let plain = match words.trim().is_empty() {
            true => name.unwrap_or_default(),
            false => words,
        };
        clipboard::write(&plain, "", cx);
        cx.set_global(clipboard::LastCopied {
            editor: cx.entity_id(),
            item: self.about.item.clone(),
            attachments: self.attachments_in(vec![node.clone()]),
            copied: Copied {
                plain,
                html: String::new(),
                nodes: vec![node],
            },
        });
        window.push_notification(Notification::success("Copied the macro"), cx);
    }

    /// Any block, also one with others in it.
    fn block_with(&self, key: u64) -> Option<&Node> {
        fn find(nodes: &[Node], key: u64) -> Option<&Node> {
            nodes.iter().find_map(|it| match it.key() == key {
                true => Some(it),
                false => find(it.children(), key),
            })
        }
        find(self.editor.nodes(), key)
    }

    /// What can be done with a macro, as buttons. The first one can have the keyboard.
    pub fn macro_buttons(
        &self,
        at: Spot,
        in_popup: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(it) = self.macro_at(at) else {
            return Vec::new();
        };
        let name = name_of(&it);
        // Those of a macro that the caret isn't in only show under the mouse.
        let is_near = in_popup || self.is_at_macro(at);
        let button = |id: &'static str, icon: IconName, label: &str| {
            Button::new((id, at.text as usize + at.at))
                .tab_stop(is_near)
                .ghost()
                .small()
                .icon(icon)
                .tooltip(label.to_string())
                .accessibility_label(format!("{label}: {name}"))
        };
        let mut all = Vec::new();
        let settings = Settings::of(&it).filter(|it| !it.params().is_empty());
        let can_set_up = settings.is_some() || variable_of(&it).is_some();
        let first = match can_set_up {
            true => button("set-up-macro", IconName::Settings2, "Set up")
                .when(in_popup, |it| it.label("Set up"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_up(at, Came::Before, window, cx);
                })),
            false => {
                let (open, to) = (
                    self.about.pictures.open.clone(),
                    self.about.pictures.page_of(None),
                );
                button(
                    "macro-in-browser",
                    IconName::ExternalLink,
                    "Set up in browser",
                )
                .when(in_popup, |it| it.label("Set up in browser"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.close_popup(window, cx);
                    // Not now: what opens it can look at this editor.
                    if let Some(to) = to.clone() {
                        let open = open.clone();
                        window.defer(cx, move |window, cx| open(&to, window, cx));
                    }
                }))
            }
        };
        let first = first.when(in_popup, |it| it.track_focus(&self.open_focus));
        all.push(first.into_any_element());
        // Only a block of the page itself can be wider than the text.
        if let Some(node) = self.listed.iter().find(|node| node.key() == at.text) {
            let raw = node.json();
            let now = raw["attrs"]["layout"].as_str().unwrap_or("default");
            let widths = [
                (
                    "macro-as-text",
                    IconName::ChevronsRightLeft,
                    "As wide as the text",
                    Width::Text,
                    "default",
                ),
                (
                    "macro-wide",
                    IconName::ChevronsLeftRight,
                    "Wide",
                    Width::Wide,
                    "wide",
                ),
                (
                    "macro-full",
                    IconName::Maximize2,
                    "Full width",
                    Width::Full,
                    "full-width",
                ),
            ];
            for (id, icon, label, to, layout) in widths {
                let is_on = now == layout;
                let width = crate::ui::chosen(button(id, icon, label), is_on, cx)
                    .toggled(is_on)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.focus.focus(window, cx);
                        this.change(window, cx, |it| {
                            // It was there a moment ago.
                            let _ = it.set_width(at.text, to, None);
                        });
                        // To try another one.
                        if in_popup {
                            this.popup = Some(Popup::Macro { at });
                        }
                    }));
                all.push(width.into_any_element());
            }
        }
        if matches!(self.block_with(at.text), Some(Node::Holder(_))) {
            let label = "Take the text out of the macro";
            let out = button("take-out", IconName::CornerLeftUp, label).on_click(cx.listener(
                move |this, _, window, cx| {
                    this.popup = None;
                    this.take_out(at.text, window, cx);
                },
            ));
            all.push(out.into_any_element());
        }
        let link = it.params.get("url").filter(|_| it.key == "widget");
        if let Some(url) = link.map(String::from) {
            let as_link = button("macro-as-link", IconName::Link, "Show as a link").on_click(
                cx.listener(move |this, _, window, cx| this.as_link(at, url.clone(), window, cx)),
            );
            all.push(as_link.into_any_element());
        }
        let copy = button("copy-macro", IconName::Copy, "Copy")
            .on_click(cx.listener(move |this, _, window, cx| this.copy_macro(at, window, cx)));
        let delete = button("delete-macro", IconName::Trash, "Delete").on_click(cx.listener(
            move |this, _, window, cx| {
                this.popup = None;
                this.delete_macro(at, window, cx);
            },
        ));
        all.extend([copy.into_any_element(), delete.into_any_element()]);
        all
    }

    // All macros in one list.

    pub fn open_macros(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let offers = self.macro_offers();
        let chosen =
            |this: &mut Self, key: Option<String>, window: &mut Window, cx: &mut Context<Self>| {
                this.close_popup(window, cx);
                let offers = this.macro_offers();
                let offer = key.and_then(|key| offers.into_iter().find(|it| it.about.key == key));
                if let Some(offer) = offer {
                    this.add_macro(&offer, None, window, cx);
                }
            };
        let list = macro_browser::list(&offers, chosen, window, cx);
        self.popup = Some(Popup::Macros {
            list,
            at: self.editor.selection().head,
        });
        cx.notify();
    }

    pub(super) fn draw_macros(
        &self,
        list: &crate::reports::source::Choosing,
        cx: &App,
    ) -> AnyElement {
        let list = List::new(&list.list)
            .search_placeholder("Search macros")
            .max_h(px(360.))
            .p_1();
        let note = "Macros of apps are in the browser";
        let note = div()
            .id("macros-note")
            .role(Role::Note)
            .aria_label(note)
            .test_support()
            .px_3()
            .py_2()
            .border_t_1()
            .border_color(cx.roles().line)
            .text_xs()
            .text_color(cx.roles().text_muted)
            .child(note);
        v_flex()
            .w(px(520.))
            .max_w_full()
            .child(list)
            .child(note)
            .into_any_element()
    }

    // An address that can be the video itself.

    /// After pasting nothing but an address on a line of its own: shows it, asks about it, or
    /// leaves it a link, as this person chose before. `false` for any other address.
    pub(super) fn pasted_address(
        &mut self,
        url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(site) = forms::site_of_widget(url).filter(|_| self.about.page) else {
            return false;
        };
        let Some(link) = self.address_alone(url) else {
            return false;
        };
        match shown_addresses(cx).unwrap_or_default().get(site) {
            Some(false) => {}
            Some(true) => self.as_widget(link, url, window, cx),
            None => {
                self.popup = Some(Popup::Shows {
                    url: url.into(),
                    site,
                    link,
                });
                window.refresh();
                cx.notify();
            }
        }
        true
    }

    /// The link that the caret is in, when nothing else is in that text and a macro can take its
    /// place.
    pub(super) fn address_alone(&self, url: &str) -> Option<LinkTo> {
        let text = self.text(self.editor.selection().head.text)?;
        let is_alone =
            !text.is_code() && text.line.text.trim() == url && self.editor.can_put("extension");
        is_alone.then(|| LinkTo {
            on: whole(text.key, 0..text.line.text.len()),
            card: None,
        })
    }

    /// Shows what is behind a link in the place of the link. Undo brings the link back.
    fn as_widget(&mut self, link: LinkTo, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(attrs) = forms::widget(url) else {
            return;
        };
        self.focus.focus(window, cx);
        self.editor.select(link.on);
        let block = NewBlock::Macro { attrs, body: false };
        self.act(Act::InsertBlock(block), window, cx);
    }

    fn as_link(&mut self, at: Spot, url: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(site) = forms::site_of_widget(&url) {
            remember(site, false, cx);
        }
        self.popup = None;
        self.focus.focus(window, cx);
        let nodes = jirst_core::editor::read_paste(&url, None);
        let after = match self.leaf(at.text) {
            Some(Node::Whole(_)) => 1,
            _ => ATOM.len_utf8(),
        };
        let head = Spot {
            at: at.at + after,
            ..at
        };
        // An address that is pasted over something makes that a link. This takes its place.
        self.editor.select(Selection { anchor: head, head });
        self.change(window, cx, |it| it.act_over(at, Act::Paste(nodes)));
    }

    /// Of a link that a page can show as the video itself.
    pub(super) fn show_button(
        &self,
        url: &str,
        link: LinkTo,
        cx: &mut Context<Self>,
    ) -> Option<Button> {
        let site = forms::site_of_widget(url).filter(|_| self.about.page)?;
        let is_here = self.address_alone(url).is_some_and(|it| it.on == link.on);
        let url = url.to_string();
        is_here.then(|| {
            Button::new("show-address")
                .ghost()
                .small()
                .label("Show in the page")
                .on_click(cx.listener(move |this, _, window, cx| {
                    remember(site, true, cx);
                    this.as_widget(link, &url, window, cx);
                }))
        })
    }

    pub(super) fn draw_shows(
        &self,
        url: &str,
        site: &'static str,
        link: LinkTo,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let url = url.to_string();
        let show = Button::new("show-address")
            .primary()
            .small()
            .track_focus(&self.open_focus)
            .label("Show in the page")
            .on_click(cx.listener(move |this, _, window, cx| {
                remember(site, true, cx);
                this.as_widget(link, &url, window, cx);
            }));
        let keep = Button::new("keep-link")
            .ghost()
            .small()
            .label("Keep the link")
            .on_click(cx.listener(move |this, _, window, cx| {
                remember(site, false, cx);
                this.close_popup(window, cx);
            }));
        let words = SharedString::from(format!("Next time Jirst does the same with {site}"));
        let words = div()
            .id("shows-note")
            .role(Role::Note)
            .aria_label(words.clone())
            .test_support()
            .px_1()
            .text_xs()
            .text_color(cx.roles().text_muted)
            .child(words);
        v_flex()
            .p_2()
            .gap_2()
            .child(h_flex().gap_1().child(show).child(keep))
            .child(words)
            .into_any_element()
    }
}

/// What people call it. The title in the page is in the language of whoever saved it.
pub fn name_of(it: &Macro) -> SharedString {
    if let Some(it) = variable_of(it) {
        return it.name.into();
    }
    let known = forms::about_of(it).map(|it| SharedString::from(it.name));
    let title = || it.title.clone().filter(|it| !it.is_empty());
    let key = || Some(it.key.clone()).filter(|it| !it.is_empty());
    known.unwrap_or_else(|| title().or_else(key).unwrap_or("Macro".into()).into())
}
