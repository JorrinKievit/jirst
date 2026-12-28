//! Writing a template: its name, description and labels, and a text with variables and
//! instructions. What someone types stays in the copy until Confluence has it, see
//! [`jirst_core::wiki::edits::templates`].

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    IntoElement, Render, Role, SharedString, Subscription, Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Sizable, WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogEntrance,
        h_flex,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        menu::{DropdownMenu, PopupMenuItem},
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::{
    adf::Inline,
    editor::{Snapshot, Spot},
    store::StoreError,
    wiki::{
        Asked, Store,
        edits::{
            label,
            templates::{self as edits, Saved, Says, Seen, TemplateDraft, variable},
        },
        macros::{NoResult, forms::Settings},
        templates::{Kind, Variable},
    },
};
use serde_json::Value;

use super::{
    copy::{Away, WikiCopy},
    edit::NOT_NOW,
    links::with_shell,
    macro_form::{self, Closed, MacroForm, OnPage},
    search_filters::FromCopy,
    space::{message, top_row},
    templates::{self, AskTemplates, name_of, why_not},
};
use crate::{
    edit::comment::confirm,
    editor::{
        self, Command, Do, RichText as TextEditor, RichTextEvent,
        macros::{Came, name_of as name_of_macro},
    },
    panel::rich_text::variable_of,
    shell::Shell,
    theme::ActiveRoles,
    ui::{Note, name, notes_below, problem, wrong},
};

/// At most this much of what someone typed is gone when Jirst stops.
const REST: Duration = Duration::from_secs(1);

/// What someone asks of Confluence, with the draft.
type Go = fn(&dyn AskTemplates, i64, &mut Away) -> Result<Saved, NoResult>;

/// What the screen had when it was sent.
struct Began {
    typed: u64,
    /// What Confluence has when it is done.
    sends: Says,
}

/// What someone has to know or choose after saving.
enum Answer {
    Conflict(Box<Seen>),
    Different,
    Gone,
    NoSpace,
    HasFiles,
    Unsure,
    Failed(SharedString),
}

pub struct TemplateEdit {
    shell: WeakEntity<Shell>,
    copy: WikiCopy,
    id: i64,
    /// As it was stored last, without what is typed since. `None` when it isn't there any more.
    kept: Option<TemplateDraft>,
    /// Where it goes, for the title.
    place: SharedString,
    name: Entity<InputState>,
    about: Entity<InputState>,
    labels: Entity<InputState>,
    text: Entity<TextEditor>,
    form: Option<(Entity<MacroForm>, Subscription)>,
    /// Counts the changes, and which one the copy has.
    typed: u64,
    stored: u64,
    last: Arc<Mutex<Last>>,
    /// What the draft goes on as when saving takes it away.
    next: Option<TemplateDraft>,
    /// The copy didn't take the last text.
    has_trouble: bool,
    timer: Option<Task<()>>,
    saving: Option<Task<()>>,
    /// It is saved or thrown away.
    is_done: bool,
    answer: Option<Answer>,
    bad_name: Option<SharedString>,
    bad_labels: Option<SharedString>,
    _listening: Vec<Subscription>,
}

impl Focusable for TemplateEdit {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.name.read(cx).value().is_empty() {
            true => self.name.focus_handle(cx),
            false => self.text.focus_handle(cx),
        }
    }
}

/// What the fields have now. Another thread writes the text down.
struct Now {
    name: String,
    about: String,
    labels: Vec<String>,
    text: Snapshot,
}

impl Now {
    fn says(self) -> Says {
        Says {
            name: self.name,
            about: self.about,
            labels: self.labels,
            doc: self.text.document(),
        }
    }
}

/// The words of the field, each as Confluence will write it. One that can't be a label stays as it
/// is until someone saves.
fn labels_in(typed: &str) -> (Vec<String>, Option<SharedString>) {
    let mut why = None;
    let words = typed.split([' ', ',', '\n']).filter(|it| !it.is_empty());
    let mut all: Vec<String> = Vec::new();
    for word in words {
        let one = label(word).unwrap_or_else(|it| {
            why.get_or_insert(SharedString::from(it.to_string()));
            word.to_string()
        });
        if !all.contains(&one) {
            all.push(one);
        }
    }
    (all, why)
}

/// What went to the copy last, so that an older one never comes after it.
struct Last {
    number: u64,
    says: Says,
}

