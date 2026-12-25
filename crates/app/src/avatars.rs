//! Profile pictures, and those of spaces, for whatever is on the screen.

use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
};

use chrono::{DateTime, TimeDelta, Utc};
use gpui_kit::{App, AppContext, Global, Image};
use jirst_core::{
    avatars::{self, Kept},
    files::Files,
};

use crate::{
    panel::{pictures::Source, rich_text::Picture},
    shell::LocalCopy,
};

/// How many are fetched at the same time.
const LANES: usize = 4;
/// How long to wait after a failure that can pass, such as no connection.
const SOON: TimeDelta = TimeDelta::minutes(5);

/// The pictures of the site that is open. Whoever draws one asks here for every frame.
pub struct Avatars {
    copy: LocalCopy,
    source: Source,
    /// The address for each account. Emptied when sync brings something new.
    addresses: HashMap<String, Option<String>>,
    // ponytail: they stay until the app stops. Few people have a picture, and those are small.
    found: HashMap<String, Found>,
    waiting: VecDeque<String>,
    busy: usize,
    /// Sessions can follow each other, and an answer for the one before doesn't count.
    session: u64,
}

impl Global for Avatars {}

#[derive(Default)]
struct Found {
    image: Option<Arc<Image>>,
    /// From when to ask again. `None` while it is on its way.
    again: Option<DateTime<Utc>>,
}

impl Avatars {
    /// From now on, the pictures of this session.
    pub fn start(copy: LocalCopy, source: Source, cx: &mut App) {
        let before = cx.try_global::<Avatars>().map_or(0, |it| it.session);
        cx.set_global(Avatars {
            copy,
            source,
            addresses: HashMap::new(),
            found: HashMap::new(),
            waiting: VecDeque::new(),
            busy: 0,
            session: before + 1,
        });
    }

    /// Drops everything after signing out.
    pub fn stop(cx: &mut App) {
        if cx.has_global::<Avatars>() {
            // GPUI keeps the decoded ones until someone says they can go.
            for found in cx.remove_global::<Avatars>().found.into_values() {
                if let Some(image) = found.image {
                    image.remove_asset(cx);
                }
            }
        }
    }

    /// Work items came in, and those can have a new picture of someone.
    pub fn news(cx: &mut App) {
        if cx.has_global::<Avatars>() {
            cx.global_mut::<Avatars>().addresses.clear();
        }
    }

    /// The picture of a person, if it's here. Gets it when it isn't.
    pub fn picture(account_id: &str, cx: &mut App) -> Option<Arc<Image>> {
        let this = cx
            .has_global::<Avatars>()
            .then(|| cx.global_mut::<Avatars>())?;
        if !this.addresses.contains_key(account_id) {
            let store = this.copy.store.borrow();
            let address = store.as_ref()?.avatar_address(account_id).ok().flatten();
            this.addresses.insert(account_id.into(), address);
        }
        let address = this.addresses[account_id].clone()?;
        Avatars::at(&address, cx)
    }

    /// The picture at this address, which Jira gave.
    pub fn at(address: &str, cx: &mut App) -> Option<Arc<Image>> {
        let this = cx
            .has_global::<Avatars>()
            .then(|| cx.global_mut::<Avatars>())?;
        if !avatars::allowed(address, &this.source.session.credentials.site) {
            return None;
        }
        let is_new = !this.found.contains_key(address);
        let found = this.found.entry(address.into()).or_default();
        let image = found.image.clone();
        if is_new || found.again.is_some_and(|again| again <= Utc::now()) {
            found.again = None;
            this.waiting.push_back(address.into());
            Avatars::next(cx);
        }
        image
    }

    fn next(cx: &mut App) {
        let this = cx.global_mut::<Avatars>();
        if this.busy == LANES {
            return;
        }
        let Some(address) = this.waiting.pop_front() else {
            return;
        };
        this.busy += 1;
        let (source, session) = (this.source.clone(), this.session);
        cx.spawn(async move |cx| {
            let (from, wanted) = (source.clone(), address.clone());
            let reading = cx.background_spawn(async move { from_here(&from, &wanted) });
            let kept = reading.await;
            let is_old = kept.as_ref().is_none_or(|it| it.again <= Utc::now());
            // An old one shows while the new one is on its way.
            let again = kept.as_ref().filter(|_| !is_old).map(|it| it.again);
            let bytes = kept.and_then(|it| it.bytes);
            if !cx.update(|cx| Avatars::show(session, &address, bytes, again, cx)) {
                return;
            }
            if is_old {
                let wanted = address.clone();
                let asking = cx.background_spawn(async move { from_jira(&source, &wanted) });
                let new = asking.await;
                let again = Some(new.again);
                if !cx.update(|cx| Avatars::show(session, &address, new.bytes, again, cx)) {
                    return;
                }
            }
            cx.update(|cx| {
                cx.global_mut::<Avatars>().busy -= 1;
                Avatars::next(cx);
            });
        })
        .detach();
    }

    /// Takes in what was found. `again` is `None` when more is coming. Tells whether the session is
    /// still the same.
    fn show(
        session: u64,
        address: &str,
        bytes: Option<Vec<u8>>,
        again: Option<DateTime<Utc>>,
        cx: &mut App,
    ) -> bool {
        let is_same = cx
            .try_global::<Avatars>()
            .is_some_and(|it| it.session == session);
        if !is_same {
            return false;
        }
        let this = cx.global_mut::<Avatars>();
        let found = this.found.entry(address.into()).or_default();
        found.again = again;
        if let Some(Picture::Ready(image)) = bytes.map(Picture::read)
            && found.image.as_ref().is_none_or(|old| *old != image)
        {
            let old = found.image.replace(image);
            if let Some(old) = old {
                old.remove_asset(cx);
            }
            cx.refresh_windows();
        }
        true
    }
}

/// What this computer has, also when it's old.
fn from_here(source: &Source, address: &str) -> Option<Kept> {
    let read = || Files::open(&source.session)?.avatar(address);
    source.reader.read(read)?.ok()?
}

fn from_jira(source: &Source, address: &str) -> Kept {
    let now = Utc::now();
    let asked = source.questions.as_ref();
    match asked.map(|it| avatars::fetch(address, &**it, now)) {
        Some(Ok(new)) => {
            // Without this it's fetched again next time.
            let keep = || Files::open(&source.session)?.keep_avatar(address, &new);
            let all = source.reader.read(keep);
            all.and_then(Result::ok).unwrap_or(new)
        }
        None | Some(Err(_)) => Kept {
            bytes: None,
            again: now + SOON,
        },
    }
}

#[cfg(test)]
mod tests;
