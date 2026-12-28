//! Choosing the status of a page: those that the space suggests, your own, and a new one.

use std::{cell::RefCell, rc::Rc};

use gpui_kit::{App, AppContext, Context, SharedString, Window};
use jirst_core::{
    edits::is_new,
    wiki::{PageStatus, Store, calls::states::Choices},
};

use super::{
    actions::plainly,
    pick::{self, Choice, Found, Look, Source},
};
use crate::shell::Shell;

/// Those that Confluence offers for a new one.
const COLOURS: [(&str, &str); 5] = [
    ("Purple", "#998dd9"),
    ("Blue", "#2684ff"),
    ("Red", "#ff7452"),
    ("Yellow", "#ffc400"),
    ("Green", "#57d9a3"),
];
/// Confluence refuses a longer name.
const LONGEST: usize = 20;
const NONE: &str = "none";

/// `None` until Confluence answered.
type Asked = Rc<RefCell<Option<Result<Choices, SharedString>>>>;

fn choice(status: &PageStatus, now: Option<&PageStatus>, hint: Option<SharedString>) -> Choice {
    Choice {
        id: format!("{} {}", status.colour, status.name),
        name: status.name.clone().into(),
        hint,
        look: Look::Colour(status.colour.clone()),
        is_on: now == Some(status),
    }
}

fn found(typed: &str, now: Option<&PageStatus>, can_clear: bool, asked: &Asked) -> Found {
    let asked = asked.borrow();
    let mut note = match asked.as_ref() {
        None => Some("Asking Confluence…".into()),
        Some(Err(why)) => Some(why.clone()),
        Some(Ok(_)) => None,
    };
    let choices = asked.as_ref().and_then(|it| it.as_ref().ok());
    let offered = choices
        .into_iter()
        .flat_map(|it| it.suggested.iter().chain(&it.own));
    let mut all: Vec<PageStatus> = Vec::new();
    for it in now.into_iter().chain(offered) {
        if !all.contains(it) {
            all.push(it.clone());
        }
    }
    let words = typed.to_lowercase();
    let is_there = all.iter().any(|it| it.name.to_lowercase() == words);
    all.retain(|it| it.name.to_lowercase().contains(&words));
    let mut rows: Vec<Choice> = all.iter().map(|it| choice(it, now, None)).collect();
    if typed.is_empty() {
        rows.extend(can_clear.then(|| Choice {
            id: NONE.into(),
            name: "No status".into(),
            hint: None,
            look: Look::Icon(gpui_kit::assets::IconName::X),
            is_on: false,
        }));
    } else if typed.encode_utf16().count() > LONGEST {
        note = Some(format!("A status has at most {LONGEST} letters").into());
    } else if !is_there {
        rows.extend(COLOURS.map(|(colour, code)| {
            let status = PageStatus {
                name: typed.into(),
                colour: code.into(),
            };
            choice(&status, now, Some(format!("New, {colour}").into()))
        }));
    }
    Found { all: rows, note }
}

pub fn open(shell: &mut Shell, id: u64, window: &mut Window, cx: &mut Context<Shell>) {
    let Some(target) = shell.target(id) else {
        return;
    };
    let now = target.content.extras.and_then(|it| it.status);
    // Confluence doesn't know a new page yet, and the overview has the same ones.
    let at = match is_new(id) {
        true => target.space.and_then(|it| it.home),
        false => Some(id),
    };
    let weak = cx.weak_entity();
    let choose = move |status: Option<PageStatus>, cx: &mut App| {
        let said = match &status {
            Some(status) => format!("The status is “{}” now", status.name),
            None => "Removed the status".into(),
        };
        let _ = weak.update(cx, |shell, cx| {
            let act =
                move |store: &mut Store, now| plainly(store.set_status(id, status.as_ref(), now));
            shell.change_content(id, Some(said), act, cx);
        });
    };
    self::choose(
        shell,
        "Page status".into(),
        Now::One(now),
        at,
        choose,
        window,
        cx,
    );
}

/// What it is about.
pub enum Now {
    /// The status that this one has.
    One(Option<PageStatus>),
    /// Each can have another one.
    Several,
}

/// Has someone choose a status, or none. Confluence says at `at` which there are.
pub fn choose(
    shell: &mut Shell,
    title: String,
    now: Now,
    at: Option<u64>,
    choose: impl Fn(Option<PageStatus>, &mut App) + 'static,
    window: &mut Window,
    cx: &mut Context<Shell>,
) {
    let asked = Asked::default();
    let known = asked.clone();
    let (current, can_clear) = match now {
        Now::One(now) => (now.clone(), now.is_some()),
        Now::Several => (None, true),
    };
    let source = Source {
        hint: "Search, or type a new one",
        label: "Page status".into(),
        known: Rc::new(move |typed, _| found(typed, current.as_ref(), can_clear, &known)),
        ask: None,
        stays: false,
        choose: Rc::new(move |it, _, cx| {
            let status = match it.look {
                Look::Colour(colour) => Some(PageStatus {
                    name: it.name.to_string(),
                    colour,
                }),
                _ => None,
            };
            choose(status, cx);
        }),
    };
    let around = shell.ask_around();
    let list = pick::open(title, source, window, cx);
    let asking = cx.background_spawn(async move {
        let no = "No connection, so these aren't all of them";
        let (Some(around), Some(at)) = (around, at) else {
            return Err(SharedString::from(no));
        };
        let answer = around.states(at);
        answer.map_err(|why| format!("{why}. These aren't all of them").into())
    });
    cx.spawn(async move |_, cx| {
        let answer = asking.await;
        cx.update(|cx| {
            *asked.borrow_mut() = Some(answer);
            pick::refresh(&list, cx);
        });
    })
    .detach();
}