/// Stores what someone typed, or puts the draft back when saving just took it away. What saving put
/// in the draft meanwhile stays. `false` when something newer is stored.
fn store(
    store: &mut Store,
    (id, number): (i64, u64),
    last: &Mutex<Last>,
    mut kept: TemplateDraft,
    says: Says,
) -> Result<bool, StoreError> {
    let mut last = last.lock().unwrap();
    if last.number > number {
        return Ok(false);
    }
    let now = says.clone();
    if store
        .change_template_draft(id, |it| it.typed(now, &last.says))?
        .is_none()
    {
        kept.says = says.clone();
        store.put_template_draft(id, &kept)?;
    }
    *last = Last { number, says };
    Ok(true)
}

impl TemplateEdit {
    pub fn new(
        id: i64,
        shell: &Shell,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Entity<TemplateEdit> {
        let copy = shell.wiki.copy.clone();
        let read = copy.read(|store| {
            let Some(draft) = store.template_draft(id)? else {
                return Ok(None);
            };
            let space = draft.space.map(|it| store.space(it)).transpose()?;
            Ok(Some((draft, space.flatten())))
        });
        let (kept, space) = read.ok().flatten().flatten().unzip();
        let weak = cx.weak_entity();
        cx.new(|cx| {
            let says = kept.as_ref().map(|it: &TemplateDraft| it.says.clone());
            let field = |hint: &'static str,
                         now: Option<String>,
                         window: &mut Window,
                         cx: &mut Context<Self>| {
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(hint)
                        .default_value(now.unwrap_or_default())
                })
            };
            let empty = || TemplateDraft::new(None, None).says;
            let last = says.clone().unwrap_or_else(empty);
            let of = says.as_ref();
            let name = field(
                "Give this template a name",
                of.map(|it| it.name.clone()),
                window,
                cx,
            );
            let about = field("What it is for", of.map(|it| it.about.clone()), window, cx);
            let labels = field(
                "Labels for the pages, with a space between them",
                of.map(|it| it.labels.join(" ")),
                window,
                cx,
            );
            let questions = editor::About {
                name: "Text of the template".into(),
                hint: "Write the text, or type / to insert a variable or an instruction".into(),
                no_files: true,
                item: Some(format!("template {id}")),
                page: true,
                template: true,
                ..editor::About::default()
            };
            let doc = of.map(|it| it.doc.clone());
            let text = cx.new(|cx| TextEditor::new(doc.as_ref(), questions, window, cx));
            let mut listening = Vec::new();
            for (at, input) in [&name, &about, &labels].into_iter().enumerate() {
                listening.push(cx.subscribe_in(
                    input,
                    window,
                    move |this: &mut Self, _, event, window, cx| match event {
                        InputEvent::Change => {
                            match at {
                                0 => this.bad_name = None,
                                2 => this.bad_labels = None,
                                _ => {}
                            }
                            this.changed(cx);
                        }
                        InputEvent::Blur => this.store(cx),
                        InputEvent::PressEnter {
                            secondary: true, ..
                        } => this.save(window, cx),
                        InputEvent::PressEnter { .. } => {
                            this.text.focus_handle(cx).focus(window, cx);
                        }
                        _ => {}
                    },
                ));
            }
            listening.push(cx.subscribe_in(
                &text,
                window,
                |this: &mut Self, _, event, window, cx| match event {
                    RichTextEvent::Changed => {
                        this.changed(cx);
                        this.check_form(window, cx);
                    }
                    RichTextEvent::Save => this.save(window, cx),
                    RichTextEvent::SetUp(at, came) => this.set_up(*at, *came, window, cx),
                    _ => {}
                },
            ));
            let focus = text.focus_handle(cx);
            listening.push(cx.on_blur(&focus, window, |this: &mut Self, _, cx| this.store(cx)));
            cx.on_release(|this: &mut Self, cx| this.let_go(cx))
                .detach();
            let place = match (&kept, space.flatten()) {
                (Some(TemplateDraft { space: None, .. }), _) => "the whole site".into(),
                (_, Some(space)) => space.name.into(),
                _ => "a space that isn't here any more".into(),
            };
            // Someone stopped Jirst before choosing.
            let old = kept.as_ref().and_then(|it| it.old.as_ref());
            let answer = old.map(|_| Answer::Different);
            TemplateEdit {
                shell: weak,
                copy,
                id,
                kept,
                place,
                name,
                about,
                labels,
                text,
                form: None,
                typed: 0,
                stored: 0,
                last: Arc::new(Mutex::new(Last {
                    number: 0,
                    says: last,
                })),
                next: None,
                has_trouble: false,
                timer: None,
                saving: None,
                is_done: false,
                answer,
                bad_name: None,
                bad_labels: None,
                _listening: listening,
            }
        })
    }

    // The fields and the copy.

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.typed += 1;
        self.wait(cx);
        cx.notify();
    }

    fn wait(&mut self, cx: &mut Context<Self>) {
        if self.timer.is_some() || self.is_done {
            return;
        }
        self.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let _ = this.update(cx, |this, cx| {
                this.timer = None;
                this.store(cx);
            });
        }));
    }

    fn now(&self, cx: &App) -> Now {
        Now {
            name: self.name.read(cx).value().to_string(),
            about: self.about.read(cx).value().to_string(),
            labels: labels_in(&self.labels.read(cx).value()).0,
            text: self.text.read(cx).snapshot(),
        }
    }

    fn store(&mut self, cx: &mut Context<Self>) {
        if self.is_done || self.typed == self.stored {
            return;
        }
        // What is sent now can take the draft away, so this comes after it.
        if self.saving.is_some() {
            return self.wait(cx);
        }
        let Some(kept) = self.kept.clone() else {
            return;
        };
        let (now, number, id) = (self.now(cx), self.typed, self.id);
        let last = self.last.clone();
        let writing = self.copy.write(
            move |copy| store(copy, (id, number), &last, kept, now.says()),
            cx,
        );
        cx.spawn(async move |this, cx| {
            let done = writing.await;
            let _ = this.update(cx, |this, cx| {
                this.has_trouble = !matches!(done, Some(Ok(_)));
                match this.has_trouble {
                    true => this.wait(cx),
                    false => this.stored = this.stored.max(number),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Right now, for when there is no later. `false` when the copy doesn't take it.
    pub fn store_now(&mut self, cx: &App) -> bool {
        if self.is_done || self.typed == self.stored {
            return true;
        }
        // Saving can be about to take the draft away.
        let Some(kept) = self.next.clone().or_else(|| self.kept.clone()) else {
            return true;
        };
        let (says, number, last) = (self.now(cx).says(), self.typed, self.last.clone());
        let id = self.id;
        let write = |copy: &mut Store| store(copy, (id, number), &last, kept, says);
        let is_stored = matches!(self.copy.write_now(write), Some(Ok(_)));
        if is_stored {
            self.stored = number;
        }
        is_stored
    }

    /// The screen goes away. A template that nobody changed leaves nothing behind.
    fn let_go(&mut self, cx: &App) {
        self.store_now(cx);
        // What is on its way says what becomes of the draft.
        if self.is_done || self.saving.is_some() {
            return;
        }
        let id = self.id;
        let _ = self.copy.write_now(|copy| {
            let is_empty = copy.template_draft(id)?.is_some_and(|it| !it.is_changed());
            match is_empty {
                true => copy.drop_template_draft(id),
                false => Ok(()),
            }
        });
    }

    // Saving.

    fn fail(&mut self, why: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.bad_name = Some(why.into());
        self.name.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_done || self.saving.is_some() || self.kept.is_none() {
            return;
        }
        if self.form.is_some() {
            // Its last letters go in the text first.
            self.end_form(window, cx);
            return cx.defer_in(window, Self::save);
        }
        let (_, bad) = labels_in(&self.labels.read(cx).value());
        if bad.is_some() {
            self.bad_labels = bad;
            self.labels.focus_handle(cx).focus(window, cx);
            return cx.notify();
        }
        self.send(false, |ask, id, away| ask.save(id, away), window, cx);
    }

    /// Stores what is on the screen, and does this with the draft. `is_old`: that sends the text from
    /// before.
    fn send(
        &mut self,
        is_old: bool,
        go: impl FnOnce(&dyn AskTemplates, i64, &mut Away) -> Result<Saved, NoResult> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving.is_some() || self.is_done {
            return;
        }
        // Also when nobody typed: the draft can have the old text by now, and this is on the screen.
        self.typed += 1;
        if !self.store_now(cx) {
            self.has_trouble = true;
            self.wait(cx);
            return cx.notify();
        }
        self.answer = None;
        let (id, mut away, shell) = (self.id, self.copy.away(), self.shell.clone());
        let began = Began {
            typed: self.typed,
            sends: match self.kept.as_ref().and_then(|it| it.old.as_ref()) {
                Some(old) if is_old => old.says.clone(),
                _ => self.now(cx).says(),
            },
        };
        self.next = self.kept.clone().map(|mut it| {
            it.goes_on(it.id.clone(), began.sends.clone());
            it
        });
        self.saving = Some(cx.spawn_in(window, async move |this, cx| {
            let ask = shell.read_with(cx, |shell, _| shell.ask_templates());
            let sending = cx.background_spawn(async move {
                let ask = ask.ok().flatten().ok_or(Asked::Offline)?;
                go(&*ask, id, &mut away)
            });
            let done = sending.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = None;
                this.sent(done, began, window, cx);
            });
        }));
        cx.notify();
    }

    fn sent(
        &mut self,
        done: Result<Saved, NoResult>,
        began: Began,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.next = None;
        let is_all = matches!(done, Ok(Saved::Done(_))) && self.typed == began.typed;
        // Saving can have written down what the site has now.
        let kept = self.copy.read(|store| store.template_draft(self.id));
        let is_gone = matches!(kept, Ok(Some(None)));
        if let Ok(Some(Some(kept))) = kept {
            if !is_all {
                self.take_theirs(&kept.says, window, cx);
            }
            self.kept = Some(kept);
        }
        match done {
            Ok(Saved::Done(template)) if !is_all => {
                // What was typed since goes on as a change of what was sent.
                if let Some(kept) = self.kept.as_mut().filter(|_| is_gone) {
                    kept.goes_on(Some(template.id), began.sends);
                }
                self.store(cx);
                self.say("Saved. What you typed since then isn't saved yet", cx);
            }
            Ok(Saved::Done(template)) => {
                self.leave(format!("Saved the template {}", template.name), window, cx);
            }
            Ok(Saved::NoName) => self.fail("Give this template a name first", window, cx),
            Ok(Saved::LongName) => {
                self.fail("A name has at most 254 characters", window, cx);
            }
            Ok(Saved::NameTaken) => {
                self.fail("Another template here has this name", window, cx);
            }
            Ok(Saved::Different(_)) => self.answer = Some(Answer::Different),
            Ok(Saved::Conflict(theirs)) => self.answer = Some(Answer::Conflict(theirs)),
            Ok(Saved::Gone) => self.answer = Some(Answer::Gone),
            Ok(Saved::NoSpace) => self.answer = Some(Answer::NoSpace),
            Ok(Saved::HasFiles) => self.answer = Some(Answer::HasFiles),
            Ok(Saved::Unsure) => self.answer = Some(Answer::Unsure),
            Err(why) => self.answer = Some(Answer::Failed(why_not(&why))),
        }
        cx.notify();
    }

    /// Saving can have put what someone else did in the draft. It goes on the screen too, unless it
    /// doesn't go with what was typed since. Then the draft keeps that, and the next save asks.
    fn take_theirs(&mut self, kept: &Says, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.now(cx).says();
        let mut last = self.last.lock().unwrap();
        if *kept == last.says {
            return;
        }
        let Some(both) = edits::together(&last.says, &now, kept) else {
            drop(last);
            return self.changed(cx);
        };
        last.says = kept.clone();
        drop(last);
        let fields = [
            (&self.name, both.name),
            (&self.about, both.about),
            (&self.labels, both.labels.join(" ")),
        ];
        for (field, now) in fields {
            if *field.read(cx).value() != *now {
                field.update(cx, |it, cx| it.set_value(now, window, cx));
            }
        }
        self.text.update(cx, |it, cx| it.take(&both.doc, cx));
        self.changed(cx);
    }

    fn say(&self, text: impl Into<String>, cx: &mut Context<Self>) {
        let (shell, text) = (self.shell.clone(), text.into());
        cx.defer(move |cx| _ = shell.update(cx, |shell, cx| shell.say(text, cx)));
    }

    /// Nothing is left to do here.
    fn leave(&mut self, said: String, window: &mut Window, cx: &mut Context<Self>) {
        self.is_done = true;
        self.timer = None;
        let space = self.kept.as_ref().and_then(|it| it.space);
        let me = cx.entity_id();
        let act = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
            shell.say(said, cx);
            shell.templates_changed(cx);
            // Someone can be somewhere else by now.
            if shell.screens.view().is_some_and(|it| it.entity_id() == me) {
                shell.leave_screen(Some(templates::screen(space)), window, cx);
            }
        };
        with_shell(&self.shell, act, window, cx);
        cx.notify();
    }

    /// Without asking, for a choice that says what goes away.
    fn drop_draft(&mut self, said: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.id;
        match self.copy.write_now(|copy| copy.drop_template_draft(id)) {
            Some(Ok(())) => self.leave(said.into(), window, cx),
            _ => self.say(NOT_NOW, cx),
        }
    }

    fn throw_away(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving.is_some() {
            return;
        }
        let mut now = self.kept.clone();
        if let Some(now) = &mut now {
            now.says = self.now(cx).says();
        }
        if !now.is_some_and(|it| it.is_changed()) {
            return self.drop_draft("Nothing changed", window, cx);
        }
        let this = cx.weak_entity();
        let act = move |window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.drop_draft("Your changes are gone", window, cx);
            });
        };
        let title = "Throw away what you wrote? The template in Confluence stays as it is.";
        confirm(title, ("Throw away", "Keep it"), act, window, cx);
    }

    // The parts of the text with settings.

    fn set_up(&mut self, at: Spot, came: Came, window: &mut Window, cx: &mut Context<Self>) {
        // The text can be what asked for this.
        cx.defer_in(window, move |this, window, cx| {
            this.end_form(window, cx);
            let (found, atom) = {
                let text = this.text.read(cx);
                (text.macro_at(at), text.atom(at).cloned())
            };
            if let Some(Inline::Placeholder(words)) = atom {
                return PartForm::open(&this.text, (at, came), Part::Words(words), window, cx);
            }
            let Some(found) = found else { return };
            if let Some(it) = variable_of(&found) {
                return PartForm::open(&this.text, (at, came), Part::Asks(it), window, cx);
            }
            let Some(settings) = Settings::of(&found) else {
                let name = name_of_macro(&found);
                return this.say(format!("{name} can only be set up in the browser"), cx);
            };
            let Some(place) = this.place_of_form(cx) else {
                return;
            };
            let text = this.text.clone();
            let form = cx.new(|cx| MacroForm::new(text, (at, came), settings, place, window, cx));
            let closed = cx.subscribe(&form, |this, _, _: &Closed, cx| {
                this.form = None;
                this.text.update(cx, |it, _| it.is_set_up = false);
                cx.notify();
            });
            this.text.update(cx, |it, _| it.is_set_up = true);
            form.update(cx, |it, cx| it.focus_first(window, cx));
            this.form = Some((form, closed));
            cx.notify();
        });
    }

    fn place_of_form(&self, cx: &App) -> Option<OnPage> {
        let shell = self.shell.upgrade()?;
        let shell = shell.read(cx);
        let finder = shell.wiki.finder.clone();
        let space = self.kept.as_ref().and_then(|it| it.space);
        let space = space.and_then(|id| self.copy.read(|store| store.space(id)).ok().flatten()?);
        Some(OnPage {
            space: space.map(|it| it.key).unwrap_or_default(),
            title: self.name.read(cx).value().trim().into(),
            offers: FromCopy {
                finder: finder.clone(),
                jira: shell.copy.clone(),
                archived: Default::default(),
                among: None,
            },
            finder,
            questions: shell.editing.questions.clone(),
            me: shell.me(),
        })
    }

    fn end_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((form, _)) = self.form.take() else {
            return;
        };
        if form.focus_handle(cx).contains_focused(window, cx) {
            self.text.focus_handle(cx).focus(window, cx);
        }
        if let Some(why) = form.update(cx, |it, cx| it.end(window, cx)) {
            self.say(why, cx);
        }
        self.text.update(cx, |it, _| it.is_set_up = false);
        cx.notify();
    }

    /// Someone who goes on in the text is done with the form.
    fn check_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((form, _)) = &self.form else { return };
        let form = form.clone();
        cx.defer_in(window, move |this, window, cx| {
            let is_open = this.form.as_ref().is_some_and(|it| it.0 == form);
            let in_text = this.text.focus_handle(cx).is_focused(window);
            if is_open && (in_text || !form.read(cx).is_same_as_text(cx)) {
                this.end_form(window, cx);
            }
        });
    }

    // How it looks.

    fn button(
        &self,
        id: &'static str,
        label: &'static str,
        act: fn(&mut Self, &mut Window, &mut Context<Self>),
        cx: &Context<Self>,
    ) -> Button {
        let act = cx.listener(move |this, _, window, cx| act(this, window, cx));
        Button::new(id).small().label(label).on_click(act)
    }

    fn save_mine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Answer::Conflict(theirs)) = self.answer.take() {
            let go = move |ask: &dyn AskTemplates, id, away: &mut Away| {
                edits::choose(id, *theirs, true, away)?;
                ask.save(id, away)
            };
            self.send(false, go, window, cx);
        }
    }

    /// While there is an old one, also after a try that failed.
    fn old_back(&self, cx: &Context<Self>) -> Option<Button> {
        self.kept.as_ref()?.old.as_ref()?;
        let act = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            let go: Go = |ask, id, away| ask.put_old_back(id, away);
            this.send(true, go, window, cx);
        };
        Some(self.button("put-old-back", "Put the old one back", act, cx))
    }

    fn note(&self, cx: &Context<Self>) -> Option<Note> {
        let (text, detail, button): (&str, SharedString, Option<Button>) = match &self.answer {
            None if self.has_trouble => (
                "Jirst can't store what you typed last. It tries again",
                "Keep this open until it works.".into(),
                None,
            ),
            None => return None,
            Some(Answer::Conflict(_)) => (
                "Someone else changed the same part of this template",
                "Save yours over theirs, or throw yours away to keep theirs.".into(),
                Some(self.button("save-mine", "Save mine", Self::save_mine, cx)),
            ),
            Some(Answer::Different) => (
                "Confluence saved something else than you wrote. The list of templates shows it",
                "Throw this away to keep what Confluence made of it.".into(),
                self.old_back(cx),
            ),
            Some(Answer::Gone) => (
                "This template is gone from Confluence",
                "Someone deleted it, or you can't see it any more.".into(),
                Some(self.button(
                    "make-again",
                    "Make it again",
                    |this, window, cx| {
                        let go: Go = |ask, id, away| {
                            edits::make_again(id, away)?;
                            ask.save(id, away)
                        };
                        this.send(false, go, window, cx);
                    },
                    cx,
                )),
            ),
            Some(Answer::NoSpace) => (
                "The space of this template isn't in Jirst any more, so it can't be saved",
                "You can still copy the text.".into(),
                None,
            ),
            Some(Answer::HasFiles) => (
                "Confluence can't have pictures or files in a template. Take them out first",
                SharedString::default(),
                None,
            ),
            Some(Answer::Unsure) => (
                "Confluence didn't say whether it is saved. Save again in two minutes",
                "Jirst then looks first, so it isn't made twice.".into(),
                self.old_back(cx),
            ),
            Some(Answer::Failed(why)) => ("This isn't saved", why.clone(), self.old_back(cx)),
        };
        // The reason is all there is to say, so it isn't only in a tooltip.
        let text = match &self.answer {
            Some(Answer::Failed(why)) => format!("{text}. {why}").into(),
            _ => text.into(),
        };
        Some(Note {
            text,
            detail,
            is_problem: true,
            button,
        })
    }

    fn fields(&self, window: &Window, cx: &App) -> AnyElement {
        let field = |label: &'static str,
                     id: &'static str,
                     input: &Entity<InputState>,
                     why: Option<&SharedString>| {
            let said = match why {
                Some(why) => format!("{label}, {why}"),
                None => label.into(),
            };
            let is_focused = input.focus_handle(cx).is_focused(window);
            let input = Input::new(input).id(id).small().aria_label(said);
            let input = match why.is_some() {
                true => wrong(input, is_focused, cx).into_any_element(),
                false => input.into_any_element(),
            };
            v_flex()
                .flex_1()
                .min_w(px(200.))
                .gap_1()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(label),
                )
                .child(input)
                // Room for it, so nothing moves.
                .child(
                    div()
                        .min_h_5()
                        .children(why.map(|it| problem(it.clone(), cx))),
                )
        };
        h_flex()
            .flex_shrink_0()
            .flex_wrap()
            .items_start()
            .px_4()
            .pt_3()
            .gap_x_3()
            .border_b_1()
            .border_color(cx.roles().line)
            .child(field(
                "Name",
                "template-name-field",
                &self.name,
                self.bad_name.as_ref(),
            ))
            .child(field("Description", "template-about", &self.about, None))
            .child(field(
                "Labels",
                "template-labels",
                &self.labels,
                self.bad_labels.as_ref(),
            ))
            .into_any_element()
    }
}

