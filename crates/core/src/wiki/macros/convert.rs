//! Has Confluence work out a macro that Jirst can't, and keeps the result for when there is no
//! connection.

use std::{
    sync::{Arc, Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    adf::{self, Block, Macro},
    api::{ApiError, Client},
    editor::from_html,
    edits::is_new,
    store::StoreError,
    wiki::{
        Asked, Store, WikiAsk,
        calls::{V1, address},
        store::MacroResult,
    },
};

/// How many go at once. Each takes one to two seconds.
const AT_ONCE: usize = 4;
/// How long a result counts as new.
const FRESH: TimeDelta = TimeDelta::hours(1);
/// How often to look whether Confluence is done, and for how long.
const LOOK: Duration = Duration::from_millis(300);
pub(in crate::wiki) const PATIENCE: Duration = Duration::from_secs(60);

/// What Confluence made of a macro.
#[derive(Clone)]
#[cfg_attr(test, derive(Debug))]
pub struct Kept {
    /// Without pictures, and without what only works in a browser.
    pub blocks: Vec<Block>,
    pub at: DateTime<Utc>,
    /// Whether it is less than an hour old and of this version of the page. An old one can show
    /// until a new one is there.
    pub is_fresh: bool,
    /// Confluence doesn't know the macro either: the app that it is from is gone.
    pub is_unknown: bool,
}

/// Why there is no result.
#[derive(Debug, thiserror::Error)]
pub enum NoResult {
    #[error(transparent)]
    Asked(#[from] Asked),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("Confluence can only work this out once the page is published")]
    NotPublished,
    /// Something left the copy in the meantime, and the result could name it. Ask again.
    #[error("Something changed while Confluence worked this out. Try again.")]
    Changed,
    #[error("Confluence took too long. Try again later.")]
    TooLong,
    #[error("The copy of Confluence is closed")]
    Closed,
}

/// The copy, for as long as it takes to read or write one thing. Nobody has it open while Confluence
/// works, because that takes seconds, and a file that is open can't be deleted on Windows.
pub trait Reach {
    fn with<T>(
        &mut self,
        act: impl FnOnce(&mut Store) -> Result<T, StoreError>,
    ) -> Result<T, NoResult>;
}

impl Reach for Store {
    fn with<T>(
        &mut self,
        act: impl FnOnce(&mut Store) -> Result<T, StoreError>,
    ) -> Result<T, NoResult> {
        Ok(act(self)?)
    }
}

/// Asks Confluence. All clones wait for each other.
#[derive(Clone)]
pub struct Converter {
    ask: WikiAsk,
    busy: Arc<Busy>,
    patience: Duration,
}

#[derive(Default)]
struct Busy {
    /// What Confluence works on: of each question the keys of its macros.
    keys: Mutex<Vec<Vec<String>>>,
    changed: Condvar,
}

/// A place among those that go at once.
struct Turn<'a> {
    busy: &'a Busy,
    keys: Vec<String>,
}

impl Busy {
    fn keys(&self) -> MutexGuard<'_, Vec<Vec<String>>> {
        self.keys.lock().unwrap_or_else(|it| it.into_inner())
    }

    /// Waits for a place. Never two with the same macro in them: Confluence then gives one the
    /// choices of the other. In one question it keeps them apart.
    // ponytail: after an error the place is free, while Confluence can still work on it for a second.
    fn turn(&self, own: Vec<String>) -> Turn<'_> {
        let is_full = |all: &mut Vec<Vec<String>>| {
            all.len() >= AT_ONCE || all.iter().flatten().any(|it| own.contains(it))
        };
        let keys = self.changed.wait_while(self.keys(), is_full);
        keys.unwrap_or_else(|it| it.into_inner()).push(own.clone());
        Turn {
            busy: self,
            keys: own,
        }
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut all = self.busy.keys();
        // No other one has any of these.
        all.retain(|it| *it != self.keys);
        drop(all);
        self.busy.changed.notify_all();
    }
}

/// The keys of a macro and of those in its body.
fn keys(node: &Value) -> Vec<String> {
    let own = node["attrs"]["extensionKey"].as_str().map(String::from);
    let below = adf::content(node).iter().flat_map(keys);
    own.into_iter().chain(below).collect()
}

/// What was kept of a macro. `doc` is the text that it is in.
pub fn kept(
    it: &Macro,
    page: u64,
    doc: &Value,
    store: &Store,
    now: DateTime<Utc>,
) -> Result<Option<Kept>, StoreError> {
    let Some(node) = node(it, doc) else {
        return Ok(None);
    };
    let Some(result) = store.macro_result(page, &hash(&node))? else {
        return Ok(None);
    };
    let is_same = changed(page, store)? == result.version;
    Ok(Some(Kept {
        is_fresh: is_same && now - result.at < FRESH,
        blocks: adf::read(&result.doc),
        at: result.at,
        is_unknown: is_unknown(&result.doc),
    }))
}

/// Keeps this as what Confluence made of a macro, for tests of the app.
#[doc(hidden)]
pub fn keep(
    it: &Macro,
    page: u64,
    doc: &Value,
    html: &str,
    store: &mut Store,
    at: DateTime<Utc>,
) -> Result<(), StoreError> {
    let hash = node(it, doc).map(|it| hash(&it)).unwrap_or_default();
    let version = changed(page, store)?;
    let asked = store.ask_macro(page, &hash, at)?;
    let doc = read_html(html);
    store.answer_macro(asked, &MacroResult { doc, at, version })?;
    Ok(())
}

impl Converter {
    #[cfg(test)]
    pub(super) fn with_patience(self, patience: Duration) -> Converter {
        Converter { patience, ..self }
    }

    pub fn new(ask: WikiAsk) -> Converter {
        Converter {
            ask,
            busy: Arc::default(),
            patience: PATIENCE,
        }
    }

