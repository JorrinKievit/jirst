//! Making, changing and deleting templates. These don't go in the queue of a page: a template has
//! no version and no place among the content. Someone saves one and waits for the answer, and what
//! they wrote stays in the copy until Confluence has it, see [`TemplateDraft`].
//!
//! Without a version, only a look at the site right before saving tells whether someone else
//! changed it. Between that look and the save is a moment that nobody can guard.

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    adf,
    api::{ApiError, Client, Failed},
    wiki::{
        Asked, Text, WikiAsk,
        calls::templates::{self as calls, ListOf},
        macros::{NoResult, Reach},
        merge::merge,
        templates::{From, Kind, Template, Variable, has_files, to_adf, to_storage},
    },
};

/// Confluence takes no more.
pub const LONGEST_NAME: usize = 254;
/// How long a request without an answer can still arrive.
const CAN_ARRIVE: TimeDelta = TimeDelta::minutes(2);

/// What a template says.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug))]
pub struct Says {
    pub name: String,
    pub about: String,
    pub labels: Vec<String>,
    /// ADF. A variable is an `inlineExtension`, see [`variable`].
    pub doc: Value,
}

/// A template of the site at one moment.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug))]
pub struct Seen {
    pub says: Says,
    pub storage: String,
}

/// A template that this person writes, until Confluence has it.
#[derive(Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(PartialEq, Debug))]
pub struct TemplateDraft {
    /// `None` for one that isn't in Confluence.
    pub id: Option<String>,
    /// `None` for one of the whole site.
    pub space: Option<u64>,
    pub says: Says,
    /// What the site had when this person began, or what `says` was last put together with.
    pub on: Option<Seen>,
    /// What the site had before it came back different, for [`put_old_back`].
    pub old: Option<Seen>,
    /// A request without an answer.
    sent: Option<Sent>,
    /// What to go on from without the change of someone else that saving put in `says`. A screen can
    /// still have the text from before that.
    before: Option<Seen>,
}

#[derive(Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(PartialEq, Debug))]
struct Sent {
    seen: Seen,
    /// What the draft said then. With anything else in it, someone typed on.
    wrote: Says,
    /// What went, without the change of someone else that was put in.
    alone: Says,
    /// The draft lacks that change.
    is_apart: bool,
    /// It was the old text, for [`put_old_back`].
    is_old: bool,
    /// For a new one: the ids that were there before.
    known: Vec<String>,
    at: DateTime<Utc>,
}

impl Sent {
    /// What this went on from, without the change of someone else in it. Someone typed on in a text
    /// that lacks that change, see [`TemplateDraft::typed`].
    fn without_theirs(&self) -> Seen {
        Seen {
            says: self.alone.clone(),
            storage: String::new(),
        }
    }
}

impl TemplateDraft {
    /// An empty one, or one that starts with a text.
    pub fn new(space: Option<u64>, doc: Option<Value>) -> TemplateDraft {
        let empty = || json!({"type": "doc", "version": 1, "content": []});
        TemplateDraft {
            id: None,
            space,
            says: Says {
                name: String::new(),
                about: String::new(),
                labels: Vec::new(),
                doc: doc.unwrap_or_else(empty),
            },
            on: None,
            old: None,
            sent: None,
            before: None,
        }
    }

    /// Whether something is lost without it: this person changed something, or what they sent isn't
    /// settled.
    pub fn is_changed(&self) -> bool {
        if self.sent.is_some() || self.old.is_some() {
            return true;
        }
        match &self.on {
            Some(on) => !is_same(&on.says, &self.says),
            None => {
                let says = &self.says;
                let empty = TemplateDraft::new(None, None).says;
                !is_same(&empty, says) && (has_name(says) || !is_blank(&says.doc))
            }
        }
    }

    /// The site has `there` since this was sent.
    fn settle(&mut self, sent: &Sent, there: Seen) {
        let alone = Some(sent.without_theirs());
        (self.on, self.before) = match sent.is_apart {
            true => (alone, None),
            false => (Some(there), alone),
        };
    }

    /// A screen has this text now, and `was` when it was last the same as the draft or stored
    /// there. The draft can have the change of someone else since, which stays. When both don't go
    /// together, the next save starts from before that change, and asks.
    pub fn typed(&mut self, now: Says, was: &Says) {
        if is_same(&self.says, was) {
            (self.says, self.before) = (now, None);
            return;
        }
        if let Some(both) = together(was, &now, &self.says) {
            self.says = both;
            return;
        }
        self.says = now;
        if let Some(before) = self.before.take() {
            self.on = Some(before);
            if let Some(sent) = &mut self.sent {
                sent.is_apart = true;
            }
        }
    }