impl Render for TemplateEdit {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let space = self.kept.as_ref().and_then(|it| it.space);
        let shell = self.shell.clone();
        let list = Button::new("to-templates")
            .small()
            .label("Templates")
            .on_click(move |_, window, cx| {
                let act = move |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                    shell.go(templates::screen(space), window, cx);
                };
                with_shell(&shell, act, window, cx);
            });
        let Some(kept) = self.kept.as_ref().filter(|_| !self.is_done) else {
            let text = "It was saved or thrown away. The list has the templates of Confluence.";
            let buttons = vec![list.into_any_element()];
            return message("no-template-draft", "Nothing to edit here", text, buttons);
        };
        let what = match kept.id.is_some() {
            true => format!("{}, for {}", name_of(kept), self.place),
            false => format!("New template for {}", self.place),
        };
        let is_saving = self.saving.is_some();
        let title = top_row(cx)
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name("template-place", what)),
            )
            .child(list.ghost())
            .child(
                self.button("throw-template", "Throw away", Self::throw_away, cx)
                    .ghost()
                    .icon(IconName::Trash),
            )
            .child(
                self.button("save-template", "Save template", Self::save, cx)
                    .primary()
                    .loading(is_saving),
            );
        let line = cx.roles().line;
        let form = self.form.as_ref().map(|(form, _)| {
            div()
                .flex_none()
                .w(macro_form::WIDTH)
                .h_full()
                .border_l_1()
                .border_color(line)
                .child(form.clone())
        });
        let body = div().flex_1().min_w_0().min_h_0().child(self.text.clone());
        v_flex()
            .id("edit-template-screen")
            .role(Role::Group)
            .aria_label("Template")
            .test_support()
            .size_full()
            .capture_action(cx.listener(|this, Do(command), window, cx| {
                if *command == Command::Save {
                    cx.stop_propagation();
                    this.save(window, cx);
                }
            }))
            .child(title)
            .child(self.fields(window, cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(body)
                    .children(form),
            )
            .children(notes_below(self.note(cx).into_iter().collect(), cx))
            .into_any_element()
    }
}

