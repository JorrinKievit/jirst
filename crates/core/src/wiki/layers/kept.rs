//! What Confluence really stored of a text that was sent.

use std::{collections::HashMap, time::Instant};

use serde_json::{Value, json};

use super::Text;
use crate::{
    adf::{
        content, kind, same,
        same::{is_text, join, normal},
    },
    wiki::merge::{
        marks::{Key, Unit, align, deadline, is_comment, keys, marks, units},
        tree::{Node, Shape, copy_field, invert, norm, pair},
    },
};

/// How the version that a publish made was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// The request had an answer, so only Confluence can have changed something in it.
    Came,
    /// The answer got lost, and this version has the same blocks and words. Another look can then
    /// be of this person in the browser, while the request never arrived.
    Lost,
    /// A live doc, where the words of others come back in the same version. Every change of mine
    /// was looked up in it before.
    Live,
}

/// What arrived of `sent`, written on `fetched`, in the version `made`. What isn't in it still
/// counts as a change of mine.
pub fn kept(fetched: &Text, sent: &Text, made: &Text, answer: Answer) -> Text {
    if answer == Answer::Live {
        return sent.clone();
    }
    let kept = Kept {
        is_lost: answer == Answer::Lost,
        until: deadline(),
    };
    let title = kept.rule(Some(&fetched.title), Some(&sent.title), Some(&made.title));
    let norms = [fetched, sent, made].map(|it| norm(&it.doc));
    let [old, new, other] = [(fetched, 0), (sent, 1), (made, 2)].map(|(it, n)| {
        let node = Node {
            raw: &it.doc,
            norm: &norms[n],
        };
        node.children().unwrap_or_default()
    });
    let mut doc = sent.doc.clone();
    doc["content"] = kept.list(&old, &new, &other, false).into();
    Text {
        title: title.cloned().unwrap_or_default(),
        // Then it is exactly what the layer above was written on.
        doc: if same(&doc, &sent.doc) {
            sent.doc.clone()
        } else {
            doc
        },
        version: None,
    }
}

struct Kept {
    is_lost: bool,
    until: Instant,
}

impl Kept {
    /// One value that isn't a node: a title, an attribute or a mark.
    fn rule<T: PartialEq>(&self, old: Option<T>, new: Option<T>, made: Option<T>) -> Option<T> {
        match self.takes(&old, &new, &made) {
            From::Sent => new,
            From::Fetched => old,
            From::Made => made,
            From::Nowhere => None,
        }
    }

    fn takes<T: PartialEq>(&self, old: &Option<T>, new: &Option<T>, made: &Option<T>) -> From {
        if new == old || new == made {
            From::Sent
        } else if made.is_none() {
            From::Nowhere
        } else if self.is_lost {
            From::Fetched
        } else {
            From::Made
        }
    }

    /// Blocks that stand next to each other, in the order of what was sent: a version after a lost
    /// answer only counts as mine with that order.
    fn list(&self, old: &[Node], new: &[Node], made: &[Node], by_place: bool) -> Vec<Value> {
        let from_old = invert(&pair(old, new, by_place), new.len());
        let to_made = pair(new, made, by_place);
        let old_to_made = pair(old, made, by_place);
        let from_new = invert(&to_made, made.len());
        let made_from_old = invert(&old_to_made, made.len());

        // What was fetched and what is in `made` without being in what was sent, each behind the
        // block that it follows there.
        let mut behind: HashMap<Option<usize>, Vec<Value>> = HashMap::new();
        let mut last = None;
        for (at, node) in made.iter().enumerate() {
            if from_new[at].is_some() {
                last = from_new[at];
                continue;
            }
            match made_from_old[at].filter(|it| !from_old.contains(&Some(*it))) {
                // I removed it, and it's still there.
                Some(was) => {
                    let still = if self.is_lost { old[was].raw } else { node.raw };
                    behind.entry(last).or_default().push(still.clone());
                }
                None => {
                    // It stands where something of mine went: Confluence made that into this.
                    let next = last.map_or(0, |it| it + 1);
                    let mut gone = (next..new.len()).take_while(|it| to_made[*it].is_none());
                    let is_instead =
                        gone.any(|it| from_old[it].is_none_or(|was| old[was] != new[it]));
                    if is_instead && !self.is_lost {
                        behind.entry(last).or_default().push(node.raw.clone());
                    }
                }
            }
        }

        let mut out = behind.remove(&None).unwrap_or_default();
        for (at, node) in new.iter().enumerate() {
            let was = from_old[at].map(|it| old[it]);
            let made = to_made[at].map(|it| made[it]);
            if was == Some(*node) || made == Some(*node) {
                out.push(node.raw.clone());
            } else if let Some(made) = made {
                out.extend(self.node(was, *node, made));
            }
            out.extend(behind.remove(&Some(at)).into_iter().flatten());
        }
        out
    }