    /// For when Confluence has `sent` and the draft went away with that, while someone typed on.
    /// The next save looks at what the site has. Without an id Confluence didn't tell it yet.
    pub fn goes_on(&mut self, id: Option<String>, sent: Says) {
        (self.id, self.old, self.sent, self.before) = (id, None, None, None);
        self.on = Some(Seen {
            says: sent,
            storage: String::new(),
        });
    }
}

fn has_name(says: &Says) -> bool {
    !says.name.trim().is_empty() || !says.about.trim().is_empty() || !says.labels.is_empty()
}

/// An editor starts with an empty line.
fn is_blank(doc: &Value) -> bool {
    let empty = |it: &Value| adf::kind(it) == "paragraph" && adf::content(it).is_empty();
    adf::content(doc).iter().all(empty)
}

/// What became of saving.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub enum Saved {
    /// Confluence has it.
    Done(Template),
    /// Confluence made something else of it. This person looks whether that is good enough, or
    /// puts the old one back.
    Different(Template),
    /// Someone else changed the same. The question is for [`choose`].
    Conflict(Box<Seen>),
    /// Someone deleted it, or this person can't see it any more. [`make_again`] makes a new one.
    Gone,
    /// The space isn't in the copy any more.
    NoSpace,
    NoName,
    LongName,
    /// Another one in the same place has the name.
    NameTaken,
    HasFiles,
    /// Nobody can tell yet whether it arrived. Try it again after two minutes.
    Unsure,
}

/// A variable as Confluence writes it. The conversion needs `params` for one with several lines.
pub fn variable(name: &str, kind: &Kind) -> Value {
    let mut parameters = json!({"name": name});
    match kind {
        Kind::Line => parameters["type"] = "text".into(),
        Kind::Lines => {
            parameters["type"] = "textarea".into();
            parameters["params"] = json!({"rows": 5, "columns": 100});
        }
        Kind::Choice(options) => {
            parameters["type"] = "select".into();
            parameters["params"] = json!({"options": options});
        }
    }
    json!({"extensionType": VARIABLE_OF, "extensionKey": "variable", "parameters": parameters})
}

const VARIABLE_OF: &str = "com.atlassian.confluence.template";

/// The variable behind these attributes of an `inlineExtension`.
pub fn variable_in(app: &str, key: &str, parameters: &Value) -> Option<Variable> {
    if (app, key) != (VARIABLE_OF, "variable") {
        return None;
    }
    let kind = match parameters["type"].as_str() {
        Some("textarea") => Kind::Lines,
        Some("select") => {
            let options = parameters["params"]["options"].as_array();
            let options = options.into_iter().flatten();
            Kind::Choice(options.filter_map(|it| Some(it.as_str()?.into())).collect())
        }
        _ => Kind::Line,
    };
    Some(Variable {
        name: parameters["name"].as_str()?.into(),
        kind,
    })
}

/// Everything except how Confluence writes it.
fn is_same(one: &Says, other: &Says) -> bool {
    one.name.trim() == other.name.trim()
        && one.about.trim() == other.about.trim()
        && in_order(&one.labels) == in_order(&other.labels)
        && adf::same(&one.doc, &other.doc)
}

fn in_order(labels: &[String]) -> Vec<&String> {
    let mut all: Vec<_> = labels.iter().collect();
    all.sort();
    all.dedup();
    all
}

fn seen(ask: &WikiAsk, template: &Template) -> Result<Seen, NoResult> {
    let doc = match template.storage.trim().is_empty() {
        true => TemplateDraft::new(None, None).says.doc,
        false => to_adf(ask, &template.storage)?,
    };
    Ok(Seen {
        says: Says {
            name: template.name.clone(),
            about: template.about.clone(),
            labels: template.labels.clone(),
            doc,
        },
        storage: template.storage.clone(),
    })
}

/// Whether the site still has exactly this.
fn is_still(seen: &Seen, template: &Template) -> bool {
    seen.storage == template.storage
        && seen.says.name == template.name
        && seen.says.about == template.about
        && in_order(&seen.says.labels) == in_order(&template.labels)
}

