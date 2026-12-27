//! Takes along what someone changed in the browser and didn't publish. Nothing says which version
//! they started from, so what they changed and what is only old look the same. What was in an
//! earlier version is old, and the rest is a question.

use std::{
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
};

use serde_json::{Value, json};

use super::{
    Both, Merge, Place,
    marks::{Key, comments, deadline, units, with_comments},
    tree::{Node, hashes, invert, norm, pair, pair_by_place},
};
use crate::wiki::Text;

/// Which blocks of the browser are as they were in an earlier version, by their place, and whether
/// the title is.
pub(in crate::wiki) fn old_blocks(browser: &Text, earlier: &[Text]) -> (Vec<usize>, bool) {
    let norms: Vec<Value> = earlier.iter().map(|it| norm(&it.doc)).collect();
    let mut known = HashSet::new();
    for (text, norm) in earlier.iter().zip(&norms) {
        known.extend(hashes(&blocks(&text.doc, norm)));
    }
    let own = norm(&browser.doc);
    let all = hashes(&blocks(&browser.doc, &own)).into_iter().enumerate();
    let old = all.filter(|(_, it)| known.contains(it)).map(|(at, _)| at);
    let is_title_old = earlier.iter().any(|it| it.title == browser.title);
    (old.collect(), is_title_old)
}

fn blocks<'a>(raw: &'a Value, norm: &'a Value) -> Vec<Node<'a>> {
    Node { raw, norm }.children().unwrap_or_default()
}

/// `mine`, written on `published`, with what the browser has. A published block that isn't there is
/// a question and never a removal.
pub(in crate::wiki) fn take_along(
    published: &Text,
    mine: &Text,
    browser: &Text,
    (old, is_title_old): (&[usize], bool),
) -> Merge {
    let norms = [published, mine, browser].map(|it| norm(&it.doc));
    let [base, own, theirs] =
        [(published, 0), (mine, 1), (browser, 2)].map(|(it, n)| blocks(&it.doc, &norms[n]));
    let to_own = pair(&base, &own, false);
    let mut to_theirs = pair(&base, &theirs, false);
    let from_own = invert(&to_own, own.len());
    let mut mine_new: Vec<u64> = {
        let hashes = hashes(&own);
        let new = (0..own.len()).filter(|it| from_own[*it].is_none());
        new.map(|it| hashes[it]).collect()
    };
    let theirs_hashes = hashes(&theirs);
    // Written anew it is no removal with something new beside it.
    let is_new = |it: usize| !old.contains(&it) && !mine_new.contains(&theirs_hashes[it]);
    let asks = |was: usize| to_own[was].is_some();
    pair_by_place(&base, &theirs, &mut to_theirs, asks, is_new);
    let from_theirs = invert(&to_theirs, theirs.len());

    // Which comments there are follows what is published.
    let there: HashSet<&str> = comments(&published.doc).into_iter().collect();
    let until = deadline();
    let shown = |it: usize| {
        let node = theirs[it];
        let has: HashSet<&str> = comments(node.raw).into_iter().collect();
        let from = from_theirs[it].map(|it| base[it].raw);
        let stays = |id: &str| there.contains(id);
        with_comments(node.raw, &stays, from, &|id| !has.contains(id), until)
    };
    // What the browser made of a published block, when that is something new.
    let changed = |was: usize| {
        let it = to_theirs[was]?;
        (theirs[it] != base[was] && !old.contains(&it)).then_some(it)
    };

    // A block in the result: mine or not, theirs or not, and whether it is a question.
    enum Entry {
        Mine(usize),
        New(usize),
        Asks(Option<usize>, Option<usize>, usize),
    }
    let mut entries: Vec<Entry> = Vec::new();
    for (at, node) in own.iter().enumerate() {
        entries.push(match from_own[at] {
            None => Entry::Mine(at),
            Some(was) if to_theirs[was].is_none() => Entry::Asks(Some(at), None, was),
            Some(was) => match changed(was).filter(|it| theirs[*it] != *node) {
                Some(it) => Entry::Asks(Some(at), Some(it), was),
                None => Entry::Mine(at),
            },
        });
    }
    // The rest goes behind the block that it follows in the browser.
    let mut last: Option<usize> = None;
    for (at, from) in from_theirs.iter().enumerate() {
        let new = match from {
            Some(was) => match to_own[*was] {
                Some(own) => {
                    let place = entries.iter().position(|it| match it {
                        Entry::Mine(it) | Entry::Asks(Some(it), ..) => *it == own,
                        _ => false,
                    });
                    last = place.or(last);
                    continue;
                }
                // I removed what they changed.
                None if changed(*was).is_some() => Entry::Asks(None, Some(at), *was),
                None => continue,
            },
            None if old.contains(&at) => continue,
            None => {
                // We both added it.
                if let Some(same) = mine_new.iter().position(|it| *it == theirs_hashes[at]) {
                    mine_new.remove(same);
                    continue;
                }
                Entry::New(at)
            }
        };
        let place = last.map_or(0, |it| it + 1);
        entries.insert(place, new);
        last = Some(place);
    }

    let mut both = Vec::new();
    let title = if browser.title == published.title
        || browser.title == mine.title
        || is_title_old
        || browser.title.is_empty()
    {
        &mine.title
    } else {
        let text = |it: &Text| Some(json!(it.title));
        both.push(Both {
            place: Place::Title,
            base: text(published),
            mine: text(mine),
            theirs: text(browser),
            choice: None,
            own: Vec::new(),
        });
        &mine.title
    };
    let mut nodes = Vec::new();
    for entry in entries {
        match entry {
            Entry::Mine(it) => nodes.push(own[it].raw.clone()),
            Entry::New(it) => nodes.push(shown(it)),
            Entry::Asks(mine, theirs, was) => {
                let one = Both {
                    place: Place::Block(vec![nodes.len()]),
                    base: Some(base[was].raw.clone()),
                    mine: mine.map(|it| own[it].raw.clone()),
                    theirs: theirs.map(shown),
                    choice: None,
                    own: Vec::new(),
                };
                nodes.extend(one.shown().cloned());
                both.push(one);
            }
        }
    }
    let mut doc = mine.doc.clone();
    doc["content"] = nodes.into();
    Merge {
        title: title.clone(),
        doc,
        both,
        new: Vec::new(),
    }
}