// What a variable asks, and the words of an instruction.

enum Part {
    Asks(Variable),
    Words(String),
}

const KINDS: [&str; 3] = [
    "Text on one line",
    "Text on several lines",
    "List to choose from",
];

struct PartForm {
    text: Entity<TextEditor>,
    at: Spot,
    came: Came,
    words: Entity<InputState>,
    /// Which of [`KINDS`]. `None` for an instruction.
    kind: Option<usize>,
    options: Entity<TextareaState>,
    problem: Option<SharedString>,
    is_done: bool,
    _typing: Subscription,
}

impl PartForm {
    fn open(
        text: &Entity<TextEditor>,
        (at, came): (Spot, Came),
        part: Part,
        window: &mut Window,
        cx: &mut Context<TemplateEdit>,
    ) {
        let (words, kind, options) = match part {
            Part::Words(words) => (words, None, Vec::new()),
            Part::Asks(it) => match it.kind {
                Kind::Line => (it.name, Some(0), Vec::new()),
                Kind::Lines => (it.name, Some(1), Vec::new()),
                Kind::Choice(options) => (it.name, Some(2), options),
            },
        };
        let title = match (kind.is_some(), came) {
            (true, Came::Before) => "Variable",
            (true, _) => "Add a variable",
            (false, Came::Before) => "Instruction",
            (false, _) => "Add an instruction",
        };
        let text = text.clone();
        let form = cx.new(|cx: &mut Context<PartForm>| {
            let words = cx.new(|cx| InputState::new(window, cx).default_value(words));
            let options = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(3, 8)
                    .default_value(options.join("\n"))
            });
            let typing = cx.subscribe_in(
                &words,
                window,
                |this: &mut Self, _, event, window, cx| match event {
                    InputEvent::Change if this.problem.take().is_some() => cx.notify(),
                    InputEvent::PressEnter { .. } => this.done(window, cx),
                    _ => {}
                },
            );
            PartForm {
                text,
                at,
                came,
                words,
                kind,
                options,
                problem: None,
                is_done: false,
                _typing: typing,
            }
        });
        let first = form.read(cx).words.clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            let closing = form.clone();
            dialog
                .bg(cx.roles().menu)
                .title(title)
                .entrance(DialogEntrance::None)
                // A click next to it would throw away what someone typed.
                .overlay_closable(false)
                .on_ok(|_, _, _| false)
                .on_close(move |_, window, cx| {
                    // Someone who doesn't want it after all has the text as it was.
                    let closing = closing.clone();
                    window.defer(cx, move |window, cx| {
                        closing.update(cx, |it, cx| it.closed(window, cx));
                    });
                })
                .w(px(440.))
                .child(form.clone())
        });
        window.defer(cx, move |window, cx| {
            first.focus_handle(cx).focus(window, cx);
            first.update(cx, |it, cx| it.select_all(window, cx));
        });
    }

    fn closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.is_done, true) {
            let (at, came) = (self.at, self.came);
            self.text
                .update(cx, |it, cx| it.take_back(at, came, window, cx));
        }
        self.text.focus_handle(cx).focus(window, cx);
    }

    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let words = self.words.read(cx).value().trim().to_string();
        if words.is_empty() {
            self.problem = Some(match self.kind {
                Some(_) => "Give this variable a name first".into(),
                None => "Write the instruction first".into(),
            });
            self.words.focus_handle(cx).focus(window, cx);
            return cx.notify();
        }
        let at = self.at;
        match self.kind {
            None => self.text.update(cx, |it, cx| {
                it.replace_atom(at, Inline::Placeholder(words), window, cx);
            }),
            Some(kind) => {
                let options = self.options.read(cx).value();
                let options = options.lines().map(str::trim).filter(|it| !it.is_empty());
                let options: Vec<String> = options.map(String::from).collect();
                let kind = match kind {
                    0 => Kind::Line,
                    1 => Kind::Lines,
                    _ if options.is_empty() => {
                        self.problem =
                            Some("Write what there is to choose, one on each line".into());
                        self.options.focus_handle(cx).focus(window, cx);
                        return cx.notify();
                    }
                    _ => Kind::Choice(options),
                };
                let parameters: Value = variable(&words, &kind)["parameters"].take();
                let goes_on = self.came != Came::Before;
                self.text.update(cx, |it, cx| {
                    it.set_macro(at, parameters, goes_on, window, cx)
                });
            }
        }
        self.is_done = true;
        window.close_dialog(cx);
        self.text.focus_handle(cx).focus(window, cx);
    }
}