/// Whether the text is what someone sent. Confluence can write it in another way.
fn has_text(ask: &WikiAsk, sent: &Seen, there: &Template) -> Result<bool, NoResult> {
    Ok(sent.storage == there.storage || adf::same(&sent.says.doc, &seen(ask, there)?.says.doc))
}

/// Starts changing a template, from what the site has now. Someone who had begun goes on with that.
/// Gives the id of the draft.
pub fn edit(ask: &WikiAsk, id: &str, copy: &mut impl Reach) -> Result<i64, NoResult> {
    let begun = copy.with(|store| {
        let mut all = store.template_drafts()?.into_iter();
        Ok(all.find(|(_, it)| it.id.as_deref() == Some(id) && it.is_changed()))
    })?;
    if let Some((draft, _)) = begun {
        return Ok(draft);
    }
    let there = ask.ask(|client| calls::one(client, id))?;
    let space = match &there.from {
        From::Space(id) => Some(id.parse().map_err(|_| unreadable())?),
        From::Site => None,
        // Confluence would take it, and change its own template for the whole site.
        From::Blueprint => return Err(Asked::NotAllowed.into()),
    };
    let on = seen(ask, &there)?;
    let draft = TemplateDraft {
        id: Some(there.id),
        says: on.says.clone(),
        on: Some(on),
        ..TemplateDraft::new(space, None)
    };
    copy.with(|store| {
        // Someone can have pressed twice. One that nobody changed is only good for the same text.
        for (at, it) in store.template_drafts()? {
            if it.id != draft.id {
                continue;
            }
            if it.is_changed() || it.on == draft.on {
                return Ok(at);
            }
            store.drop_template_draft(at)?;
        }
        store.add_template_draft(&draft)
    })
}

fn unreadable() -> NoResult {
    Asked::Unexpected("a template without a space".into()).into()
}

/// Sends a draft. It goes away when Confluence has all of it, and stays in every other case.
pub fn save(
    ask: &WikiAsk,
    draft: i64,
    copy: &mut impl Reach,
    now: DateTime<Utc>,
) -> Result<Saved, NoResult> {
    go(ask, (draft, false), copy, now)
}

/// After [`Saved::Different`]: sends what the site had before. What this person wrote and that old
/// text both stay in the draft until Confluence has it.
pub fn put_old_back(
    ask: &WikiAsk,
    draft: i64,
    copy: &mut impl Reach,
    now: DateTime<Utc>,
) -> Result<Saved, NoResult> {
    go(ask, (draft, true), copy, now)
}

fn go(
    ask: &WikiAsk,
    (draft, is_old): (i64, bool),
    copy: &mut impl Reach,
    now: DateTime<Utc>,
) -> Result<Saved, NoResult> {
    let read = copy.with(|store| {
        let Some(it) = store.template_draft(draft)? else {
            return Ok(None);
        };
        let space = it.space.map(|id| store.space(id)).transpose()?;
        Ok(Some((it, space)))
    })?;
    let Some((it, space)) = read else {
        return Err(NoResult::Changed);
    };
    let key = match space {
        None => None,
        Some(Some(space)) => Some(space.key),
        Some(None) => return Ok(Saved::NoSpace),
    };
    let mut saving = Saving {
        ask,
        draft,
        is_old,
        copy,
        key,
        it,
    };
    saving.save(now)
}

struct Saving<'a, R> {
    ask: &'a WikiAsk,
    draft: i64,
    /// The old text goes, and not what this person wrote.
    is_old: bool,
    copy: &'a mut R,
    /// Of the space.
    key: Option<String>,
    it: TemplateDraft,
}

/// The draft on top of what someone else made of the template meanwhile.
struct Onto {
    wrote: Says,
    old: Option<Seen>,
    theirs: Seen,
}

