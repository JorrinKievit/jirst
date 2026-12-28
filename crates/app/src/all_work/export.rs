//! Writing what a search found to a CSV file, away from the screen.

use std::{
    collections::HashSet,
    env, io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    time::Duration,
};

use chrono::Utc;
use gpui_kit::{
    App, Context, IntoElement, SharedString, Task, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        Disableable, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenuItem},
        tooltip::Tooltip,
    },
    div,
    prelude::*,
};
use jirst_core::{
    ask::Questions,
    edits::is_new,
    files::{downloads, safe_name, write_whole},
    jql::{Names, Query, parse},
    model::{Reference, WorkItem},
    query::{AnsweredBy, SYSTEM_FILTERS, ask_jira, write_csv},
    session::Session,
    site::SiteUrl,
    store::Store,
};
use url::form_urlencoded::byte_serialize;

use super::{AllWork, Base};
use crate::{
    board::card::shown_key,
    edit::{many::work_items, why},
    message::Notification,
    releases::done,
    shell::{Reader, thousands},
    theme::ActiveRoles,
    ui::Hint,
};

pub const THESE: &str = "CSV, these columns";
pub const ALL: &str = "CSV, all fields";
/// How many work items are read at once. Closing the local copy waits for that.
const BATCH: usize = 200;
/// With fewer it is done before anyone can read how far it is.
const MANY: usize = 1000;
/// In bytes, without the date.
pub(crate) const LONGEST_NAME: usize = 100;
/// Between two times that the screen says how far it is.
const TICK: Duration = Duration::from_millis(100);
const IN_USE: &str = "It may be open in another program, or you can't write there.";

/// How far it is.
#[derive(Default)]
pub(super) struct Progress {
    pub done: AtomicUsize,
    /// Someone chose where, so it goes on by itself.
    pub is_going: AtomicBool,
    /// 0 until every work item is known.
    pub total: AtomicUsize,
    /// Someone doesn't want it any more.
    pub stop: AtomicBool,
}

/// A file that is being written. It stops when this goes away.
pub(super) struct Export {
    pub progress: Arc<Progress>,
    _tasks: [Task<()>; 2],
}

impl Drop for Export {
    fn drop(&mut self) {
        self.progress.stop.store(true, Relaxed);
    }
}

impl Export {
    /// `None` while there is nothing to say.
    fn text(&self, is_short: bool) -> Option<String> {
        let count = |it: &AtomicUsize| it.load(Relaxed);
        let (done, total) = (count(&self.progress.done), count(&self.progress.total));
        let done = thousands(done as u64);
        let text = match total {
            0 if !self.progress.is_going.load(Relaxed) => return None,
            // Jira can take a while to answer, and only then it stops.
            _ if self.progress.stop.load(Relaxed) => "Stopping…".into(),
            0 if done == "0" => "Getting work items from Jira".into(),
            0 if is_short => format!("{done} so far"),
            0 => format!("Getting work items from Jira, {done} so far"),
            total if total <= MANY => return None,
            total => {
                let total = thousands(total as u64);
                match is_short {
                    true => format!("{done} of {total}"),
                    false => format!("Writing {done} of {total}"),
                }
            }
        };
        Some(text)
    }

    pub fn has_text(&self) -> bool {
        self.text(false).is_some()
    }
}

/// Asks Jira for a whole search, because only a part of it is here.
struct Rest {
    query: Query,
    part: String,
    questions: Arc<dyn Questions>,
}

/// Everything that writing needs, so it can go on while the screen does something else.
struct Job {
    session: Session,
    reader: Reader,
    ids: Vec<u64>,
    /// Those that weren't copied. Others that aren't there any more were deleted.
    not_here: HashSet<u64>,
    rest: Option<Rest>,
    columns: Vec<Reference>,
    progress: Arc<Progress>,
}

pub(crate) enum End {
    /// How many are in it, and how many of those only by their number.
    Saved(usize, usize),
    Stopped,
    Failed(String),
}