impl EventEmitter<()> for PartForm {}

impl Render for PartForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let label = |text: &'static str| {
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
        };
        let (what, about) = match self.kind {
            Some(_) => (
                "Name",
                "Jirst and Confluence ask for it when someone starts a page from this template. \
                 The answer goes in every place with this name.",
            ),
            None => (
                "What to write here",
                "It shows in a new page, and goes away when someone types there.",
            ),
        };
        let is_focused = self.words.focus_handle(cx).is_focused(window);
        let words = Input::new(&self.words).id("part-words").aria_label(what);
        let is_wrong = self.problem.is_some() && self.words.read(cx).value().trim().is_empty();
        let words = match is_wrong {
            true => wrong(words, is_focused, cx).into_any_element(),
            false => words.into_any_element(),
        };
        let weak = cx.weak_entity();
        let kind = self.kind.map(|now| {
            let kind = Button::new("variable-kind")
                .label(KINDS[now])
                .dropdown_caret(true)
                .accessibility_label(format!("Kind of answer: {}", KINDS[now]))
                .dropdown_menu(move |menu, _, _| {
                    KINDS.into_iter().enumerate().fold(menu, |menu, (at, it)| {
                        let weak = weak.clone();
                        let item = PopupMenuItem::new(it).checked(at == now);
                        menu.item(item.on_click(move |_, _, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                (this.kind, this.problem) = (Some(at), None);
                                cx.notify();
                            });
                        }))
                    })
                });
            v_flex().gap_1().child(label("Kind of answer")).child(kind)
        });
        let options = (self.kind == Some(2)).then(|| {
            let options = Textarea::new(&self.options).aria_label("What there is to choose");
            v_flex()
                .gap_1()
                .child(label("What there is to choose, one on each line"))
                .child(options)
        });
        let sure = match self.came {
            Came::Before => "Done",
            _ => "Add",
        };
        v_flex()
            .gap_3()
            .child(v_flex().gap_1().child(label(what)).child(words))
            .children(kind)
            .children(options)
            // Room for it, so nothing moves.
            .child(
                div()
                    .min_h_5()
                    .children(self.problem.clone().map(|it| problem(it, cx))),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.roles().text_muted)
                    .child(about),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(Button::new("cancel-part").ghost().label("Cancel").on_click(
                        cx.listener(|this, _, window, cx| {
                            window.close_dialog(cx);
                            this.closed(window, cx);
                        }),
                    ))
                    .child(
                        Button::new("part-done")
                            .primary()
                            .label(sure)
                            .on_click(cx.listener(|this, _, window, cx| this.done(window, cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::labels_in;

    #[test]
    fn labels_of_a_template() {
        let (all, why) = labels_in(" Plan, b  plan ");
        assert_eq!(all, ["plan", "b"]);
        assert!(why.is_none());
        // Until someone saves it is only what was typed.
        let (all, why) = labels_in("plan a!");
        assert_eq!(all, ["plan", "a!"]);
        assert!(why.is_some_and(|it| it.contains('!')));
        assert!(labels_in("  ").0.is_empty());
    }
}