impl<R: Reach> Saving<'_, R> {
    fn save(&mut self, now: DateTime<Utc>) -> Result<Saved, NoResult> {
        // First what may have arrived. Sending that again could make a second one.
        if let Some(sent) = self.it.sent.clone() {
            match self.look(&sent)? {
                Some(there) => {
                    let is_all = sent.is_old == self.is_old
                        && (self.is_old || is_same(&self.it.says, &sent.wrote));
                    let done = self.arrived(&sent, there, is_all)?;
                    // What this person wants now still has to go.
                    if is_all || !matches!(done, Saved::Done(_)) {
                        return Ok(done);
                    }
                }
                None if now - sent.at < CAN_ARRIVE => return Ok(Saved::Unsure),
                None => self.didnt_arrive()?,
            }
        }
        let mut says = match &self.it.old {
            _ if !self.is_old => self.it.says.clone(),
            Some(old) => old.says.clone(),
            None => return Err(NoResult::Changed),
        };
        says.name = says.name.trim().into();
        says.about = says.about.trim().into();
        if says.name.is_empty() {
            return Ok(Saved::NoName);
        }
        if says.name.chars().count() > LONGEST_NAME {
            return Ok(Saved::LongName);
        }
        if has_files(&says.doc) {
            return Ok(Saved::HasFiles);
        }
        let (mut known, mut onto, alone) = (Vec::new(), None, says.clone());
        match self.it.id.clone() {
            Some(id) => {
                let there = match self.ask.ask(|client| calls::one(client, &id)) {
                    Ok(there) => there,
                    Err(Asked::Gone) => return Ok(Saved::Gone),
                    Err(why) => return Err(why.into()),
                };
                match &self.it.on {
                    Some(on) if is_still(on, &there) => {}
                    Some(on) => {
                        let theirs = seen(self.ask, &there)?;
                        let both = |it: &Says| together(&on.says, it, &theirs.says);
                        let Some((sends, wrote)) = both(&says).zip(both(&self.it.says)) else {
                            return Ok(Saved::Conflict(Box::new(theirs)));
                        };
                        says = sends;
                        // An old one that can't have their change would take it away again.
                        let old = self.it.old.as_ref().and_then(|it| both(&it.says));
                        let old = old.map(|says| Seen {
                            says,
                            storage: String::new(),
                        });
                        onto = Some(Onto { wrote, old, theirs });
                    }
                    None => return Ok(Saved::Conflict(Box::new(seen(self.ask, &there)?))),
                }
            }
            None => known = self.list()?.into_iter().map(|it| it.id).collect(),
        }
        let storage = to_storage(self.ask, &says.doc)?;
        let theirs = onto.as_ref().map(|it| it.theirs.clone());
        let Some(sent) = self.goes((Seen { says, storage }, alone), known, onto, now)? else {
            // Someone typed something that doesn't go with it just now.
            let theirs = theirs.ok_or(NoResult::Changed)?;
            return Ok(Saved::Conflict(Box::new(theirs)));
        };
        let failed = self.send(&sent.seen);
        let there = match &failed {
            // It can have arrived. Confluence also gives 500 for a change that it made.
            Err((_, true)) => self.look(&sent).ok().flatten(),
            Err((_, false)) => None,
            Ok(()) => self.look(&sent)?,
        };
        if let Some(there) = there {
            return self.arrived(&sent, there, true);
        }
        match failed {
            Ok(()) => self.different(&sent),
            Err((_, true)) => Ok(Saved::Unsure),
            Err((why, false)) => {
                self.didnt_arrive()?;
                self.refused(&sent.seen.says.name, why)
            }
        }
    }

    /// Sends the request, and says whether one that failed may have arrived.
    fn send(&self, seen: &Seen) -> Result<(), (Asked, bool)> {
        let says = &seen.says;
        let (id, space) = (self.it.id.as_deref(), self.key.as_deref());
        let mut arrived = false;
        let all = (&*says.name, &*says.about, &*says.labels, &*seen.storage);
        let sent = self
            .ask
            .ask(|client| calls::send(client, id, space, all).map_err(|it| told(it, &mut arrived)));
        sent.map_err(|why| (why, arrived))
    }

    /// Changes the draft in the copy, and reads it again. `Changed` when it is gone.
    fn change<T>(&mut self, act: impl FnOnce(&mut TemplateDraft) -> T) -> Result<T, NoResult> {
        let draft = self.draft;
        let done = self.copy.with(|store| {
            store.change_template_draft(draft, |it| {
                let done = act(it);
                (done, it.clone())
            })
        })?;
        let (done, now) = done.ok_or(NoResult::Changed)?;
        self.it = now;
        Ok(done)
    }

    fn didnt_arrive(&mut self) -> Result<(), NoResult> {
        self.change(|it| it.sent = None)
    }

    /// Writes down what goes now, before it goes. `on` and `says` change together, so the next save
    /// never takes away what someone else did. `None` when that doesn't go with what was typed just
    /// now.
    fn goes(
        &mut self,
        (seen, alone): (Seen, Says),
        known: Vec<String>,
        onto: Option<Onto>,
        now: DateTime<Utc>,
    ) -> Result<Option<Sent>, NoResult> {
        let (read, is_old) = (self.it.says.clone(), self.is_old);
        self.change(|it| {
            let mut wrote = read;
            if let Some(onto) = onto {
                it.says = match it.says == wrote {
                    true => onto.wrote.clone(),
                    false => together(&wrote, &it.says, &onto.wrote)?,
                };
                // A screen can lack an earlier change too.
                let on = it.on.replace(onto.theirs);
                it.before = it.before.take().or(on);
                (it.old, wrote) = (onto.old, onto.wrote);
            }
            it.sent = Some(Sent {
                seen,
                wrote,
                alone,
                is_apart: false,
                is_old,
                known,
                at: now,
            });
            it.sent.clone()
        })
    }

    /// Those that a name has to differ from.
    fn list(&self) -> Result<Vec<Template>, NoResult> {
        let of = match &self.key {
            Some(key) => ListOf::Space(key),
            None => ListOf::Site,
        };
        Ok(self.ask.ask(|client| calls::all(client, of))?.templates)
    }

    /// Whether the site has what was sent.
    fn look(&self, sent: &Sent) -> Result<Option<Template>, NoResult> {
        let there = match &self.it.id {
            Some(id) => match self.ask.ask(|client| calls::one(client, id)) {
                Ok(there) => Some(there),
                Err(Asked::Gone) => None,
                Err(why) => return Err(why.into()),
            },
            None => self
                .list()?
                .into_iter()
                .find(|it| it.name == sent.seen.says.name && !sent.known.contains(&it.id)),
        };
        let Some(there) = there else { return Ok(None) };
        let says = &sent.seen.says;
        if says.name != there.name || !has_text(self.ask, &sent.seen, &there)? {
            return Ok(None);
        }
        // With another description or other labels it can still be the one from before.
        let is_whole = has_rest(says, &there);
        let is_before = self.it.on.as_ref().is_some_and(|on| is_still(on, &there));
        Ok((is_whole || !is_before).then_some(there))
    }

    /// Confluence took it, and has something else now.
    fn different(&mut self, sent: &Sent) -> Result<Saved, NoResult> {
        let there = match &self.it.id {
            Some(id) => match self.ask.ask(|client| calls::one(client, id)) {
                Ok(there) => Some(there),
                Err(Asked::Gone) => None,
                Err(why) => return Err(why.into()),
            },
            None => {
                let mut all = self.list()?.into_iter();
                all.find(|it| it.name == sent.seen.says.name && !sent.known.contains(&it.id))
            }
        };
        match there {
            Some(there) => self.came_back(sent, there),
            None => Ok(Saved::Unsure),
        }
    }

    /// The text is right. The description and the labels can still be different. The draft goes away
    /// when this was all of it and nobody typed on.
    fn arrived(&mut self, sent: &Sent, there: Template, is_all: bool) -> Result<Saved, NoResult> {
        if !has_rest(&sent.seen.says, &there) {
            return self.came_back(sent, there);
        }
        let on = Seen {
            says: sent.seen.says.clone(),
            storage: there.storage.clone(),
        };
        let (id, wrote) = (there.id.clone(), &sent.wrote);
        // The old text can still have to go.
        let keeps_old = self.is_old && !is_all;
        let is_done = self.change(|it| {
            (it.id, it.sent) = (Some(id), None);
            it.settle(sent, on);
            if !keeps_old {
                it.old = None;
            }
            is_all && !sent.is_apart && is_same(&it.says, wrote)
        })?;
        let draft = self.draft;
        self.copy.with(|store| {
            store.put_template(&there)?;
            match is_done {
                true => store.drop_template_draft(draft),
                false => Ok(()),
            }
        })?;
        Ok(Saved::Done(there))
    }

    fn came_back(&mut self, sent: &Sent, there: Template) -> Result<Saved, NoResult> {
        let now = seen(self.ask, &there)?;
        let id = there.id.clone();
        self.change(|it| {
            (it.id, it.sent) = (Some(id), None);
            let old = it.on.clone();
            it.settle(sent, now);
            // Without what someone else did, it would take that away.
            if it.old.is_none() && !sent.is_apart {
                it.old = old;
            }
        })?;
        self.copy.with(|store| store.put_template(&there))?;
        Ok(Saved::Different(there))
    }

    fn refused(&self, name: &str, why: Asked) -> Result<Saved, NoResult> {
        match why {
            Asked::Gone if self.it.id.is_some() => return Ok(Saved::Gone),
            // Confluence only says it in words.
            Asked::Refused { status: 400, .. } => {
                let own = self.it.id.as_ref();
                let is_it = |it: &Template| it.name == name && Some(&it.id) != own;
                if self.list().is_ok_and(|all| all.iter().any(is_it)) {
                    return Ok(Saved::NameTaken);
                }
            }
            _ => {}
        }
        Err(why.into())
    }
}