impl Job {
    /// Blocking, so call it on a background thread.
    fn run(mut self, path: &Path) -> End {
        if self.rest.is_none() {
            self.progress.total.store(self.ids.len(), Relaxed);
        }
        self.progress.is_going.store(true, Relaxed);
        if let Some(rest) = self.rest.take() {
            match self.all_ids(&rest) {
                Ok(ids) => {
                    self.not_here = ids.iter().copied().collect();
                    self.ids = ids;
                }
                Err(end) => return end,
            }
        }
        self.progress.done.store(0, Relaxed);
        self.progress.total.store(self.ids.len(), Relaxed);
        let (mut count, mut missing) = (0, 0);
        // ponytail: when Jirst quits halfway, a file that ends with `.part` stays behind. Delete it
        // at the next start if that happens in practice.
        let written = write_whole(path, |out| self.write(out, &mut count, &mut missing));
        match written {
            Ok(()) => End::Saved(count, missing),
            Err(_) if self.is_stopped() => End::Stopped,
            Err(error) => End::Failed(why_not_written(&error)),
        }
    }

    fn is_stopped(&self) -> bool {
        self.progress.stop.load(Relaxed)
    }

    fn all_ids(&self, rest: &Rest) -> Result<Vec<u64>, End> {
        let each = |found: &jirst_core::query::Results| {
            self.progress.done.store(found.ids.len(), Relaxed);
            if self.reader.read(|| ()).is_none() {
                // Someone signed out.
                self.progress.stop.store(true, Relaxed);
            }
            !self.is_stopped()
        };
        let (questions, query) = (&*rest.questions, &rest.query);
        let answer = ask_jira(questions, query, &rest.part, |_| true, Utc::now(), each);
        if self.is_stopped() {
            return Err(End::Stopped);
        }
        match answer {
            Ok(results) if results.complete => Ok(results.ids),
            // Part of them would look like all of them.
            Ok(_) => Err(End::Failed("Jira stopped answering halfway.".into())),
            Err(error) => Err(End::Failed(why(&error))),
        }
    }

    fn write(
        &self,
        out: &mut impl io::Write,
        count: &mut usize,
        missing: &mut usize,
    ) -> io::Result<()> {
        // Someone signed out, so there is nothing to read any more.
        let closed = || {
            self.progress.stop.store(true, Relaxed);
            io::Error::from(io::ErrorKind::Interrupted)
        };
        let names = self.reader.read(|| {
            let store = Store::open(&self.session.db_path, &self.session.db_key)?;
            Names::load(&store, &self.session.account.account_id)
        });
        let names = names.ok_or_else(closed)?.map_err(io::Error::other)?;
        let mut failed = None;
        let mut batches = self.ids.chunks(BATCH);
        let mut batch = Vec::new().into_iter();
        let mut read = 0;
        let items = std::iter::from_fn(|| {
            if self.is_stopped() {
                failed = Some(io::ErrorKind::Interrupted.into());
                return None;
            }
            // Everything in a batch can be deleted.
            while batch.len() == 0 {
                match self.reader.read(|| self.read(batches.next()?)) {
                    Some(Some(Ok(items))) => {
                        // How many were done before this batch.
                        self.progress.done.store(read, Relaxed);
                        read = (read + BATCH).min(self.ids.len());
                        batch = items.into_iter();
                    }
                    Some(Some(Err(error))) => {
                        failed = Some(error);
                        return None;
                    }
                    Some(None) => return None,
                    None => {
                        failed = Some(closed());
                        return None;
                    }
                }
            }
            let (item, is_here) = batch.next()?;
            *count += 1;
            *missing += usize::from(!is_here);
            Some(item)
        });
        write_csv(out, items, &self.columns, &names)?;
        // The lines end when something goes wrong, and then they aren't all of them.
        failed.map_or(Ok(()), Err)
    }

    /// These work items without the deleted ones, and whether each is here. Of the others there is
    /// only a number.
    fn read(&self, ids: &[u64]) -> Option<io::Result<Vec<(WorkItem, bool)>>> {
        let read = || {
            let store = Store::open(&self.session.db_path, &self.session.db_key)?;
            let mut items = Vec::with_capacity(ids.len());
            for id in ids {
                let key = store.key_of(*id)?;
                let item = match &key {
                    Some(key) => store.work_item(key)?,
                    None => None,
                };
                match item {
                    Some(mut item) => {
                        item.key = shown_key(&item.key).to_string();
                        items.push((item, true));
                    }
                    // Jira can give a new one its real id meanwhile, and then this one is gone.
                    None if key.is_none() && (is_new(*id) || self.not_here.contains(id)) => {
                        items.push((nameless(*id), false));
                    }
                    // It was deleted since the search.
                    None => {}
                }
            }
            Ok::<_, jirst_core::store::StoreError>(items)
        };
        Some(read().map_err(io::Error::other))
    }
}

