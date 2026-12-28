//! The labels of a page: a list with what the space and the site use, to put on and take off.

use std::rc::Rc;

use gpui_kit::{App, Context, Window, assets::IconName};
use jirst_core::wiki::{edits::label, find};

use super::{
    actions::plainly,
    copy::WikiCopy,
    finder::FinderEvent,
    pick::{self, Choice, Found, Look, Source},
};
use crate::shell::Shell;

/// More of what others use doesn't help anyone.
const MOST: usize = 100;

fn labels_of(copy: &WikiCopy, id: u64) -> Option<Vec<String>> {
    let content = copy.read(|store| store.content(id)).ok()???;
    Some(content.extras?.labels)
}

/// The words for a list of labels.
pub struct Words {
    unknown: &'static str,
    new: &'static str,
    empty: &'static str,
}

pub const OF_PAGE: Words = Words {
    unknown: "Jirst doesn't know the labels of this page yet",
    new: "New label",
    empty: "Type a label to add it",
};

/// On a space a label is a category.
pub const OF_SPACE: Words = Words {
    unknown: "Jirst doesn't know the categories of this space yet",
    new: "New category",
    empty: "Type a category to add it",
};

/// Those of the page first, then a new one, then what this space uses most, then the site.
pub fn found(typed: &str, own: Option<Vec<String>>, used: &[String], words: &Words) -> Found {
    let Some(own) = own else {
        return Found {
            all: Vec::new(),
            note: Some(words.unknown.into()),
        };
    };
    let (typed, mut note) = match label(typed) {
        Ok(typed) => (typed, None),
        // It is still being typed, and what is found can help.
        Err(why) => (String::new(), Some(why.to_string().into())),
    };
    let choice = |name: &String, is_on: bool, hint: Option<&'static str>| Choice {
        id: name.clone(),
        name: name.clone().into(),
        hint: hint.map(Into::into),
        look: Look::Icon(IconName::Tag),
        is_on,
    };
    let fits = |it: &&String| it.contains(&typed);
    let mut all: Vec<Choice> = own
        .iter()
        .filter(fits)
        .map(|it| choice(it, true, None))
        .collect();
    let is_there = own.contains(&typed) || used.contains(&typed);
    let others = used.iter().filter(|it| !own.contains(it)).filter(fits);
    let mut others: Vec<Choice> = others
        .map(|it| choice(it, false, None))
        .take(MOST)
        .collect();
    // Exactly what someone typed comes first.
    others.sort_by_key(|it| it.id != typed);
    if !typed.is_empty() && !is_there {
        all.push(choice(&typed, false, Some(words.new)));
    }
    all.extend(others);
    if all.is_empty() && note.is_none() {
        note = Some(words.empty.into());
    }
    Found { all, note }
}

pub fn open(shell: &mut Shell, id: u64, window: &mut Window, cx: &mut Context<Shell>) {
    let Some(target) = shell.target(id) else {
        return;
    };
    let finder = shell.wiki.finder.clone();
    finder.update(cx, |it, cx| it.start(cx));
    let (copy, space) = (shell.wiki.copy.clone(), target.content.space);
    // Counting goes through all content, so not for every letter.
    let used: Rc<std::cell::RefCell<Vec<String>>> = Rc::default();
    let count = {
        let (used, finder) = (used.clone(), finder.clone());
        move |cx: &App| {
            let Some(known) = finder.read(cx).known().cloned() else {
                return;
            };
            let mut all: Vec<String> = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for of in [Some(space), None] {
                let some = find::related(&known, of, &[]).into_iter().map(|it| it.0);
                all.extend(some.filter(|it| seen.insert(it.clone())));
            }
            *used.borrow_mut() = all;
        }
    };
    count(cx);
    let list_later: Rc<std::cell::OnceCell<pick::PickList>> = Rc::default();
    let (weak, later) = (cx.weak_entity(), list_later.clone());
    let source = Source {
        hint: "Search, or type a new label",
        label: "Labels".into(),
        known: Rc::new(move |typed, _| {
            found(typed, labels_of(&copy, id), &used.borrow(), &OF_PAGE)
        }),
        ask: None,
        stays: true,
        choose: Rc::new(move |it, _, cx| {
            let later = later.clone();
            let _ = weak.update(cx, |shell, cx| {
                let act = move |store: &mut jirst_core::wiki::Store, now| {
                    let name = [&*it.id];
                    let (add, remove): (&[&str], &[&str]) = match it.is_on {
                        true => (&[], &name),
                        false => (&name, &[]),
                    };
                    plainly(store.set_labels(id, add, remove, now))
                };
                let changing = shell.change_around(id, act, cx);
                cx.spawn(async move |shell, cx| {
                    let done = changing.await;
                    let _ = shell.update(cx, |shell, cx| {
                        if let Err(why) = &done {
                            shell.say_not_changed(why, cx);
                        }
                        if let Some(list) = later.get() {
                            pick::refresh(list, cx);
                        }
                    });
                })
                .detach();
            });
        }),
    };
    let list = pick::open("Labels", source, window, cx);
    let _ = list_later.set(list.clone());
    let weak_list = list.downgrade();
    let following = cx.subscribe(&finder, move |_, _, _: &FinderEvent, cx| {
        count(cx);
        if let Some(list) = weak_list.upgrade() {
            // It can be what changed this.
            cx.defer(move |cx| pick::refresh(&list, cx));
        }
    });
    list.update(cx, |_, cx| {
        cx.on_release(move |_, _| drop(following)).detach();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_text_finds() {
        let names = |typed: &str| {
            let own = Some(vec!["vat".to_string()]);
            let used = ["vat", "rates", "old-rates"].map(String::from);
            let found = found(typed, own, &used, &OF_PAGE);
            let all = found.all.into_iter();
            let all: Vec<_> = all.map(|it| (it.id, it.is_on, it.hint.is_some())).collect();
            (all, found.note.map(|it| it.to_string()))
        };
        let row = |name: &str, on, new| (name.to_string(), on, new);
        assert_eq!(
            names("").0,
            [
                row("vat", true, false),
                row("rates", false, false),
                row("old-rates", false, false)
            ]
        );
        // As Confluence will write it, and nothing new when it is there.
        assert_eq!(names("Old Rates").0, [row("old-rates", false, false)]);
        assert_eq!(
            names("rate").0[0],
            row("rate", false, true),
            "a new one first"
        );
        assert!(names("a,b").1.unwrap().contains(','));
        let unknown = found("x", None, &[], &OF_PAGE);
        assert!(unknown.all.is_empty() && unknown.note.is_some());
    }
}
