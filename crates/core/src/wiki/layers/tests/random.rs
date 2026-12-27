//! Random orders of everything that can happen to one page, with the rules for publishing of plan
//! 40, task 14, as far as they are about the layers. Every block starts with a word of its own.

use std::{
    collections::{HashMap, HashSet},
    sync::atomic::{AtomicBool, Ordering::Relaxed},
};

use super::*;
use crate::{
    adf::content,
    wiki::merge::{Both, marks::marks, tests::Random},
};

/// Mistakes that this has to find.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mistake {
    /// The newest version counts as the one that the request made.
    MadeIsNewest,
    /// After a lost answer a version of mine with less in it counts too.
    MadeHasLess,
    /// What Confluence dropped counts as arrived.
    DroppedIsForgotten,
    /// The editor keeps its steps when its text changed.
    UndoStays,
    /// Each layer goes onto the site instead of onto the layer below.
    AllOnTheSite,
    /// A publish can go from below a conflict.
    TakesOutAlways,
    /// The rule for pages in a live doc.
    LiveAsPage,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Who {
    Kim,
    /// Me in the browser.
    Elsewhere,
    /// A request of this Jirst.
    Jirst,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Publish,
    /// With its number.
    Restrict(usize),
}

struct Open {
    on: Text,
    text: Text,
    back: Vec<Text>,
}

