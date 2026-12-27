//! What others did on the pages of this person: worked out while the copy stores a newer version, a
//! text or a comment, in the same transaction, by comparing it with what was there.

#[cfg(test)]
mod tests;

use std::{collections::BTreeMap, env, sync::LazyLock};

use chrono::{DateTime, TimeDelta, Utc};
use rusqlite::Transaction;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    Comment, Content, Kind, Life, Text,
    store::{
        notices::{Reader, keep, last_like, reader},
        read_content, read_text,
    },
};
use crate::{
    adf,
    edits::{Person, is_new},
    notices::{Notice, NoticeKind, Wish, mentions, start_of},
    store::StoreError,
};

/// How often likes of one page are told at most.
const LIKES_EVERY: TimeDelta = TimeDelta::days(1);

/// Whether changes of this person count too, for trying it on a site with one account.
static OWN_CHANGES: LazyLock<bool> =
    LazyLock::new(|| env::var_os("JIRST_OWN_CHANGES").is_some_and(|it| it == "1"));

/// Kinds of [`NoticeKind::Page`]. Comments go by their id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum News {
    /// In a comment, or in the text.
    Mentioned {
        comment: Option<u64>,
    },
    /// On a comment of this person, or after one.
    Replied {
        comment: u64,
    },
    Commented {
        comment: u64,
    },
    /// An action item in the text.
    Task,
    /// Or opened again.
    Resolved {
        comment: u64,
    },
    Changed,
    /// A new page or blog post.
    Posted,
    Liked,
}

impl News {
    pub fn comment(self) -> Option<u64> {
        match self {
            News::Mentioned { comment } => comment,
            News::Replied { comment }
            | News::Commented { comment }
            | News::Resolved { comment } => Some(comment),
            News::Task | News::Changed | News::Posted | News::Liked => None,
        }
    }
}

/// What someone wants to be told about pages. Whether the desktop shows details is with
/// [the wishes for Jira](crate::notices::Wishes).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wishes {
    pub mentioned: Wish,
    pub replied: Wish,
    pub commented: Wish,
    pub task: Wish,
    pub resolved: Wish,
    pub changed: Wish,
    pub posted: Wish,
    pub liked: Wish,
    /// What someone chose for one space, by its id.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub spaces: BTreeMap<u64, Wishes>,
}

impl Default for Wishes {
    fn default() -> Wishes {
        Wishes {
            mentioned: Wish::ListAndDesktop,
            replied: Wish::ListAndDesktop,
            commented: Wish::ListAndDesktop,
            task: Wish::ListAndDesktop,
            resolved: Wish::ListAndDesktop,
            changed: Wish::List,
            posted: Wish::List,
            liked: Wish::List,
            spaces: BTreeMap::new(),
        }
    }
}

impl Wishes {
    /// What counts in this space.
    pub fn in_space(&self, space: Option<u64>) -> &Wishes {
        space.and_then(|id| self.spaces.get(&id)).unwrap_or(self)
    }

    /// The choices of this space, which start as those of all spaces.
    pub fn own(&mut self, space: u64) -> &mut Wishes {
        let all = Wishes {
            spaces: BTreeMap::new(),
            ..self.clone()
        };
        self.spaces.entry(space).or_insert(all)
    }

    pub fn of(&self, news: News) -> Wish {
        match news {
            News::Mentioned { .. } => self.mentioned,
            News::Replied { .. } => self.replied,
            News::Commented { .. } => self.commented,
            News::Task => self.task,
            News::Resolved { .. } => self.resolved,
            News::Changed => self.changed,
            News::Posted => self.posted,
            News::Liked => self.liked,
        }
    }

    /// Whether this one gets a message on the desktop. `space` is the id of where its page is.
    pub fn on_desktop(&self, notice: &Notice, space: Option<u64>) -> bool {
        let NoticeKind::Page(news) = notice.kind else {
            return false;
        };
        let wish = self.in_space(space).of(news);
        notice.direct && !notice.read && wish == Wish::ListAndDesktop
    }
}