/// Whether what the browser has now is still what was `shown`, perhaps with the `published` text
/// merged into it, which was written on `on`. Confluence does that, and then words that are new
/// since `on` can be there twice. `false` when it isn't certain: that costs a remark, and the
/// other way someone's words.
pub(in crate::wiki) fn is_still(now: &Text, shown: &Text, published: &Text, on: &Text) -> bool {
    if now.title != shown.title && now.title != published.title {
        return false;
    }
    let norms = [now, shown, published, on].map(|it| norm(&it.doc));
    let [now, shown, published, on] =
        [(now, 0), (shown, 1), (published, 2), (on, 3)].map(|(it, n)| blocks(&it.doc, &norms[n]));

    // Nothing moved.
    let [to_shown, to_published] = [&shown, &published].map(|it| pair(&now, it, false));
    let is_in_order = |to: &[Option<usize>]| to.iter().flatten().is_sorted();
    if !is_in_order(&to_shown) || !is_in_order(&to_published) {
        return false;
    }
    let mut left = most(&hashes(&shown), &hashes(&published), &hashes(&on));
    let from_shown = pair(&shown, &published, false);
    let from_on = pair(&shown, &on, false);
    // Only a whole block that is new can be there twice.
    let new = hashes(&shown).into_iter().zip(&from_on);
    let new: HashSet<u64> = new.filter(|it| it.1.is_none()).map(|it| it.0).collect();
    let is_known = |(at, hash): (usize, u64)| {
        let is_paired = to_shown[at].is_some_and(|it| shown[it] == now[at])
            || to_published[at].is_some_and(|it| published[it] == now[at]);
        if let Some(left @ 1..) = left.get_mut(&hash)
            && (is_paired || new.contains(&hash))
        {
            *left -= 1;
            return true;
        }
        let all = to_shown[at].and_then(|it| {
            let was = on[from_on[it]?];
            Some([now[at], shown[it], published[from_shown[it]?], was])
        });
        all.is_some_and(is_merged)
    };
    // And what both have didn't go.
    let words = |all: &[Node]| counts(&all.iter().flat_map(|it| words_in(*it)).collect::<Vec<_>>());
    let (has, was, is) = (words(&now), words(&shown), words(&published));
    let is_there = |(word, n): (&u64, &usize)| {
        let least = is.get(word).map_or(0, |it| *it.min(n));
        has.get(word).copied().unwrap_or_default() >= least
    };
    hashes(&now).into_iter().enumerate().all(is_known) && was.iter().all(is_there)
}

/// Whether a block has all words of both in their order, and nothing else.
fn is_merged(all: [Node; 4]) -> bool {
    let [now, shown, published, on] = all.map(words_in);
    let has = |all: &[u64]| {
        let mut left = now.iter();
        all.iter().all(|word| left.any(|it| it == word))
    };
    let most = most(&shown, &published, &on);
    let is_from_both = |(word, n): (&u64, &usize)| most.get(word).is_some_and(|most| n <= most);
    has(&shown) && has(&published) && counts(&now).iter().all(is_from_both)
}

/// How often each can be there when both are merged: what the two added to `on` can be there twice.
fn most(shown: &[u64], published: &[u64], on: &[u64]) -> HashMap<u64, usize> {
    let (shown, published, on) = (counts(shown), counts(published), counts(on));
    let of = |all: &HashMap<u64, usize>, it: &u64| all.get(it).copied().unwrap_or_default();
    let all = shown.keys().chain(published.keys());
    let most = all.map(|it| {
        let (a, b) = (of(&shown, it), of(&published, it));
        (*it, (a + b).saturating_sub(of(&on, it)).max(a).max(b))
    });
    most.collect()
}

/// The words of a block with their look, the spaces, and each node in it with its settings.
fn words_in(node: Node) -> Vec<u64> {
    let mut out = Vec::new();
    let mut word: Option<DefaultHasher> = None;
    for unit in units(node.norm) {
        let is_letter = matches!(unit.key, Key::Char(it) if !it.is_whitespace());
        if !is_letter {
            out.extend(word.take().map(|it| it.finish()));
        }
        let it = unit.node;
        let hash = word.get_or_insert_default();
        (unit.key, &it["type"], &it["attrs"], &it["marks"]).hash(hash);
        if !is_letter {
            out.extend(word.take().map(|it| it.finish()));
        }
    }
    out.extend(word.map(|it| it.finish()));
    out
}

fn counts(all: &[u64]) -> HashMap<u64, usize> {
    let mut count = HashMap::new();
    all.iter()
        .for_each(|it| *count.entry(*it).or_default() += 1);
    count
}