/// The line of a work item that isn't in the local copy.
fn nameless(id: u64) -> WorkItem {
    WorkItem {
        id,
        key: id.to_string(),
        space_key: String::new(),
        updated: Utc::now(),
        fields: serde_json::json!({"summary": "This work item isn't copied"}),
    }
}

/// The search in Jira.
pub fn address(site: &SiteUrl, jql: &str) -> String {
    let jql: String = byte_serialize(jql.as_bytes()).collect();
    format!("{site}/issues/?jql={jql}")
}

impl AllWork {
    pub fn ticked(&self, cx: &App) -> Vec<u64> {
        self.table.read(cx).selected(cx)
    }

    /// Why there can't be a file now.
    pub fn why_not_exported(&self, cx: &App) -> Option<&'static str> {
        if self.export.is_some() {
            return Some("Finish the other export first");
        }
        if !self.ticked(cx).is_empty() {
            return None;
        }
        let found = self.found.as_ref().filter(|_| self.trouble.is_none());
        let Some(found) = found else {
            return Some("There is nothing to export");
        };
        let is_empty = self.table.read(cx).ids(cx).is_empty() && found.not_here.is_empty();
        match () {
            () if self.asking.is_some() => Some("Jira is still answering"),
            () if self.area.read(cx).is_copying() => Some("Jirst is still copying the site"),
            () if is_empty => Some("There is nothing to export"),
            () if !found.complete && self.is_offline(cx) => {
                Some("Jira has to send the rest first, and there's no connection")
            }
            () => None,
        }
    }

    /// Such as "Quotes 2026-12-24.csv".
    pub(super) fn file_name(&self, cx: &App) -> String {
        // Someone can have changed the query since, and then it isn't about this file.
        let is_shown = |jql: &str| {
            let clause = self.shown.as_ref().map(|it| &it.clause);
            parse(jql).is_ok_and(|query| Some(&query.clause) == clause)
        };
        let named = match (&self.search.base, self.filter()) {
            (_, Some(filter)) => self.filter_jql.as_deref().map(|jql| (&*filter.name, jql)),
            (Some(Base::System(name)), _) => {
                let mut all = SYSTEM_FILTERS.iter();
                all.find(|(it, _)| it == name).copied()
            }
            _ => None,
        };
        let named = named.filter(|(_, jql)| is_shown(jql));
        let name = named.map_or("Work items", |(name, _)| name);
        // The date has to fit after it.
        let name = name[..name.floor_char_boundary(LONGEST_NAME)].trim_end();
        let now = Utc::now();
        let today = match self.area.read(cx).names() {
            Some(names) => now.with_timezone(&names.zone()).date_naive(),
            None => now.date_naive(),
        };
        // Someone can call a filter "a.b", and then only this one is an ending.
        safe_name(&format!("{name} {today}.csv"))
    }

    /// The search in Jira, for the other formats.
    fn search_url(&self) -> String {
        address(&self.session.credentials.site, &self.search.jql)
    }

    /// All fields start with the ones on screen, so what people look at comes first.
    fn exported(&self, all_fields: bool, cx: &App) -> Vec<Reference> {
        let mut columns = self.table.read(cx).fields(cx).to_vec();
        if all_fields {
            let mut others = self.columns.fields.clone();
            others.retain(|it| !columns.iter().any(|column| column.id == it.id));
            others.sort_by_cached_key(|it| it.name.to_lowercase());
            columns.extend(others);
        }
        columns
    }

    /// Asks where, and writes the selected rows there, or else everything the search found.
    pub fn export(&mut self, all_fields: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.why_not_exported(cx).is_some() {
            return;
        }
        let mut ids = self.ticked(cx);
        let (mut rest, mut not_here) = (None, HashSet::new());
        if ids.is_empty()
            && let Some(found) = &self.found
        {
            ids.clone_from(&found.all);
            not_here.extend(&found.not_here);
            if let (false, AnsweredBy::Jira { part, .. }) = (found.complete, &found.by) {
                let (Some(query), Some(questions)) = (self.shown.clone(), self.questions(cx))
                else {
                    return;
                };
                let part = part.clone();
                rest = Some(Rest {
                    query,
                    part,
                    questions,
                });
            }
        }
        let mut columns = self.exported(all_fields, cx);
        if !columns.iter().any(|it| it.id == "issuekey") {
            // Otherwise nobody knows which work item a line is about.
            columns.splice(0..0, self.columns.field("issuekey"));
        }
        let progress = Arc::<Progress>::default();
        let mut job = Job {
            session: self.session.clone(),
            reader: self.copy.reader(),
            ids,
            not_here,
            rest,
            columns,
            progress: progress.clone(),
        };
        let folder = downloads().or_else(env::home_dir);
        let folder = folder.unwrap_or_else(|| PathBuf::from("."));
        let asking = cx.prompt_for_new_path(&folder, Some(&self.file_name(cx)));
        // Someone who opens many other screens still gets the file, and hears about it.
        let (shell, keep) = (self.shell.clone(), cx.entity());
        let writing = cx.spawn_in(window, async move |this, cx| {
            let path = match asking.await {
                Ok(Ok(Some(path))) => with_ending(path).map_err(End::Failed),
                // Someone cancelled it.
                Ok(Ok(None)) | Err(_) => Err(End::Stopped),
                Ok(Err(error)) => Err(End::Failed(error.to_string())),
            };
            // Jira can have given a new one its id while someone chose.
            let _ = shell.update(cx, |shell, _| {
                for id in &mut job.ids {
                    *id = shell.id_now(*id);
                }
            });
            let to = path.as_ref().ok().cloned();
            let end = match path {
                Ok(path) => cx.background_spawn(async move { job.run(&path) }).await,
                Err(end) => end,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                // "Stop" goes away.
                if this.stop_focus.is_focused(window) {
                    this.export_focus.focus(window, cx);
                }
                this.export = None;
                cx.notify();
            });
            let _ = shell.update(cx, |shell, cx| {
                if let Some(said) = said(end, to) {
                    shell.notify(said, cx);
                }
            });
            drop(keep);
        });
        let ticking = cx.spawn(async move |this, cx| {
            let mut shown = None;
            loop {
                cx.background_executor().timer(TICK).await;
                let tick = |this: &mut AllWork, cx: &mut Context<AllWork>| {
                    let now = this.export.as_ref().and_then(|it| it.text(false));
                    // Not while nothing changes, such as when someone chooses where.
                    if now != shown {
                        shown = now;
                        cx.notify();
                    }
                };
                if this.update(cx, tick).is_err() {
                    return;
                }
            }
        });
        self.export = Some(Export {
            progress,
            _tasks: [writing, ticking],
        });
        cx.notify();
    }

    fn stop_export(&mut self, cx: &mut Context<Self>) {
        if let Some(export) = &self.export {
            export.progress.stop.store(true, Relaxed);
            cx.notify();
        }
    }

    /// How far a large file is.
    pub(super) fn export_line(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let export = self.export.as_ref()?;
        let whole = SharedString::from(export.text(false)?);
        let text = SharedString::from(export.text(self.is_tight())?);
        let stop = Button::new("stop-export")
            .ghost()
            .small()
            .label("Stop")
            .accessibility_label("Stop exporting")
            .track_focus(&self.stop_focus)
            .disabled(export.progress.stop.load(Relaxed))
            .on_click(cx.listener(|this, _, _, cx| this.stop_export(cx)));
        let text = div()
            .id("exporting")
            .aria_label(whole.clone())
            .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
            .min_w_0()
            .truncate()
            .text_color(cx.roles().text_muted)
            .child(text)
            .test_support();
        Some(h_flex().min_w_0().gap_1().child(text).child(stop))
    }

    pub(super) fn export_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let why_not = self.why_not_exported(cx);
        let (this, count) = (cx.weak_entity(), self.ticked(cx).len());
        let url = self.search_url();
        Button::new("export")
            .ghost()
            .small()
            .icon(IconName::Download)
            .accessibility_label("Export")
            .map(|button| match self.is_tight() {
                true => button,
                false => button.label("Export").dropdown_caret(true),
            })
            .track_focus(&self.export_focus)
            .disabled(why_not.is_some())
            .hint(match why_not {
                Some(why) => why.into(),
                None if self.is_tight() => "Export".into(),
                None => SharedString::default(),
            })
            .dropdown_menu(move |menu, _, _| {
                let item = |label: &'static str, all_fields: bool| {
                    let this = this.clone();
                    PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        let _ = this.update(cx, |this, cx| this.export(all_fields, window, cx));
                    })
                };
                let url = url.clone();
                let more = PopupMenuItem::new("More in browser");
                menu.when(count > 0, |menu| menu.label(only(count)))
                    .item(item(THESE, false))
                    .item(item(ALL, true))
                    .separator()
                    .item(more.on_click(move |_, _, cx| cx.open_url(&url)))
            })
    }
}