    /// Asks Confluence and keeps the result. It sends the macro with the id of its page, and
    /// nothing else of the text. This can take seconds, so call it on a background thread.
    pub fn convert(
        &self,
        it: &Macro,
        page: u64,
        doc: &Value,
        copy: &mut impl Reach,
        now: DateTime<Utc>,
    ) -> Result<Kept, NoResult> {
        if is_new(page) {
            return Err(NoResult::NotPublished);
        }
        // A text that changed since the macro was read doesn't have it any more.
        let node = node(it, doc).ok_or(NoResult::Changed)?;
        let hash = hash(&node);
        let mut kept = || copy.with(|store| self::kept(it, page, doc, store, now));
        let before = kept()?.map(|it| it.at);
        let _turn = self.busy.turn(keys(&node));
        // Someone else asked the same while this one waited.
        if let Some(new) = kept()?
            && new.is_fresh
            && Some(new.at) != before
        {
            return Ok(new);
        }
        let (version, asked) =
            copy.with(|store| Ok((changed(page, store)?, store.ask_macro(page, &hash, now)?)))?;
        let html = self.html(node, page)?;
        let result = MacroResult {
            doc: read_html(&html),
            at: now,
            version,
        };
        if !copy.with(|store| store.answer_macro(asked, &result))? {
            return Err(NoResult::Changed);
        }
        Ok(Kept {
            blocks: adf::read(&result.doc),
            at: now,
            is_fresh: true,
            is_unknown: is_unknown(&result.doc),
        })
    }

    fn html(&self, node: Value, page: u64) -> Result<String, NoResult> {
        let node = match adf::kind(&node) {
            "inlineExtension" => json!({"type": "paragraph", "content": [node]}),
            _ => node,
        };
        let doc = json!({"type": "doc", "version": 1, "content": [node]});
        let body = json!({"representation": "atlas_doc_format", "value": doc.to_string()});
        let path = format!("{V1}/contentbody/convert/async");
        let page = page.to_string();
        let to = address(
            &format!("{path}/export_view"),
            &[("contentIdContext", &page)],
        );
        let html = convert(&self.ask, &to, &body, self.patience)?;
        let site = self.ask.ask(|client| Ok(client.address("/")))?;
        Ok(whole_links(&html, &site))
    }
}

/// Has Confluence turn a text into another form, and waits for it. `to` is the address with the
/// form in it.
pub(in crate::wiki) fn convert(
    ask: &WikiAsk,
    to: &str,
    body: &Value,
    patience: Duration,
) -> Result<String, NoResult> {
    let task = ask.ask(|client| {
        let answer = client.post(to, body)?;
        let unreadable = || ApiError::Unexpected("a conversion without an id".into());
        answer["asyncId"]
            .as_str()
            .map(String::from)
            .ok_or_else(unreadable)
    })?;
    let end = Instant::now() + patience;
    loop {
        let look = |client: &Client| {
            let path = format!("{V1}/contentbody/convert/async/{task}");
            let mut answer = client.get(&path, &[])?;
            let value = answer["value"].take();
            match (answer["status"].as_str(), value) {
                (Some("COMPLETED"), Value::String(text)) => Ok(Some(text)),
                (Some("COMPLETED"), Value::Null) => Ok(Some(String::new())),
                (Some("WORKING" | "QUEUED" | "RERUNNING"), _) => Ok(None),
                (status, _) => {
                    let status = status.unwrap_or("nothing");
                    let what = format!("a conversion that is {status}");
                    Err(ApiError::Unexpected(what))
                }
            }
        };
        if let Some(text) = ask.ask(look)? {
            return Ok(text);
        }
        if Instant::now() > end {
            return Err(NoResult::TooLong);
        }
        std::thread::sleep(LOOK);
    }
}

/// Links on the site start at its root, and mean nothing elsewhere.
fn whole_links(html: &str, site: &str) -> String {
    let html = html.replace("href=\"/", &format!("href=\"{site}"));
    let html = html.replace("href='/", &format!("href='{site}"));
    // `//` was another site, or this one again.
    html.replace(&format!("{site}/"), "https://")
}

/// The class of the picture that Confluence gives for a macro of an app that isn't there.
const UNKNOWN: &str = "wysiwyg-unknown-macro";

fn read_html(html: &str) -> Value {
    let mut doc = from_html(html);
    if html.contains(UNKNOWN) {
        doc["attrs"] = json!({UNKNOWN: true});
    }
    doc
}

fn is_unknown(doc: &Value) -> bool {
    doc["attrs"][UNKNOWN] == true && adf::plain(doc).trim().is_empty()
}

/// When the page changed last.
fn changed(page: u64, store: &Store) -> Result<Option<DateTime<Utc>>, StoreError> {
    let content = store.content(page)?;
    Ok(content.and_then(|it| it.version).map(|it| it.at))
}

/// Everything in the macro, so that a changed choice is another one.
fn hash(node: &Value) -> String {
    let hash = Sha256::digest(node.to_string());
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The macro as it is in the text.
// ponytail: of two with the same choices and without ids, as in a draft, this takes the first, also
// when their bodies differ.
pub(super) fn node(it: &Macro, node: &Value) -> Option<Value> {
    let attrs = &node["attrs"];
    let is_it = matches!(
        adf::kind(node),
        "extension" | "inlineExtension" | "bodiedExtension" | "multiBodiedExtension"
    ) && attrs["extensionKey"] == it.key
        && attrs["extensionType"].as_str().unwrap_or_default() == it.app
        && attrs["parameters"] == it.params.raw;
    match is_it {
        true => Some(node.clone()),
        false => adf::content(node)
            .iter()
            .find_map(|child| self::node(it, child)),
    }
}