/// Keeps whether a request that failed may have arrived.
fn told(failed: Failed, arrived: &mut bool) -> ApiError {
    let is_theirs = matches!(failed.error, ApiError::Refused { status, .. } if status >= 500);
    *arrived = failed.may_have_arrived || is_theirs;
    match failed.error {
        ApiError::Refused { status: 401, .. } => ApiError::SignIn,
        ApiError::Refused { status: 403, .. } => ApiError::NotAllowed,
        ApiError::Refused { status: 404, .. } => ApiError::NotFound,
        error => error,
    }
}

/// The description and the labels.
fn has_rest(says: &Says, there: &Template) -> bool {
    says.about == there.about && in_order(&says.labels) == in_order(&there.labels)
}

/// Both changes in one. `None` when they changed the same.
pub fn together(base: &Says, mine: &Says, theirs: &Says) -> Option<Says> {
    fn one<T: Clone + PartialEq>(base: &T, mine: &T, theirs: &T) -> Option<T> {
        match () {
            _ if mine == base || mine == theirs => Some(theirs.clone()),
            _ if theirs == base => Some(mine.clone()),
            _ => None,
        }
    }
    let text = |it: &Says| Text {
        title: it.name.clone(),
        doc: it.doc.clone(),
        version: None,
    };
    let text = merge(&text(base), &text(mine), &text(theirs));
    if !text.both.is_empty() {
        return None;
    }
    let (was, theirs_now) = (&base.labels, &theirs.labels);
    let mut labels: Vec<String> = theirs_now.clone();
    labels.retain(|it| mine.labels.contains(it) || !was.contains(it));
    let added = mine.labels.iter().filter(|it| !was.contains(it));
    for label in added {
        if !labels.contains(label) {
            labels.push(label.clone());
        }
    }
    Some(Says {
        name: text.title,
        about: one(&base.about, &mine.about, &theirs.about)?,
        labels,
        doc: text.doc,
    })
}