/// So nobody saves less than they think.
pub fn only(selected: usize) -> String {
    format!("Only the {} selected", thousands(selected as u64))
}

/// Why a file couldn't be written, in words that say what to do.
pub(crate) fn why_not_written(error: &io::Error) -> String {
    match error.kind() {
        // 32 is how Windows says that a file is in use.
        io::ErrorKind::PermissionDenied => IN_USE.into(),
        _ if cfg!(windows) && error.raw_os_error() == Some(32) => IN_USE.into(),
        io::ErrorKind::StorageFull => "The disk is full.".into(),
        _ => {
            let why = error.to_string();
            why.split(" (os error").next().unwrap_or_default().into()
        }
    }
}

/// Someone who types a name of their own can leave out the ending, and then nothing opens the file.
pub(crate) fn with_ending(path: PathBuf) -> Result<PathBuf, String> {
    with_one_of(path, &["csv", "txt", "tsv"])
}

/// The same for these endings. The first one is what it gets.
pub(crate) fn with_one_of(path: PathBuf, endings: &[&str]) -> Result<PathBuf, String> {
    let ending = path.extension().and_then(|it| it.to_str());
    // Not whatever comes after a dot, because a name can be "Acme B.V".
    let is_known = |it: &str| endings.contains(&&*it.to_ascii_lowercase());
    if ending.is_some_and(is_known) {
        return Ok(path);
    }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".");
    name.push(endings[0]);
    let path = path.with_file_name(&name);
    // The system only asked about the name without it.
    match path.exists() {
        true => Err(format!("There is already a file {}.", name.display())),
        false => Ok(path),
    }
}