fn is_text(kind: Kind) -> bool {
    matches!(kind, Kind::Page | Kind::Blog)
}

fn is(who: Option<&String>, me: &str) -> bool {
    who.is_some_and(|it| it == me)
}

/// Whose page it is. Nobody can say who owns an older one, and then it is whoever made it.
fn is_mine(content: &Content, me: &str) -> bool {
    is(content.owner.as_ref().or(content.made_by.as_ref()), me)
}

/// Whether someone wants to know what others do to it: they watch, own or wrote it.
fn is_followed(content: &Content, reader: &Reader) -> bool {
    let me = &reader.me;
    let wrote = content.contributed.is_some() || is(content.made_by.as_ref(), me);
    // Whoever stopped watching a page doesn't want to hear about it.
    (reader.watches_page).unwrap_or_else(|| reader.watches_space || is_mine(content, me) || wrote)
}

fn by_other(by: Option<&String>, reader: &Reader) -> bool {
    *OWN_CHANGES || !is(by, &reader.me)
}

fn is_after(at: DateTime<Utc>, reader: &Reader) -> bool {
    at.timestamp_millis() > reader.since
}

fn notice(page: u64, id: String, news: News, by: Option<&String>, at: DateTime<Utc>) -> Notice {
    Notice {
        // A list has them next to those of Jira.
        id: format!("wiki:{id}"),
        item: page,
        kind: NoticeKind::Page(news),
        // The copy can know the name later.
        by: by.map(|id| Person {
            id: id.clone(),
            name: String::new(),
            email: None,
        }),
        at,
        words: String::new(),
        direct: false,
        read: false,
    }
}

/// What it is called in a sentence.
fn this(content: &Content) -> &'static str {
    match content.kind {
        Kind::Blog => "this blog post",
        _ if content.live => "this live doc",
        _ => "this page",
    }
}

/// How many others like it. `None` when Jirst doesn't know whether this person is one of them.
fn others_like(content: &Content) -> Option<u64> {
    let extras = content.extras.as_ref()?;
    Some(extras.likes.saturating_sub(u64::from(extras.liked?)))
}

/// Before a content is stored. `old` is what the copy has.
pub(super) fn on_content(
    change: &Transaction,
    old: Option<&Content>,
    new: &Content,
    now: DateTime<Utc>,
) -> Result<(), StoreError> {
    let Some(version) = new.version else {
        return Ok(());
    };
    if new.status != Life::Current || !is_text(new.kind) || is_new(new.id) {
        return Ok(());
    }
    let was = old.filter(|it| it.status != Life::Draft);
    let was_at = was.and_then(|it| it.version).map(|it| it.at);
    let likes = others_like(new).filter(|likes| {
        let before = old.and_then(others_like);
        before.is_some_and(|before| *likes > before)
    });
    if was_at == Some(version.at) && likes.is_none() {
        return Ok(());
    }
    let Some(reader) = reader(change, new.space, new.id)? else {
        return Ok(());
    };
    let mut all = Vec::new();
    match was_at {
        None => {
            // When it was published. Of a later version, only when it was started is known.
            let at = match version.number {
                1 => Some(version.at),
                _ => new.made,
            };
            let by = new.made_by.as_ref();
            if let Some(at) = at.filter(|at| is_after(*at, &reader))
                && reader.watches_space
                && by_other(by, &reader)
            {
                let mut it = notice(new.id, format!("new:{}", new.id), News::Posted, by, at);
                it.words = match new.kind {
                    Kind::Blog => "posted this".into(),
                    _ => "made this".into(),
                };
                all.push(it);
            }
        }
        Some(was) => {
            let by = new.changed_by.as_ref();
            if version.at > was
                && is_after(version.at, &reader)
                && by_other(by, &reader)
                && is_followed(new, &reader)
            {
                let id = format!("version:{}:{}", new.id, version.at.timestamp_millis());
                let mut it = notice(new.id, id, News::Changed, by, version.at);
                it.words = format!("changed {}", this(new));
                all.push(it);
            }
        }
    }
    if let Some(likes) = likes
        && is_followed(new, &reader)
        && last_like(change, new.id)?.is_none_or(|last| now - last >= LIKES_EVERY)
    {
        let id = format!("like:{}:{}", new.id, now.timestamp_millis());
        let mut it = notice(new.id, id, News::Liked, None, now);
        it.words = match likes {
            1 => format!("1 person likes {}", this(new)),
            _ => format!("{likes} people like {}", this(new)),
        };
        all.push(it);
    }
    keep(change, new.space, &all)
}

