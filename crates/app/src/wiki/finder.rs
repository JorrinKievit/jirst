//! What search needs from the copy of Confluence, read once for the palette and the screens that
//! search, and the way to Confluence for what isn't in it.

use std::{sync::Arc, time::Duration};

use chrono::Utc;
use chrono_tz::Tz;
use gpui_kit::{App, AppContext, Context, EventEmitter, Task};
use jirst_core::{
    session::Session,
    site::SiteUrl,
    wiki::{
        Asked, WikiEvent, WikiSync,
        calls::search::{Rows, look},
        cql::Now,
        find::{Known, Search},
    },
};

use super::copy::WikiCopy;
use crate::shell::LocalCopy;

/// The first copy brings news all the time, and reading everything takes a moment.
const REST: Duration = Duration::from_secs(1);

/// Asks Confluence on another thread. The text is where a list goes on.
type AskSearch = Arc<dyn Fn(&Search, Option<&str>) -> Result<Rows, Asked> + Send + Sync>;

pub enum FinderEvent {
    /// Something can be different.
    New,
    /// Nobody may see these here any more.
    Gone(Vec<u64>),
    /// The keys of spaces that left the copy.
    Left(Vec<String>),
}

pub struct Finder {
    pub copy: WikiCopy,
    jira: LocalCopy,
    pub site: SiteUrl,
    /// The account id.
    pub me: String,
    known: Option<Arc<Known>>,
    /// Someone looked for something, so it is kept up to date from then on.
    is_used: bool,
    is_old: bool,
    /// There is a copy, but it couldn't be read.
    pub has_failed: bool,
    /// What went while it is read, because that can have started before.
    gone: Vec<u64>,
    reading: Option<Task<()>>,
    /// `None` without sync.
    pub(super) ask: Option<AskSearch>,
}

impl EventEmitter<FinderEvent> for Finder {}

impl Finder {
    pub fn new(
        session: &Session,
        copy: WikiCopy,
        jira: LocalCopy,
        sync: Option<&WikiSync>,
    ) -> Finder {
        let site = session.credentials.site.clone();
        let ask = sync.map(|it| {
            let (ask, site) = (it.ask(), site.clone());
            let search = move |of: &Search, next: Option<&str>| look(&ask, &site, of, next);
            Arc::new(search) as AskSearch
        });
        Finder {
            copy,
            jira,
            site,
            me: session.account.account_id.clone(),
            known: None,
            is_used: false,
            is_old: true,
            has_failed: false,
            gone: Vec::new(),
            reading: None,
            ask,
        }
    }

    /// `None` until it is read, which [`Finder::start`] begins.
    pub fn known(&self) -> Option<&Arc<Known>> {
        self.known.as_ref()
    }

    /// For the time in a query.
    pub fn now(&self) -> Now {
        let store = self.jira.store.borrow();
        let zone = store.as_ref().and_then(|it| it.time_zone().ok().flatten());
        Now {
            at: Utc::now(),
            zone: zone.unwrap_or(Tz::UTC),
            me: self.me.clone(),
            week_start: None,
            space: None,
        }
    }

    /// Someone is going to look for something.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        self.is_used = true;
        if self.is_old && self.reading.is_none() {
            self.read(Duration::ZERO, cx);
        }
    }

    fn read(&mut self, after: Duration, cx: &mut Context<Self>) {
        self.reading = Some(cx.spawn(async move |this, cx| {
            if !after.is_zero() {
                cx.background_executor().timer(after).await;
            }
            let reading = this.update(cx, |this, cx| {
                // What comes in from here on needs another round.
                this.is_old = false;
                this.gone.clear();
                this.copy.read_soon(Known::read, cx)
            });
            let Ok(reading) = reading else { return };
            let read = reading.await;
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                this.has_failed = read.is_err();
                match read {
                    Ok(Some(mut known)) => {
                        if !this.gone.is_empty() {
                            known.forget(&this.gone);
                        }
                        let old = this.known.iter().flat_map(|it| &it.spaces);
                        let left = old.filter(|it| known.space(it.id).is_none());
                        let left: Vec<String> = left.map(|it| it.key.clone()).collect();
                        this.known = Some(Arc::new(known));
                        if !left.is_empty() {
                            this.say(FinderEvent::Left(left), cx);
                        }
                    }
                    // It says so elsewhere, and what was here can be wrong by now.
                    Ok(None) | Err(_) => {
                        this.known = None;
                        // The next news or question tries again.
                        this.is_old = true;
                        return this.say(FinderEvent::New, cx);
                    }
                }
                if this.is_old {
                    this.read(REST, cx);
                }
                this.say(FinderEvent::New, cx);
            });
        }));
    }

    fn say(&mut self, event: FinderEvent, cx: &mut Context<Self>) {
        cx.emit(event);
        cx.notify();
    }

    pub fn hear(&mut self, event: &WikiEvent, cx: &mut Context<Self>) {
        match event {
            WikiEvent::Gone(ids) => {
                if let Some(known) = &mut self.known {
                    Arc::make_mut(known).forget(ids);
                }
                if self.reading.is_some() {
                    self.gone.extend(ids);
                }
                self.say(FinderEvent::Gone(ids.clone()), cx);
            }
            WikiEvent::Unreadable { .. } => {
                (self.known, self.reading, self.is_old) = (None, None, true);
                return self.say(FinderEvent::New, cx);
            }
            WikiEvent::Tree(_)
            | WikiEvent::Changed(_)
            | WikiEvent::Spaces
            | WikiEvent::People
            | WikiEvent::Progress { .. }
            | WikiEvent::ExtrasComplete => {}
            _ => return,
        }
        self.is_old = true;
        if self.is_used && self.reading.is_none() {
            self.read(REST, cx);
        }
    }

    /// Starts to read, also when nothing is new.
    #[cfg(test)]
    pub fn read_now(&mut self, cx: &mut Context<Self>) {
        self.is_old = true;
        self.read(Duration::ZERO, cx);
    }

    /// Whether the store is being read at this moment.
    #[cfg(test)]
    pub fn is_in_store(&self) -> bool {
        self.reading.is_some() && !self.is_old
    }

    /// Whether search is still getting ready.
    pub fn is_reading(&self) -> bool {
        self.known.is_none() && self.reading.is_some()
    }

    /// What Confluence finds.
    pub fn ask(&self, of: Search, next: Option<String>, cx: &App) -> Task<Result<Rows, Asked>> {
        match self.ask.clone() {
            Some(ask) => cx.background_spawn(async move { ask(&of, next.as_deref()) }),
            None => Task::ready(Err(Asked::Offline)),
        }
    }
}