/// That a file is there, with a button to its folder.
pub(crate) fn exported(what: String, message: String, path: Option<PathBuf>) -> Notification {
    let said = done(format!("Exported {what}")).message(message);
    said.action(move |_, _, cx| {
        let path = path.clone();
        Button::new("show-export")
            .label("Show in folder")
            .on_click(cx.listener(move |note, _, window, cx| {
                note.dismiss(window, cx);
                if let Some(path) = path.as_ref().filter(|_| !cfg!(test)) {
                    cx.reveal_path(path);
                }
            }))
    })
}

/// What to say at the end. Nothing to someone who stopped it.
pub(crate) fn said(end: End, path: Option<PathBuf>) -> Option<Notification> {
    match end {
        End::Stopped => None,
        // Someone can be doing something else, and has to know that there is nothing.
        End::Failed(why) => {
            let said = Notification::error(why).title("The file isn't saved");
            Some(said.stays())
        }
        End::Saved(count, missing) => {
            let name = path.as_deref().and_then(Path::file_name);
            let mut message = name.unwrap_or_default().display().to_string();
            match missing {
                0 => {}
                1 => message += ". 1 of them isn't copied, so the file only has its number.",
                count => {
                    let count = thousands(count as u64);
                    message += &format!(
                        ". {count} of them aren't copied, so the file only has their numbers."
                    );
                }
            }
            let said = exported(work_items(count), message, path);
            // After the button, which would keep it there. A warning stays until it is read.
            Some(match missing {
                0 => said.autohide(true),
                _ => said.stays(),
            })
        }
    }
}