/// The action items that are for this person: the id, the text, and whether it is done.
fn tasks_for<'a>(node: &'a Value, me: &str, found: &mut Vec<(&'a str, String, bool)>) {
    if matches!(node["type"].as_str(), Some("taskItem" | "blockTaskItem")) {
        // Confluence gives it to the first one that it mentions.
        if first_mention(node) == Some(me) {
            let id = node["attrs"]["localId"].as_str().unwrap_or_default();
            found.push((id, start_of(node), node["attrs"]["state"] == "DONE"));
        }
        return;
    }
    for it in adf::content(node) {
        tasks_for(it, me, found);
    }
}

fn first_mention(node: &Value) -> Option<&str> {
    match node["type"].as_str() {
        Some("mention") => node["attrs"]["id"].as_str(),
        _ => adf::content(node).iter().find_map(first_mention),
    }
}

/// Whether it mentions someone apart from giving them an action item.
fn mentions_apart(node: &Value, me: &str) -> bool {
    match node["type"].as_str() {
        Some("mention") => node["attrs"]["id"] == *me,
        Some("taskItem" | "blockTaskItem") if first_mention(node) == Some(me) => false,
        _ => adf::content(node).iter().any(|it| mentions_apart(it, me)),
    }
}

/// Before a text is stored.
pub(super) fn on_text(change: &Transaction, id: u64, new: &Text) -> Result<(), StoreError> {
    let Some(version) = new.version else {
        return Ok(());
    };
    let content = match read_content(change, id) {
        // The next list writes it again.
        Ok(None) | Err(StoreError::Damaged) => return Ok(()),
        content => content?,
    };
    let Some(content) = content.filter(|it| it.status == Life::Current && is_text(it.kind)) else {
        return Ok(());
    };
    let Some(reader) = reader(change, content.space, id)? else {
        return Ok(());
    };
    let me = &*reader.me;
    if !is_after(version.at, &reader) || !mentions(&new.doc, me) {
        return Ok(());
    }
    // The text of what this person just published comes before the page says that it was them.
    let is_known = content.version.is_some_and(|it| it.at >= version.at);
    let by = content.changed_by.as_ref();
    if !is_known || !by_other(by, &reader) {
        return Ok(());
    }
    let by = by.filter(|_| content.version.is_some_and(|it| it.at == version.at));
    let old = match read_text(change, id) {
        Err(StoreError::Damaged) => None,
        old => old?,
    };
    let mut all = Vec::new();
    if !old.as_ref().is_some_and(|it| mentions(&it.doc, me)) && mentions_apart(&new.doc, me) {
        let news = News::Mentioned { comment: None };
        let mut it = notice(id, format!("mention:{id}"), news, by, version.at);
        it.words = format!("mentioned you on {}", this(&content));
        it.direct = true;
        all.push(it);
    }
    let (mut before, mut tasks) = (Vec::new(), Vec::new());
    if let Some(old) = &old {
        tasks_for(&old.doc, me, &mut before);
    }
    tasks_for(&new.doc, me, &mut tasks);
    for (local, words, is_done) in tasks {
        // One that is cut and pasted can get another id.
        if is_done || before.iter().any(|it| it.0 == local || it.1 == words) {
            continue;
        }
        let mut it = notice(id, format!("task:{id}:{local}"), News::Task, by, version.at);
        it.words = words;
        it.direct = true;
        all.push(it);
    }
    keep(change, content.space, &all)
}

