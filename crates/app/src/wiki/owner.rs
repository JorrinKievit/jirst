//! Who has a page and how secret it is, and finding someone for the dialogs around a page.

use std::{cell::RefCell, rc::Rc, sync::Arc};

use gpui_kit::{App, AppContext, Context, SharedString, Window, assets::IconName};
use jirst_core::wiki::{
    Asked, Kind,
    calls::{classification::Level, people::FORMER},
};

use super::{
    actions::{PUBLISH_FIRST, Target, ask, plainly},
    copy::WikiCopy,
    pick::{self, Choice, Found, Look, Source},
};
use crate::shell::Shell;

/// More of the people that Jirst knows doesn't fit in a list that someone reads.
const MOST: usize = 50;

/// Those that Jirst saw, by the words of their name.
fn known(copy: &WikiCopy, typed: &str) -> Found {
    let Ok(all) = copy.read(|store| store.people()) else {
        return Found {
            all: Vec::new(),
            note: Some("Jirst can't read who it knows now".into()),
        };
    };
    let words = format!(" {}", typed.to_lowercase());
    let mut all = all.unwrap_or_default();
    all.retain(|(_, name)| name != FORMER && format!(" {}", name.to_lowercase()).contains(&words));
    all.sort_by_cached_key(|it| it.1.to_lowercase());
    all.truncate(MOST);
    let all = all.into_iter().map(|(id, name)| Choice {
        id: id.clone(),
        name: name.into(),
        hint: None,
        look: Look::Person(id),
        is_on: false,
    });
    Found {
        all: all.collect(),
        note: None,
    }
}

/// People, and groups too when they fit there.
pub fn people(
    shell: &Shell,
    label: &'static str,
    with_groups: bool,
    stays: bool,
    choose: impl Fn(Choice, &mut Window, &mut App) + 'static,
) -> Source {
    let copy = shell.wiki.copy.clone();
    let questions = shell.editing.questions.clone();
    let ask = move |typed: &str| -> Result<Vec<Choice>, SharedString> {
        if typed.is_empty() {
            return Ok(Vec::new());
        }
        let no = "No connection, so these are only people that Jirst knows";
        let questions = questions.as_ref().ok_or(no)?;
        let say = |why: jirst_core::api::ApiError| match why {
            jirst_core::api::ApiError::Offline => SharedString::from(no),
            why => format!("Can't look for more: {why}").into(),
        };
        let people = questions.people_on_site(typed).map_err(say)?;
        let mut all: Vec<Choice> = people
            .into_iter()
            .map(|it| Choice {
                id: it.id.clone(),
                name: it.name.into(),
                hint: it.email.map(Into::into),
                look: Look::Person(it.id),
                is_on: false,
            })
            .collect();
        if with_groups {
            let groups = questions.groups(typed).map_err(say)?;
            all.extend(groups.into_iter().map(|it| Choice {
                id: it.id.to_string(),
                name: it.name.to_string().into(),
                hint: Some("Group".into()),
                look: Look::Icon(IconName::Users),
                is_on: false,
            }));
        }
        Ok(all)
    };
    Source {
        hint: match with_groups {
            true => "Search people and groups",
            false => "Search people",
        },
        label: label.into(),
        known: Rc::new(move |typed, _| known(&copy, typed)),
        ask: Some(Arc::new(ask)),
        stays,
        choose: Rc::new(choose),
    }
}

pub const NO_WAY_BACK: &str = "Only the owner and administrators of the space can change the owner. \
     After this you may not be able to take it back.";

/// Why the owner can't change now.
pub fn no_new_owner(it: &Target) -> Option<&'static str> {
    match it.content.kind {
        Kind::Blog => Some("A blog post keeps its owner"),
        _ if it.is_home() => Some("The overview of a space keeps its owner"),
        _ if it.is_unpublished() => Some(PUBLISH_FIRST),
        _ => it.no_change(),
    }
}

pub fn no_new_level(it: &Target) -> Option<&'static str> {
    match it.is_unpublished() {
        true => Some(PUBLISH_FIRST),
        false => it.no_change(),
    }
}

