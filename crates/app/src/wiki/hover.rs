//! The card about content that shows when the pointer rests on it, and the setting to turn it off.

use std::time::Duration;

use chrono::{DateTime, Utc};
use gpui_kit::{
    AnyElement, App, Context, FontWeight, IntoElement, Role,
    base::TestSupportExt,
    component::{Icon, Sizable, ThemeStyled, button::Button, h_flex, switch::Switch, v_flex},
    div,
    prelude::*,
    px,
};
use jirst_core::{
    store::StoreError,
    wiki::{Content, Life, Store},
};

use crate::{
    panel::{time_text, when},
    settings::{Settings, group},
    shell::LocalCopy,
    theme::ActiveRoles,
    ui::person,
    wiki::{
        links::look_of,
        profile::{Tab, named},
    },
};

/// How long the pointer rests before the card comes.
pub const AFTER: Duration = Duration::from_millis(500);
/// Time to get from what it is about to the card itself.
pub const STAYS: Duration = Duration::from_millis(200);
/// The setting that turns them off, for all of Confluence.
const OFF: &str = "app.confluence.cards_off";

pub fn is_on(copy: &LocalCopy) -> bool {
    let store = copy.store.borrow();
    let off = store.as_ref().and_then(|it| it.setting(OFF).ok().flatten());
    off.as_deref() != Some("true")
}

/// Someone, by their account id and the name that goes with it, if Jirst knows that.
type Someone = (String, Option<String>);

/// What the card says.
#[derive(Clone)]
pub struct About {
    content: Content,
    changed_by: Option<Someone>,
    owner: Option<Someone>,
}

impl About {
    pub fn id(&self) -> u64 {
        self.content.id
    }

    /// `None` when Jirst doesn't know yet, and for what Confluence doesn't have.
    pub fn is_starred(&self) -> Option<bool> {
        let extras = self.content.extras.as_ref();
        let extras = extras.filter(|_| self.content.status == Life::Current);
        extras.map(|it| it.starred)
    }

    pub fn title(&self) -> &str {
        &self.content.title
    }

    pub fn read(store: &Store, id: u64) -> Result<Option<About>, StoreError> {
        let Some(content) = store.content(id)? else {
            return Ok(None);
        };
        let someone = |id: &Option<String>| -> Result<Option<Someone>, StoreError> {
            let Some(id) = id else { return Ok(None) };
            Ok(Some((id.clone(), store.person(id)?)))
        };
        Ok(Some(About {
            changed_by: someone(&content.changed_by)?,
            owner: someone(&content.owner)?,
            content,
        }))
    }

    /// The lines below the title, with who each is about.
    fn lines(&self, now: DateTime<Utc>) -> Vec<(String, Option<Someone>)> {
        let by = |someone: &Option<Someone>| {
            let name = someone.as_ref().and_then(|it| it.1.as_deref());
            name.map(|name| format!(" by {name}")).unwrap_or_default()
        };
        let changed = self.content.changed().map(|at| {
            let text = format!("Updated {}{}", when(at, now), by(&self.changed_by));
            (text, self.changed_by.clone())
        });
        let owner = self.owner.clone().and_then(|owner| {
            let text = format!("Owned by {}", owner.1.as_ref()?);
            Some((text, Some(owner)))
        });
        changed.into_iter().chain(owner).collect()
    }
}

/// The card itself, without its place, with its buttons.
pub fn card(about: &About, buttons: Vec<Button>, cx: &App) -> impl IntoElement + use<> {
    let roles = cx.roles();
    let content = &about.content;
    let (icon, kind) = look_of(content.kind, content.live);
    let title = match content.title.trim() {
        "" => "Untitled".to_string(),
        title => title.to_string(),
    };
    let lines = about.lines(Utc::now());
    let mut label = vec![title.clone(), kind.to_string()];
    label.extend(lines.iter().map(|it| it.0.clone()));
    let lines = lines.into_iter().enumerate().map(|(at, (text, who))| {
        let (id, name) = who.unzip();
        let name = name.flatten();
        let line = h_flex()
            .gap_2()
            .child(
                person(name.clone().map(Into::into), cx)
                    .of(id.clone())
                    .tiny(),
            )
            .child(div().min_w_0().line_clamp(2).child(text));
        let name = name.unwrap_or_else(|| "Someone".into());
        named(
            ("card-person", at),
            id.as_deref(),
            &name,
            Tab::Not,
            line,
            cx,
        )
    });
    let exact = content.changed().map(time_text);
    v_flex()
        .id("content-card")
        .role(Role::Group)
        .aria_label(label.join(", "))
        .test_support()
        .popover_style(cx)
        .w(px(280.))
        .p_3()
        .gap_2()
        .text_sm()
        .child(
            h_flex()
                .gap_1p5()
                .text_xs()
                .text_color(roles.text_muted)
                .child(Icon::new(icon).xsmall())
                .child(kind),
        )
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .line_clamp(3)
                .text_ellipsis()
                .child(title),
        )
        .children(lines)
        .children(exact.map(|it| div().text_xs().text_color(roles.text_muted).child(it)))
        .when(!buttons.is_empty(), |it| {
            it.child(h_flex().justify_between().children(buttons))
        })
}

impl Settings {
    /// `None` without a Confluence.
    pub(crate) fn of_confluence(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shell = self.shell.upgrade()?;
        let shell = shell.read(cx);
        if !shell.has_confluence() {
            return None;
        }
        let cards = Switch::new("content-cards")
            .label("Show a card when you point at content or a name")
            .checked(is_on(&shell.copy))
            .on_change(cx.listener(|this, is_on: &bool, _, cx| {
                let off = (!is_on).to_string();
                let _ = this.shell.update(cx, |shell, cx| {
                    shell.set(OFF, &off, cx);
                    let people = &shell.wiki.people;
                    people.update(cx, |people, _| people.has_cards = *is_on);
                    if let Some(tree) = &shell.wiki.tree {
                        tree.update(cx, |tree, cx| tree.show_cards(*is_on, cx));
                    }
                });
            }));
        let related = self.related_switch(&shell.copy.clone(), cx);
        let group = group("Confluence", cx).child(cards).child(related);
        Some(group.into_any_element())
    }
}