struct Sending {
    fetched: Text,
    sent: Text,
    /// The version that it was based on.
    from: usize,
    state: Sent,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sent {
    New,
    /// It made this version, and the answer is on its way.
    Answered(usize),
    Lost,
}

/// The first word of a block, and a kind of mark.
type Look = (String, &'static str);

struct Page {
    random: Random,
    mistake: Option<Mistake>,
    is_live: bool,
    versions: Vec<(Text, Who)>,
    copy: Text,
    layers: Vec<Layer>,
    open: Option<Open>,
    queue: Vec<Step>,
    sending: Option<Sending>,
    /// Requests that got lost on the way and can still arrive.
    late: Vec<(usize, Text)>,
    next: usize,
    last: usize,

    typed: HashSet<String>,
    i_removed: HashSet<String>,
    /// Also what came back with a step back. A publish from before that still takes it away.
    once_removed: HashSet<String>,
    they_removed: HashSet<String>,
    /// Words in a question that was answered: one of the texts was turned down.
    answered: HashSet<String>,
    /// Words typed behind a restriction that waits.
    secret: HashMap<String, usize>,
    my_looks: HashMap<Look, bool>,
    their_looks: HashMap<Look, bool>,
    /// What both of us changed, so it can end either way.
    shared: HashSet<Look>,
}

const BOLD: &str = "strong";
/// One that Confluence drops.
const ODD: &str = "odd";

fn words(text: &Text) -> HashSet<String> {
    plain(&text.doc)
        .split_whitespace()
        .map(String::from)
        .collect()
}

/// For [`Page::print`]: the words with their looks.
fn seen(text: &Text) -> Vec<String> {
    let one = |it: &Value| {
        let looks = [(BOLD, "*"), (ODD, "~")]
            .into_iter()
            .filter(|look| has(it, look.0));
        format!(
            "{}{}",
            plain(it),
            looks.map(|look| look.1).collect::<String>()
        )
    };
    content(&text.doc).iter().map(one).collect()
}

fn block_words(text: &Text) -> Vec<String> {
    content(&text.doc).iter().map(plain).collect()
}

fn first_word(block: &Value) -> String {
    plain(block).split(' ').next().unwrap_or_default().into()
}

/// Whether all letters of a block have a mark.
fn has(block: &Value, mark: &str) -> bool {
    content(block)
        .iter()
        .all(|it| marks(it).iter().any(|it| it["type"] == mark))
}

fn looks(text: &Text) -> HashMap<Look, bool> {
    let blocks = content(&text.doc).iter();
    let looks =
        blocks.flat_map(|it| [BOLD, ODD].map(|mark| ((first_word(it), mark), has(it, mark))));
    looks.collect()
}

fn set_look(block: &mut Value, mark: &str, on: bool) {
    for node in block["content"].as_array_mut().into_iter().flatten() {
        let mut all = marks(node).to_vec();
        all.retain(|it| it["type"] != mark);
        all.extend(on.then(|| json!({"type": mark})));
        node["marks"] = all.into();
    }
}

fn blocks_mut(text: &mut Text) -> &mut Vec<Value> {
    text.doc["content"].as_array_mut().unwrap()
}

impl Page {
    fn new(seed: u64, mistake: Option<Mistake>, is_live: bool) -> Page {
        let blocks: Vec<_> = (0..4)
            .map(|at| {
                let mut block = p(&format!("s{at}a s{at}b"));
                if seed.is_multiple_of(2) {
                    block["attrs"] = json!({"localId": format!("id{at}")});
                }
                block
            })
            .collect();
        let first = Text {
            version: Some(version(1)),
            ..text(blocks.into())
        };
        Page {
            random: Random(seed),
            mistake,
            is_live,
            versions: vec![(first.clone(), Who::Kim)],
            copy: first,
            layers: Vec::new(),
            open: None,
            queue: Vec::new(),
            sending: None,
            late: Vec::new(),
            next: 0,
            last: 0,
            typed: HashSet::new(),
            i_removed: HashSet::new(),
            once_removed: HashSet::new(),
            they_removed: HashSet::new(),
            answered: HashSet::new(),
            secret: HashMap::new(),
            my_looks: HashMap::new(),
            their_looks: HashMap::new(),
            shared: HashSet::new(),
        }
    }

    fn has_mistake(&self, mistake: Mistake) -> bool {
        self.mistake == Some(mistake)
    }

    fn latest(&self) -> &Text {
        &self.versions.last().unwrap().0
    }

    fn new_block(&mut self) -> Value {
        self.next += 1;
        p(&format!("w{}", self.next))
    }

    /// One change of a text by anyone.
    fn change(&mut self, text: &mut Text, only_looks: bool) {
        let count = blocks_mut(text).len();
        let at = self.random.below(count);
        let what = if only_looks {
            self.random.below(3)
        } else {
            self.random.below(10)
        };
        match what {
            0 | 1 if count > 0 => {
                // For a live doc, what Confluence drops never counts as arrived.
                let is_odd = !self.is_live && self.random.below(3) == 0;
                let mark = if is_odd { ODD } else { BOLD };
                let block = &mut blocks_mut(text)[at];
                let on = !has(block, mark);
                set_look(block, mark, on);
            }
            2 | 3 if count > 0 => drop(blocks_mut(text).remove(at)),
            4 | 5 if count > 0 => {
                self.next += 1;
                let node = blocks_mut(text)[at]["content"]
                    .as_array_mut()
                    .unwrap()
                    .last_mut()
                    .unwrap();
                let words = format!("{} w{}", node["text"].as_str().unwrap(), self.next);
                node["text"] = words.into();
            }
            _ if !only_looks => {
                let block = self.new_block();
                blocks_mut(text).insert(self.random.below(count + 1), block);
            }
            _ => {}
        }
    }

    /// Someone changes the page on the site.
    fn on_the_site(&mut self, who: Who) {
        let old = self.latest().clone();
        let mut new = old.clone();
        self.change(&mut new, who == Who::Elsewhere);
        self.save(clean(new), who);
        let new = self.latest().clone();
        self.they_removed
            .extend(words(&old).difference(&words(&new)).cloned());
        for (look, on) in changed_looks(&old, &new) {
            if self.my_looks.remove(&look).is_some() || self.shared.contains(&look) {
                self.their_looks.remove(&look);
                self.shared.insert(look);
            } else {
                self.their_looks.insert(look, on);
            }
        }
        // Where the words of a block changed too, a question can come about all of it.
        for (block, _) in different_blocks(&old, &new) {
            self.my_looks.retain(|it, _| it.0 != block);
        }
    }

    fn save(&mut self, text: Text, who: Who) {
        let version = Some(version(self.versions.len() as u64 + 1));
        self.versions.push((Text { version, ..text }, who));
    }

    /// A comment comes or goes, which doesn't make a version.
    fn comment(&mut self) {
        self.next += 1;
        let id = self.next;
        let at = self.random.below(content(&self.latest().doc).len());
        let text = &mut self.versions.last_mut().unwrap().0;
        let Some(block) = blocks_mut(text).get_mut(at) else {
            return;
        };
        for node in block["content"].as_array_mut().unwrap() {
            let mut all = marks(node).to_vec();
            match all.iter().position(|it| it["type"] == "annotation") {
                Some(old) => drop(all.remove(old)),
                None => all.push(json!({"type": "annotation", "attrs": {"id": id.to_string()}})),
            }
            node["marks"] = all.into();
        }
    }

    /// Does something with the layers, with the letters of the open editor in them.
    fn with_layers<T>(&mut self, act: impl FnOnce(&mut Vec<Layer>, &Text) -> T) -> T {
        self.store();
        let copy = self.copy.clone();
        let out = act(&mut self.layers, &copy);
        self.take_editor();
        out
    }

    fn store(&mut self) {
        let Some(open) = &self.open else { return };
        let layer = editor(1, Some(open.on.clone()), open.text.clone(), at(0));
        let out = store(&mut self.layers, Some(&self.copy), layer);
        let is_asked = question(&self.layers, Some(&self.copy)).is_some();
        assert!(self.mistake.is_some() || out.conflict.is_some() == is_asked);
        self.take_editor();
    }

    fn take_editor(&mut self) {
        let Some(open) = &mut self.open else { return };
        let layer = self.layers.last().unwrap();
        assert_eq!(layer.kind, Editor);
        if layer.text != open.text && self.mistake != Some(Mistake::UndoStays) {
            open.back.clear();
        }
        open.on = layer.on.clone().unwrap();
        open.text = layer.text.clone();
    }

    /// The copy gets the newest version, and everything follows.
    fn look(&mut self) {
        self.store();
        self.copy = self.latest().clone();
        if self.has_mistake(Mistake::AllOnTheSite) {
            let copy = self.copy.clone();
            for layer in &mut self.layers {
                let merged = merge_onto(layer, &copy);
                if merged.both.is_empty() {
                    layer.text = merged.text();
                    layer.on = Some(copy.clone());
                }
            }
            self.take_editor();
        } else {
            let out = self.with_layers(|all, copy| follow(all, Some(copy)));
            // Someone has to be able to solve it.
            let is_asked = question(&self.layers, Some(&self.copy)).is_some();
            assert!(self.mistake.is_some() || out.conflict.is_some() == is_asked);
        }
    }

    fn open(&mut self) {
        let top = self.layers.last();
        let (on, text) = match top {
            Some(top) if top.kind == Editor => (top.on.clone().unwrap(), top.text.clone()),
            Some(top) => (top.text.clone(), top.text.clone()),
            None => (self.copy.clone(), self.copy.clone()),
        };
        self.open = Some(Open {
            on,
            text,
            back: Vec::new(),
        });
        self.store();
    }

    /// I type, or take a step back.
    fn edit(&mut self, back: bool) {
        let Some(open) = &mut self.open else {
            return self.open();
        };
        let old = open.text.clone();
        let new = if back {
            let Some(last) = open.back.pop() else { return };
            last
        } else {
            let mut new = old.clone();
            self.change(&mut new, false);
            self.open.as_mut().unwrap().back.push(old.clone());
            new
        };
        let (before, after) = (words(&old), words(&new));
        let waiting = self.queue.iter().rev().find_map(|it| match it {
            Step::Restrict(n) => Some(*n),
            Step::Publish => None,
        });
        for word in after.difference(&before) {
            if self.i_removed.remove(word) {
                // They removed it too, and I bring back what I removed myself.
                self.they_removed.remove(word);
            }
            // A step back can bring back a word of someone else.
            if !back
                && self.typed.insert(word.clone())
                && let Some(n) = waiting
            {
                self.secret.insert(word.clone(), n);
            }
        }
        self.i_removed.extend(before.difference(&after).cloned());
        self.once_removed.extend(before.difference(&after).cloned());
        for (look, on) in changed_looks(&old, &new) {
            if self.their_looks.remove(&look).is_some() || self.shared.contains(&look) {
                self.my_looks.remove(&look);
                self.shared.insert(look);
            } else {
                self.my_looks.insert(look, on);
            }
        }
        for (block, _) in different_blocks(&old, &new) {
            self.their_looks.retain(|it, _| it.0 != block);
        }
        self.open.as_mut().unwrap().text = new;
    }

    fn publish(&mut self) {
        self.store();
        let editor = self.layers.iter().position(|it| it.kind == Editor);
        let is_in_conflict = editor.is_some_and(|at| {
            !lies_on(&self.layers[at], below(&self.layers, at, Some(&self.copy)))
        });
        let Some(at) = self.layers.iter().position(|it| it.kind == Draft) else {
            return;
        };
        if is_in_conflict {
            return;
        }
        self.layers[at].kind = Publish;
        let is_last = self.queue.last() == Some(&Step::Publish);
        let publishes = self.queue.iter().filter(|it| **it == Step::Publish).count();
        let is_under_way = self.sending.is_some() && publishes == 1;
        if is_last && !is_under_way && self.take_out(at - 1) {
            return;
        }
        self.queue.push(Step::Publish);
    }

    fn take_out(&mut self, at: usize) -> bool {
        if self.has_mistake(Mistake::TakesOutAlways) {
            let out = self.layers.remove(at);
            if let Some(above) = self.layers.get_mut(at) {
                above.on = out.on;
            }
            return true;
        }
        take_out(&mut self.layers, at).is_ok()
    }

    fn cancel(&mut self) {
        self.store();
        let count = self.queue.iter().filter(|it| **it == Step::Publish).count();
        let n = self.random.below(count);
        if count == 0 || self.sending.is_some() && n == 0 {
            return;
        }
        let mut places = (0..self.layers.len()).filter(|it| self.layers[*it].kind == Publish);
        if self.take_out(places.nth(n).unwrap()) {
            let mut steps = (0..self.queue.len()).filter(|it| self.queue[*it] == Step::Publish);
            let step = steps.nth(n).unwrap();
            self.queue.remove(step);
        }
        self.take_editor();
    }

    fn restrict(&mut self) {
        self.store();
        self.next += 1;
        self.queue.push(Step::Restrict(self.next));
    }

    fn turned_down(&mut self, both: &Both) {
        for block in [&both.base, &both.mine, &both.theirs].into_iter().flatten() {
            self.answered
                .extend(plain(block).split(' ').map(String::from));
        }
    }

    fn answer(&mut self) {
        self.store();
        let Some((_, mut asked)) = question(&self.layers, Some(&self.copy)) else {
            return;
        };
        for n in 0..asked.both.len() {
            let choices = [Choice::Mine, Choice::Theirs, Choice::Each];
            asked.choose(n, choices[self.random.below(3)]);
            self.turned_down(&asked.both[n]);
        }
        self.with_layers(|all, copy| answer(all, Some(copy), &asked))
            .unwrap();
    }

    /// One step of the queue.
    fn send(&mut self, arrives: usize) -> Result<(), String> {
        match self.queue.first() {
            None => return Ok(()),
            Some(Step::Restrict(n)) => {
                self.secret.retain(|_, it| it != n);
                self.queue.remove(0);
                return Ok(());
            }
            Some(Step::Publish) => {}
        }
        let Some(sending) = &self.sending else {
            self.look();
            let first = &self.layers[0];
            let is_clear = lies_on(first, Some(&self.copy));
            if first.kind != Publish || !is_clear {
                return Ok(());
            }
            let sent = first.text.clone();
            let (fetched, from) = (self.copy.clone(), self.versions.len() - 1);
            self.sending = Some(Sending {
                fetched,
                sent,
                from,
                state: Sent::New,
            });
            return Ok(());
        };
        match sending.state {
            Sent::New => {
                let (from, sent) = (sending.from, sending.sent.clone());
                let state = match arrives {
                    // Never, or later.
                    0 => {
                        if !self.is_live && self.random.below(2) == 0 {
                            self.late.push((from, sent));
                        }
                        Sent::Lost
                    }
                    n => match self.put(from, sent)? {
                        // 409.
                        None => Sent::Lost,
                        Some(_) if n == 1 => Sent::Lost,
                        Some(made) => Sent::Answered(made),
                    },
                };
                self.sending.as_mut().unwrap().state = state;
            }
            Sent::Answered(made) => {
                let is_there = self.is_there(made);
                self.arrived(made, is_there, Answer::Came);
            }
            Sent::Lost => {
                let next = sending.from + 1;
                if self.versions.len() == next {
                    self.sending.as_mut().unwrap().state = Sent::New;
                    return Ok(());
                }
                // In a live doc the request can arrive on top of later versions.
                let last = if self.is_live {
                    self.versions.len()
                } else {
                    next + 1
                };
                let mut mine = (next..last).filter(|it| self.versions[*it].1 != Who::Kim);
                let made = mine.find(|it| self.is_there(*it));
                self.arrived(made.unwrap_or(next), made.is_some(), Answer::Lost);
            }
        }
        Ok(())
    }

    /// Whether what was sent is in that version.
    fn is_there(&self, made: usize) -> bool {
        let Sending {
            fetched,
            sent,
            state,
            ..
        } = self.sending.as_ref().unwrap();
        let made = &self.versions[made].0;
        if self.is_live && !self.has_mistake(Mistake::LiveAsPage) {
            let merged = merge(fetched, &clean(sent.clone()), made);
            return merged.both.is_empty() && is_same(&merged.text(), made);
        }
        if *state != Sent::Lost {
            return true;
        }
        let (sent, made) = (block_words(sent), block_words(made));
        match self.has_mistake(Mistake::MadeHasLess) {
            true => made.iter().all(|it| sent.contains(it)),
            false => sent == made,
        }
    }

    fn arrived(&mut self, made: usize, is_there: bool, answer: Answer) {
        self.sending = None;
        if is_there {
            let made = if self.has_mistake(Mistake::MadeIsNewest) {
                self.versions.len() - 1
            } else {
                made
            };
            let made = self.versions[made].0.clone();
            let forgets = self.has_mistake(Mistake::DroppedIsForgotten);
            let is_live = self.is_live && !self.has_mistake(Mistake::LiveAsPage);
            let answer = if is_live || forgets {
                Answer::Live
            } else {
                answer
            };
            self.store();
            arrived(&mut self.layers, &made, answer).unwrap();
            self.copy = made;
            self.take_editor();
            self.queue.remove(0);
        }
        self.look();
    }

    /// A request arrives. `None` for 409.
    fn put(&mut self, from: usize, sent: Text) -> Result<Option<usize>, String> {
        let now = self.latest().clone();
        let new = if from + 1 == self.versions.len() {
            clean(sent)
        } else if self.is_live {
            let mut merged = merge(&self.versions[from].0, &clean(sent), &now);
            // Then Confluence keeps both here, so either can come back.
            for n in 0..merged.both.len() {
                self.turned_down(&merged.both[n]);
                merged.choose(n, Choice::Each);
            }
            // With a block kept that I removed, the request arrived half. What I type on in a new
            // block is then there next to what arrived of it.
            if !merged.both.is_empty() {
                self.answered.extend(words(&merged.text()));
            }
            merged.text()
        } else {
            return Ok(None);
        };
        // A comment that came in between is put back, and here at once.
        let new = merge(&now, &new, &now).text();
        let (before, after) = (words(&now), words(&new));
        for word in before.difference(&after) {
            if !self.once_removed.contains(word) && !self.answered.contains(word) {
                return Err(format!("{word} of the site goes"));
            }
        }
        for word in after.difference(&before) {
            if self.they_removed.contains(word) && !self.answered.contains(word) {
                return Err(format!("{word} comes back"));
            }
        }
        if let Some(word) = after.iter().find(|it| self.secret.contains_key(*it)) {
            return Err(format!("{word} goes before its restriction"));
        }
        for ((block, mark), on) in changed_looks(&now, &new) {
            let is_theirs = self.their_looks.get(&(block.clone(), mark)) == Some(&!on);
            if is_theirs && !self.is_answered(&block) {
                return Err(format!("{mark} of {block} is undone"));
            }
        }
        self.save(new, Who::Jirst);
        Ok(Some(self.versions.len() - 1))
    }

    /// Whether a block, by its first word, was in a question.
    fn is_answered(&self, block: &str) -> bool {
        self.answered.contains(block)
    }

    fn step(&mut self) -> Result<(), String> {
        let what = self.random.below(40);
        self.last = what;
        match what {
            0..12 => self.edit(false),
            12 | 13 => self.edit(true),
            14 | 15 => self.store(),
            16 => {
                self.store();
                close(&mut self.layers, Some(&self.copy));
                self.open = None;
            }
            // It stops, and at most what wasn't stored is gone.
            17 => {
                if let Some(open) = self.open.take() {
                    let stored = self.layers.last().map_or(&self.copy, |it| &it.text);
                    let (stored, looks) = (words(stored), looks(stored));
                    self.i_removed
                        .extend(words(&open.text).difference(&stored).cloned());
                    for word in stored.difference(&words(&open.text)) {
                        self.i_removed.remove(word);
                    }
                    self.my_looks.retain(|it, on| looks.get(it) == Some(on));
                }
            }
            18..21 => self.publish(),
            21 => self.cancel(),
            22 => self.restrict(),
            23..26 => self.on_the_site(Who::Kim),
            26 => self.on_the_site(Who::Elsewhere),
            27 | 28 => self.comment(),
            29 if self.sending.is_none() => self.look(),
            30 => self.answer(),
            31 => {
                if let Some((from, sent)) = self.late.pop() {
                    self.put(from, sent)?;
                }
            }
            _ => {
                let arrives = self.random.below(4);
                self.send(arrives)?;
            }
        }
        Ok(())
    }

    fn print(&self) {
        println!(
            "[{}] site {:?} {:?}",
            self.last,
            self.versions.last().unwrap().1,
            seen(self.latest())
        );
        for it in &self.layers {
            println!(
                "   {:?} on {:?}\n      {:?}",
                it.kind,
                it.on.as_ref().map(seen),
                seen(&it.text)
            );
        }
        println!(
            "   open {:?} queue {:?} sending {}",
            self.open.as_ref().map(|it| seen(&it.text)),
            self.queue,
            self.sending.is_some()
        );
    }

    /// Everything goes out, and then every word is somewhere.
    fn end(&mut self) -> Result<(), String> {
        self.late.clear();
        for _ in 0..60 {
            self.send(3)?;
        }
        self.look();
        let site = words(self.latest());
        let mut here = site.clone();
        self.layers
            .iter()
            .for_each(|it| here.extend(words(&it.text)));
        for word in &self.typed {
            let sets = [&here, &self.i_removed, &self.they_removed, &self.answered];
            if !sets.iter().any(|it| it.contains(word)) {
                return Err(format!("{word} is gone"));
            }
        }
        let top = self.layers.last().map_or(self.latest(), |it| &it.text);
        let looks = looks(top);
        for (look, on) in &self.my_looks {
            if looks.get(look).is_some_and(|it| it != on) && !self.is_answered(&look.0) {
                return Err(format!("{look:?} isn't {on} any more"));
            }
        }
        for block in content(&top.doc) {
            let first = first_word(block);
            let count = content(&top.doc)
                .iter()
                .filter(|it| first_word(it) == first)
                .count();
            if count > 1 && !self.is_answered(&first) {
                return Err(format!("{first} is there {count} times"));
            }
        }
        // A comment that isn't on the site isn't anywhere.
        let comments = crate::wiki::merge::marks::comments;
        let there = comments(&self.latest().doc);
        let mut layers = self.layers.iter();
        let is_dead = layers.any(|it| comments(&it.text.doc).iter().any(|it| !there.contains(it)));
        if is_dead && question(&self.layers, Some(&self.copy)).is_none() {
            return Err("a comment that is gone".into());
        }
        Ok(())
    }
}

fn version(number: u64) -> Version {
    Version {
        number,
        at: at(number as i64),
    }
}

/// What Confluence makes of a text.
fn clean(mut text: Text) -> Text {
    for block in blocks_mut(&mut text) {
        set_look(block, ODD, false);
    }
    text
}

fn changed_looks(old: &Text, new: &Text) -> Vec<(Look, bool)> {
    let old = looks(old);
    let new = looks(new).into_iter();
    new.filter(|(look, on)| old.get(look).copied().unwrap_or(false) != *on)
        .collect()
}

/// The first words of blocks that have other words now, or are gone.
fn different_blocks(old: &Text, new: &Text) -> Vec<(String, String)> {
    let new = block_words(new);
    let old = content(&old.doc)
        .iter()
        .map(|it| (first_word(it), plain(it)));
    old.filter(|(_, words)| !new.contains(words)).collect()
}

fn run(seed: u64, mistake: Option<Mistake>, is_live: bool) -> Result<(), String> {
    let mut page = Page::new(seed, mistake, is_live);
    let trace = std::env::var("SEED")
        .is_ok_and(|it| it == format!("{seed}{}", if is_live { "l" } else { "" }));
    for _ in 0..70 {
        let out = page.step();
        if trace {
            page.print();
        }
        out?;
    }
    page.end()
}

/// Runs the seeds on a few threads, and gives the first one that goes wrong.
fn first_failure(seeds: u64, mistake: Option<Mistake>, is_live: bool) -> Option<(u64, String)> {
    const THREADS: u64 = 4;
    let found = &AtomicBool::new(false);
    std::thread::scope(|scope| {
        let runs = (0..THREADS).map(|thread| {
            scope.spawn(move || {
                let mut mine = (thread..seeds).step_by(THREADS as usize);
                mine.find_map(|seed| {
                    // One is enough for a mistake that is there on purpose.
                    if mistake.is_some() && found.load(Relaxed) {
                        return None;
                    }
                    let failure = run(seed, mistake, is_live).err()?;
                    found.store(true, Relaxed);
                    Some((seed, failure))
                })
            })
        });
        let runs: Vec<_> = runs.collect();
        let failed = runs.into_iter().filter_map(|it| it.join().unwrap());
        failed
            .inspect(|it| println!("{mistake:?} {is_live} {it:?}"))
            .min()
    })
}

#[test]
fn layers_never_lose() {
    assert_eq!(first_failure(200, None, false), None);
}

#[test]
fn layers_never_lose_in_a_live_doc() {
    assert_eq!(first_failure(200, None, true), None);
}

/// A draft that always gets the text of the editor is found by `the_editor_is_in_conflict`, because
/// it takes two processes, and there is one here.
#[test]
fn the_check_can_fail() {
    use Mistake::*;
    let pages = [
        MadeIsNewest,
        MadeHasLess,
        DroppedIsForgotten,
        UndoStays,
        AllOnTheSite,
        TakesOutAlways,
    ];
    let mut missed: Vec<_> = pages.into_iter().map(|it| (it, false)).collect();
    missed.push((LiveAsPage, true));
    missed.retain(|(mistake, is_live)| first_failure(600, Some(*mistake), *is_live).is_none());
    assert_eq!(missed, []);
}