pub fn open(shell: &mut Shell, id: u64, window: &mut Window, cx: &mut Context<Shell>) {
    let Some(target) = shell.target(id) else {
        return;
    };
    let (owner, title) = (target.content.owner, target.content.title);
    let weak = cx.weak_entity();
    let now = owner.iter().cloned().collect();
    let choose = move |it: Choice, window: &mut Window, cx: &mut App| {
        if Some(&it.id) == owner.as_ref() {
            return;
        }
        let (weak, person, name) = (weak.clone(), it.id, it.name.clone());
        let act = move |_: &mut Window, cx: &mut App| {
            let (person, name) = (person.clone(), name.clone());
            let _ = weak.update(cx, |shell, cx| {
                let act = move |store: &mut jirst_core::wiki::Store, now| {
                    plainly(store.set_owner(id, &person, now))
                };
                let changing = shell.change_around(id, act, cx);
                cx.spawn(async move |shell, cx| {
                    let done = changing.await;
                    let _ = shell.update(cx, |shell, cx| match done {
                        Ok(()) => shell.say(format!("{name} owns this page now"), cx),
                        Err(why) => shell.say_not_changed(&why, cx),
                    });
                })
                .detach();
            });
        };
        ask(
            format!("Make {} the owner of “{title}”?", it.name),
            NO_WAY_BACK,
            "Change owner",
            act,
            window,
            cx,
        );
    };
    let source = people(shell, "New owner", false, false, choose);
    let list = pick::open("Change owner", source, window, cx);
    pick::mark(&list, now, cx);
}

/// `None` until Confluence answered. The level of the page and all levels.
type Levels = Rc<RefCell<Option<Result<(Option<Level>, Vec<Level>), Asked>>>>;

const AS_SPACE: &str = "as the space";

fn levels(typed: &str, asked: &Levels) -> Found {
    let asked = asked.borrow();
    let note = |text: String| Found {
        all: Vec::new(),
        note: Some(text.into()),
    };
    let (now, all) = match asked.as_ref() {
        None => return note("Asking Confluence…".into()),
        Some(Err(why)) => return note(why.to_string()),
        Some(Ok((_, all))) if all.is_empty() => {
            return note(
                "This site has no classification levels. An administrator of the site can make \
                 them on the plan Enterprise."
                    .into(),
            );
        }
        Some(Ok(it)) => it,
    };
    let words = typed.to_lowercase();
    let mut rows: Vec<Choice> = all
        .iter()
        .filter(|it| it.name.to_lowercase().contains(&words))
        .map(|it| Choice {
            id: it.id.clone(),
            name: it.name.clone().into(),
            hint: Some(it.description.clone().into()).filter(|it: &SharedString| !it.is_empty()),
            look: Look::Icon(IconName::StickyNote),
            is_on: now.as_ref().is_some_and(|now| now.id == it.id),
        })
        .collect();
    if typed.is_empty() {
        rows.push(Choice {
            id: AS_SPACE.into(),
            name: "The level of the space".into(),
            hint: None,
            look: Look::Icon(IconName::X),
            is_on: false,
        });
    }
    Found {
        all: rows,
        note: None,
    }
}

pub fn classify(shell: &mut Shell, id: u64, window: &mut Window, cx: &mut Context<Shell>) {
    let Some(target) = shell.target(id) else {
        return;
    };
    let kind = target.content.kind;
    let asked = Levels::default();
    let (weak, known, now) = (cx.weak_entity(), asked.clone(), asked.clone());
    let source = Source {
        hint: "Search a level",
        label: "Classification".into(),
        known: Rc::new(move |typed, _| levels(typed, &known)),
        ask: None,
        stays: false,
        choose: Rc::new(move |it, _, cx| {
            let from = match now.borrow().as_ref() {
                Some(Ok((from, _))) => from.as_ref().map(|it| it.id.clone()),
                _ => return,
            };
            let to = (it.id != AS_SPACE).then_some(it.id);
            if from == to {
                return;
            }
            let said = match &to {
                Some(_) => format!("The classification is “{}” now", it.name),
                None => "The classification is that of the space now".into(),
            };
            let _ = weak.update(cx, |shell, cx| {
                shell.wiki.details.forget(id);
                let act = move |store: &mut jirst_core::wiki::Store, now| {
                    plainly(store.set_classification(id, from.as_deref(), to.as_deref(), now))
                };
                shell.change_content(id, Some(said), act, cx);
            });
        }),
    };
    let list = pick::open("Classification", source, window, cx);
    let around = shell.ask_around();
    let asking = cx.background_spawn(async move {
        let around = around.ok_or(Asked::Offline)?;
        let all = around.levels()?;
        let level = match around.level(kind, id) {
            Err(Asked::Gone) => None,
            level => Some(level?),
        };
        Ok((level, all))
    });
    let (copy, details) = (shell.wiki.copy.clone(), shell.wiki.details.clone());
    cx.spawn(async move |_, cx| {
        let mut answer = asking.await;
        cx.update(|cx| {
            // What waits is newer than what Confluence has.
            let waiting = copy.read(|store| store.classification(id));
            if let Ok((_, all)) = &answer {
                details.know_levels(all);
            }
            if let (Ok((level, all)), Ok(Some(Some(waiting)))) = (&mut answer, waiting) {
                *level = waiting.and_then(|id| all.iter().find(|it| it.id == id).cloned());
            }
            *asked.borrow_mut() = Some(answer);
            pick::refresh(&list, cx);
        });
    })
    .detach();
}