    /// A block that I changed, and that isn't in `made` as it was sent.
    fn node(&self, old: Option<Node>, new: Node, made: Node) -> Option<Value> {
        let instead = || {
            let node = if self.is_lost { old } else { Some(made) };
            node.map(|it| it.raw.clone())
        };
        if !new.is_like(made) {
            return instead();
        }
        let old_like = old.filter(|it| it.is_like(new));
        let mut out = new.raw.clone();
        let was = old_like.map(Node::fields).unwrap_or_default();
        let (now, is) = (new.fields(), made.fields());
        for name in now.keys().chain(is.keys()).chain(was.keys()) {
            let from = match self.takes(&was.get(name), &now.get(name), &is.get(name)) {
                From::Sent => continue,
                From::Fetched => old_like.map_or(&Value::Null, |it| it.raw),
                From::Made => made.raw,
                From::Nowhere => &Value::Null,
            };
            copy_field(&mut out, *name, from);
        }
        match (new.shape(), made.shape()) {
            (Shape::Line, Shape::Line) => {
                let line = self.line(old_like.map(|it| it.raw), new.raw, made.raw);
                out["content"] = line.into();
            }
            (Shape::Holder(new), Shape::Holder(made)) => {
                let old = old_like.and_then(Node::children).unwrap_or_default();
                let holder = kind(&out);
                let by_place = ["table", "tableRow", "layoutSection"].contains(&holder);
                out["content"] = self.list(&old, &new, &made, by_place).into();
            }
            _ => return instead(),
        }
        Some(out)
    }

    /// The words of a line, each with its own marks.
    fn line(&self, old: Option<&Value>, new: &Value, made: &Value) -> Vec<Value> {
        let old = old.map(inner_units).unwrap_or_default();
        let (new, made) = (inner_units(new), inner_units(made));
        let (old_keys, new_keys, made_keys) = (keys(&old), keys(&new), keys(&made));
        let to_made = align(&new_keys, &made_keys, self.until);
        let from_new = invert(&to_made, made.len());
        let from_old = invert(&align(&old_keys, &new_keys, self.until), new.len());
        let made_from_old = invert(&align(&old_keys, &made_keys, self.until), made.len());

        let mut looks = Looks::default();
        let mut out = Vec::new();
        // What is only in `made`, behind the unit that it follows.
        let extra = |last: Option<usize>, out: &mut Vec<Value>| {
            let start = last.map_or(0, |it| it + 1);
            for at in (start..made.len()).take_while(|it| from_new[*it].is_none()) {
                let was = made_from_old[at].filter(|it| !from_old.contains(&Some(*it)));
                match (self.is_lost, was) {
                    (false, _) => out.push(as_node(&made[at], None)),
                    (true, Some(was)) => out.push(as_node(&old[was], None)),
                    (true, None) => {}
                }
            }
        };
        extra(None, &mut out);
        for (at, unit) in new.iter().enumerate() {
            let was = from_old[at].map(|it| looks.of(&old[it]));
            let Some(place) = to_made[at] else {
                // Not in `made`. When I didn't change it, that is someone else's or Confluence's.
                if was.is_some() {
                    out.push(as_node(unit, None));
                }
                continue;
            };
            let (now, is) = (looks.of(unit), looks.of(&made[place]));
            let look = if was == Some(now) || now == is {
                None
            } else {
                Some(self.look(was, now, is, &looks))
            };
            out.push(as_node(unit, look));
            extra(Some(place), &mut out);
        }
        join(out)
    }

    /// Mark by mark. Comments stay: when one isn't in `made`, someone deleted it.
    fn look(&self, old: Option<usize>, new: usize, made: usize, looks: &Looks) -> Vec<Value> {
        let all = |at: usize| looks.all[at].iter();
        let kinds = |at: usize| all(at).map(kind);
        let mut names: Vec<_> = kinds(new)
            .chain(kinds(made))
            .chain(old.into_iter().flat_map(kinds))
            .collect();
        names.sort_unstable();
        names.dedup();
        let mark = |at: usize, name: &str| all(at).find(|it| kind(it) == name);
        let marks = names.into_iter().filter_map(|name| {
            self.rule(
                old.and_then(|it| mark(it, name)),
                mark(new, name),
                mark(made, name),
            )
        });
        marks.cloned().collect()
    }
}

#[derive(Clone, Copy)]
enum From {
    Sent,
    Fetched,
    Made,
    Nowhere,
}

/// The marks of units without comments, once each, because thousands of letters share a few.
#[derive(Default)]
struct Looks {
    all: Vec<Vec<Value>>,
    /// By the marks as they are in a text.
    known: HashMap<Value, usize>,
}

impl Looks {
    fn of(&mut self, unit: &Unit) -> usize {
        let raw = &unit.node["marks"];
        if let Some(at) = self.known.get(raw) {
            return *at;
        }
        let marks = marks(unit.node).iter().filter(|it| !is_comment(it));
        let compared = normal(&json!({ "marks": marks.collect::<Vec<_>>() }));
        let marks = compared["marks"].as_array().cloned().unwrap_or_default();
        let at = self.all.iter().position(|it| *it == marks);
        let at = at.unwrap_or_else(|| {
            self.all.push(marks);
            self.all.len() - 1
        });
        self.known.insert(raw.clone(), at);
        at
    }
}

/// The units of a line without its own edges.
fn inner_units(line: &Value) -> Vec<Unit<'_>> {
    content(line).iter().flat_map(units).collect()
}

/// A unit as a node, with another look if there is one.
fn as_node(unit: &Unit, look: Option<Vec<Value>>) -> Value {
    let mut node = unit.node.clone();
    if is_text(&node)
        && let Key::Char(letter) = unit.key
    {
        node["text"] = letter.to_string().into();
    }
    if let Some(mut look) = look {
        look.extend(marks(unit.node).iter().filter(|it| is_comment(it)).cloned());
        match look.is_empty() {
            true => drop(node.as_object_mut().map(|it| it.remove("marks"))),
            false => node["marks"] = look.into(),
        }
    }
    node
}