/// The answer to [`Saved::Conflict`]: mine goes over theirs with the next [`save`], or the draft
/// goes away.
pub fn choose(
    draft: i64,
    theirs: Seen,
    is_mine: bool,
    copy: &mut impl Reach,
) -> Result<(), NoResult> {
    copy.with(|store| match is_mine {
        true => store
            // An old one from before theirs would take that away later.
            .change_template_draft(draft, |it| {
                (it.on, it.old, it.before) = (Some(theirs), None, None)
            })
            .map(drop),
        false => store.drop_template_draft(draft),
    })
}

/// After [`Saved::Gone`]: the next [`save`] makes a new one.
pub fn make_again(draft: i64, copy: &mut impl Reach) -> Result<(), NoResult> {
    copy.with(|store| {
        store.change_template_draft(draft, |it| {
            (it.id, it.on, it.old) = (None, None, None);
            (it.sent, it.before) = (None, None);
        })?;
        Ok(())
    })
}

/// Deletes a template for good. One that was gone already is fine.
pub fn delete(ask: &WikiAsk, template: &Template, copy: &mut impl Reach) -> Result<(), NoResult> {
    if template.from == From::Blueprint {
        return Err(Asked::NotAllowed.into());
    }
    let there = |client: &Client| calls::one(client, &template.id).map(drop);
    // One that is gone gives 400, and so does one that this person may not delete.
    let deleted = ask.ask(|client| calls::delete(client, &template.id).map_err(|it| it.error));
    if let Err(why) = deleted {
        match ask.ask(there) {
            Err(Asked::Gone) => {}
            Ok(()) if matches!(why, Asked::Refused { status: 400, .. } | Asked::Gone) => {
                return Err(Asked::NotAllowed.into());
            }
            _ => return Err(why.into()),
        }
    }
    copy.with(|store| store.drop_template(&template.id))
}

#[cfg(test)]
mod tests;