/// After comments are stored, each with what the copy had before. `thread` gives the others that
/// answer the same one, and that one itself.
pub(super) fn on_comments(
    change: &Transaction,
    all: &[(Option<Comment>, Comment)],
    thread: impl Fn(&Comment) -> Result<Vec<Comment>, StoreError>,
) -> Result<(), StoreError> {
    for (old, new) in all {
        let is_same = old.as_ref().is_some_and(|old| {
            let is_done = |it: &Comment| it.about.as_ref().map(|it| it.resolved);
            old.version == new.version && is_done(old) == is_done(new)
        });
        if is_same {
            continue;
        }
        let content = match read_content(change, new.page) {
            Ok(None) | Err(StoreError::Damaged) => continue,
            content => content?,
        };
        let Some(content) = content else { continue };
        let Some(reader) = reader(change, content.space, content.id)? else {
            continue;
        };
        let mut told = Vec::new();
        told.extend(resolved(old.as_ref(), new, &reader));
        told.extend(said(old.as_ref(), new, &content, &reader, &thread)?);
        keep(change, content.space, &told)?;
    }
    Ok(())
}

/// Someone resolved a comment of this person, or opened it again.
fn resolved(old: Option<&Comment>, new: &Comment, reader: &Reader) -> Option<Notice> {
    let (old, now) = (old?.about.as_ref()?, new.about.as_ref()?);
    let at = now.at?;
    let is_news = old.resolved != now.resolved
        && is(new.by.as_ref(), &reader.me)
        && by_other(now.by.as_ref(), reader)
        && is_after(at, reader);
    is_news.then(|| {
        let news = News::Resolved { comment: new.id };
        let id = format!("resolved:{}:{}", new.id, at.timestamp_millis());
        let mut it = notice(new.page, id, news, now.by.as_ref(), at);
        it.words = match now.resolved {
            true => "resolved your comment".into(),
            false => "opened your comment again".into(),
        };
        it.direct = true;
        it
    })
}

fn said(
    old: Option<&Comment>,
    new: &Comment,
    content: &Content,
    reader: &Reader,
    thread: impl Fn(&Comment) -> Result<Vec<Comment>, StoreError>,
) -> Result<Option<Notice>, StoreError> {
    let me = &*reader.me;
    let has_mention = mentions(&new.doc, me);
    // Someone who corrects a comment tells nothing new, unless they add a mention.
    let (at, may_tell) = match old {
        Some(old) => (new.version.at, has_mention && !mentions(&old.doc, me)),
        None => (new.at.max(new.version.at), true),
    };
    if !may_tell || !is_after(at, reader) || !by_other(new.by.as_ref(), reader) {
        return Ok(None);
    }
    let comment = new.id;
    let answers_me = || {
        let all = thread(new)?;
        let mut mine = all.iter().filter(|it| is(it.by.as_ref(), me));
        Ok::<_, StoreError>(mine.any(|it| it.id != comment && it.at <= new.at))
    };
    let (id, news, direct) = if has_mention {
        let news = News::Mentioned {
            comment: Some(comment),
        };
        (format!("mention:{}:{comment}", new.page), news, true)
    } else if new.parent.is_some() && answers_me()? {
        (format!("reply:{comment}"), News::Replied { comment }, true)
    } else if is_followed(content, reader) {
        let news = News::Commented { comment };
        (format!("comment:{comment}"), news, is_mine(content, me))
    } else {
        return Ok(None);
    };
    let mut it = notice(new.page, id, news, new.by.as_ref(), at);
    (it.words, it.direct) = (start_of(&new.doc), direct);
    Ok(Some(it))
}
