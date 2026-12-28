//! Changes that Confluence doesn't have yet. Each content has its own queue, in order. What a
//! change does is a [`Step`], and [`STEPS`] has one line per kind.

mod archive;
mod around;
mod audience;
mod classification;
pub(super) mod comments;
mod copy;
mod create;
mod files;
mod folders;
mod import;
mod labels;
mod long_task;
mod lost;
pub(in crate::wiki) mod missing;
mod move_content;
pub(in crate::wiki) mod new_drafts;
mod owner;
mod page_files;
mod rename;
mod restrictions;
mod send;
mod space_look;
mod space_people;
mod spaces;
mod stars;
mod status;
mod tasks;
pub mod templates;
#[cfg(test)]
pub(super) mod tests;
mod title_extras;
mod trash;
#[cfg(test)]
mod tree_tests;
mod versions;
mod watch;

use std::{fmt, time::Duration};

use chrono::{DateTime, Utc};
use rusqlite::Transaction;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use self::comments::{COMMENT, COMMENT_FILE, DELETE_COMMENT, EDIT_COMMENT, LIKE_COMMENT, RESOLVE};
pub use self::{
    around::Undo,
    audience::{Agreed, Audience, Only, Sight, TreeChange, Weighing},
    copy::CopyWith,
    create::{MakeAs, Spot},
    files::{FileBytes, FileError, LARGEST},
    import::{ImportDone, ImportTo, titles_of},
    labels::label,
    long_task::{Doing, LongTask},
    missing::to_the_page,
    move_content::Target,
    new_drafts::{Left, Place as DraftPlace, Thrown, title_taken_text},
    page_files::{FileChange, FileRow, StoppedAbout, StoppedFile},
    spaces::{NewSpace, SpaceChange},
    tasks::tick as tick_in_text,
};
pub(super) use self::{
    around::{lay, lay_space, lay_these},
    files::{Upload, send_pictures},
    lost::is_made_of,
    new_drafts::name_draft,
    send::Place,
};
use super::{
    Content, LayerKind, Space, Store, Text,
    databases::edits::{Add, Change, take_theirs},
    jira::LinkItems,
    publish::{Publish, cancel},
    store::{
        drop_new, edits as rows, from_time, kind_of_batch, layers, put_content, read_text, time,
    },
    sync::{Halt, WikiSyncer},
};
use crate::store::StoreError;

/// By the name that the queue has. A name never changes, because it is in people's files.
const STEPS: &[(&str, &dyn Step)] = &[
    (PUBLISH, &Publish),
    (RENAME, &rename::Rename),
    (CREATE, &create::Create),
    (FILE, &files::File),
    (LABEL, &labels::Label),
    (STAR, &stars::Star),
    (STAR_SPACE, &stars::StarSpace),
    (LIKE, &stars::Like),
    (WATCH, &watch::Watch),
    (WATCH_SPACE, &watch::Watch),
    (WATCH_LABEL, &watch::Watch),
    (WATCHER, &watch::Watch),
    (STATUS, &status::Status),
    (OWNER, &owner::Owner),
    (EMOJI, &title_extras::TitleExtra(EMOJI)),
    (WIDTH, &title_extras::TitleExtra(WIDTH)),
    (COVER, &title_extras::TitleExtra(COVER)),
    (TICK, &tasks::Tick),
    (LINK_ITEMS, &LinkItems),
    (RESTRICT, &restrictions::Restrict),
    (CLASSIFICATION, &classification::Classification),
    (MOVE, &move_content::Move),
    (COPY, &copy::Copy),
    (TRASH, &trash::Trash),
    (RESTORE, &trash::Restore),
    (PURGE, &trash::Purge),
    (THROW, &trash::Throw),
    (ARCHIVE, &archive::Archive),
    (RESTORE_VERSION, &versions::RestoreVersion),
    (DELETE_VERSION, &versions::DeleteVersion),
    (MAKE, &folders::Make),
    (ADD_ENTRIES, &Add),
    (CHANGE_ENTRIES, &Change),
    (MAKE_SPACE, &spaces::MakeSpace),
    (SPACE, &spaces::Detail),
    (CATEGORY, &spaces::Category),
    (DELETE_SPACE, &spaces::DeleteSpace),
    (ROLE, &space_people::Role),
    (THEME, &space_look::Look),
    (NEW_LEVEL, &space_look::NewLevel),
    (COMMENT, &comments::NewComment),
    (EDIT_COMMENT, &comments::EditComment),
    (RESOLVE, &comments::Resolve),
    (LIKE_COMMENT, &comments::LikeComment),
    (DELETE_COMMENT, &comments::DeleteComment),
    (COMMENT_FILE, &files::File),
    (PAGE_FILE, &files::File),
    (CHANGE_FILE, &page_files::ChangeFile),
    (DELETE_FILE, &page_files::DeleteFile),
    (FILE_LABEL, &page_files::FileLabel),
    #[cfg(test)]
    ("untold", &tests::Untold),
];

pub(super) const PUBLISH: &str = "publish";
pub(super) const RENAME: &str = "rename";
/// Of a page that Confluence doesn't have. It goes before everything else about that page.
pub(super) const CREATE: &str = "create";
const FILE: &str = "file";
/// A file that is in no text, or a new version of one. Like the three below it goes beside the
/// other edits of its page, so nothing waits for a large one.
pub(super) const PAGE_FILE: &str = "page file";
/// Its name, comment or page. `about` has the id of the file.
pub(super) const CHANGE_FILE: &str = "change file";
pub(super) const DELETE_FILE: &str = "delete file";
/// `about` has the id of the file and the label.
pub(super) const FILE_LABEL: &str = "file label";
const LABEL: &str = "label";
const STAR: &str = "star";
const STAR_SPACE: &str = "star space";
const LIKE: &str = "like";
const WATCH: &str = "watch";
const WATCH_SPACE: &str = "watch space";
const WATCH_LABEL: &str = "watch label";
/// Someone else who watches.
const WATCHER: &str = "watcher";
const STATUS: &str = "status";
const OWNER: &str = "owner";
const EMOJI: &str = "emoji";
const WIDTH: &str = "width";
const COVER: &str = "cover";
pub(super) const TICK: &str = "tick";
/// Links to work items behind the words that they were made from. See `jira.rs`.
pub const LINK_ITEMS: &str = "link items";
pub(super) const RESTRICT: &str = "restrict";
const CLASSIFICATION: &str = "classification";
pub(super) const MOVE: &str = "move";
pub(super) const COPY: &str = "copy";
pub(super) const TRASH: &str = "trash";
pub(super) const RESTORE: &str = "restore";
pub(super) const PURGE: &str = "purge";
/// Of a page that nobody published.
const THROW: &str = "throw away";
pub(super) const ARCHIVE: &str = "archive";
pub const RESTORE_VERSION: &str = "restore version";
pub const DELETE_VERSION: &str = "delete version";
/// Of a folder or smart link. Like [`CREATE`], it goes before everything else about it.
pub(super) const MAKE: &str = "make";

fn read_data<T: DeserializeOwned>(edit: &WikiEdit) -> Result<T, StoreError> {
    serde_json::from_value(edit.data.clone()).map_err(|_| StoreError::Damaged)
}
/// Of a database. See `databases/edits.rs`.
pub(super) const ADD_ENTRIES: &str = "add entries";
pub(super) const CHANGE_ENTRIES: &str = "change entries";
/// Of a space that Confluence doesn't have.
pub(super) const MAKE_SPACE: &str = "make space";
/// The name, description, overview or archive of a space.
const SPACE: &str = "space";
const CATEGORY: &str = "category";
const DELETE_SPACE: &str = "delete space";
const ROLE: &str = "role";
const THEME: &str = "theme";
/// The classification of new pages in a space.
const NEW_LEVEL: &str = "new level";

pub(super) fn step(name: &str) -> Option<&'static dyn Step> {
    STEPS.iter().find(|it| it.0 == name).map(|it| it.1)
}

/// One kind of change.
pub(crate) trait Step: Sync {
    /// Does it, on what the site has now. The request that changes something goes through
    /// [`WikiSyncer::write`], which remembers that it may have arrived.
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt>;

    /// Looks whether a request without an answer did it. Without a way of its own: whether the
    /// content is already as [`Step::lay`] makes it.
    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let Some((page, _)) = to.look_anywhere(edit.content)? else {
            // It says why.
            return Ok(Arrived::No);
        };
        let mut new = page.clone();
        let is_known = self.lay(&edit.about, edit.to(), &mut new);
        Ok(Arrived::when(is_known && new == page))
    }

    /// Confluence has it. Gets what became of it, before the edit goes.
    fn after(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        to.refresh(edit.content)?;
        to.settle(edit)?;
        Ok(Next::Done)
    }

    /// `new` takes the place of an edit about the same thing that didn't go out. `false` when
    /// nothing is left to change.
    fn replace(&self, _old: &Value, _new: &mut Value) -> bool {
        true
    }

    /// Shows on a content what a change makes of it: `to` in its data. `false` when `on` didn't
    /// say what it was before.
    fn lay(&self, _about: &str, _to: &Value, _on: &mut Content) -> bool {
        false
    }

    /// The same on a space.
    fn lay_space(&self, _about: &str, _to: &Value, _on: &mut Space) -> bool {
        false
    }

    /// The same on a text.
    fn lay_text(&self, _about: &str, _to: &Value, _on: &mut Text) {}

    /// Whether a later comment on the page has to wait for it. Only `false` for what can never
    /// decide who reads that comment.
    fn holds_comments(&self) -> bool {
        true
    }
}

/// What to do with an edit now.
pub(crate) enum Next {
    /// Confluence has it.
    Done,
    /// Someone has to look at it.
    Stop(WikiState),
    /// Not yet. Try it again after this long.
    Later(Duration),
    /// The person took it back in the meantime.
    Dropped,
    /// Another thread sends it, and wakes this one after that.
    OnItsWay,
}

pub(crate) fn refuse(why: Why) -> Next {
    Next::Stop(WikiState::Refused(why))
}

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub(crate) enum Arrived {
    Yes,
    /// And it can't arrive any more, so it can go again at once.
    No,
    /// It can still come, so it goes again after two minutes.
    NotYet,
    /// Look again after this long, and don't send it.
    LookAgain(Duration),
    /// Nobody can see it, so the person has to say.
    Unknown,
    /// Someone has to look at it, for another reason.
    Stop(WikiState),
}

impl Arrived {
    fn when(it_did: bool) -> Arrived {
        match it_did {
            true => Arrived::Yes,
            false => Arrived::NotYet,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum WikiState {
    Waiting,
    /// On its way, or its answer got lost.
    Sending,
    /// Someone has changes in the browser that aren't published, see [`Store::browser_changes`]. Or
    /// more people would see something after a change in the tree, see [`WikiEdit::asks`].
    Asks,
    /// Someone else changed the same. For a text see [`Store::conflict`], and for a title
    /// and a role `theirs` in the data.
    Conflict,
    /// Nobody can see whether it arrived. "Try again" sends it once more.
    Unsure,
    Refused(Why),
}

impl WikiState {
    pub(super) fn name(&self) -> &'static str {
        match self {
            WikiState::Waiting => "waiting",
            WikiState::Sending => "sending",
            WikiState::Asks => "asks",
            WikiState::Conflict => "conflict",
            WikiState::Unsure => "unsure",
            WikiState::Refused(_) => "refused",
        }
    }

    pub(super) fn read(name: &str, why: Option<Why>) -> Option<WikiState> {
        Some(match name {
            "waiting" => WikiState::Waiting,
            "sending" => WikiState::Sending,
            "asks" => WikiState::Asks,
            "conflict" => WikiState::Conflict,
            "unsure" => WikiState::Unsure,
            "refused" => WikiState::Refused(why?),
            _ => return None,
        })
    }
}

/// Why Confluence didn't do it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug))]
pub enum Why {
    /// See [`Store::restore_and_publish`].
    Trashed,
    Gone,
    NotAllowed,
    /// The same part didn't arrive twice.
    LeftOut,
    /// The action item isn't in the text any more.
    NoTask,
    /// Nothing has the label.
    NoLabel,
    /// The site is on a free plan, or this person may not.
    CantRestrict,
    /// This person would lose the right to edit it. See [`Store::restrict_anyway`].
    LocksYouOut,
    /// A new title or a file that waited for a restriction, and that one was taken back.
    NotRestricted,
    /// The copy has the change, and it is damaged.
    Unreadable,
    SpaceGone,
    /// Another space has the key, maybe one that this person can't see.
    KeyTaken,
    NoSpaces,
    /// The site is on a free plan or has old permissions, or this person may not.
    RolesStay,
    LastAdministrator,
    /// Another page or blog post in the space has this title. `None` when this person can't see
    /// that one.
    TitleTaken(Option<u64>),
    /// The space or the page above a new page.
    NoPlace,
    /// The page above a new page isn't in Confluence, and doesn't go there either.
    AboveIsNew,
    /// A new page isn't allowed there.
    NotHere,
    /// A new file on the disk of this computer.
    FileChanged,
    /// A file on the page that is gone or in the trash. "Try again" adds a new version as a file of
    /// its own.
    FileGone,
    /// The page has another file with this name.
    FileTaken,
    /// More than Confluence takes.
    TooLarge,
    /// Below something that is below it.
    IntoItself,
    /// The API can't do this with a thing of this kind.
    InBrowser,
    /// Something is only deleted for good from there.
    NotInTrash,
    NotADraft,
    /// Another folder in the space has this title.
    FolderTaken,
    /// Another change of this page needs an answer first.
    AnswerFirst,
    /// The entry of a database that it changes.
    EntryGone,
    /// The field of that entry.
    FieldGone,
    /// The database that it is about.
    DatabaseGone,
    /// Atlassian doesn't let apps change entries on this site.
    NotOnThisSite,
    /// The words that a new comment is about. See [`Store::put_below`].
    WordsGone,
    /// The words that a work item is made from. The page doesn't get a link to it.
    PlaceGone,
    /// The comment that this is about.
    CommentGone,
    /// Someone answered the comment that this person deletes.
    HasReplies,
    /// The version of a page that this restores.
    VersionGone,
    /// Someone else published the page after this person looked at it. "Try again" goes over that.
    NewerVersion,
    /// It became the last one, because the others are gone. Confluence keeps that.
    CurrentVersion,
    /// In Confluence's words. Show them, but keep them out of logs.
    Said(String),
}

impl fmt::Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Why::Trashed => "This page is in the trash",
            Why::Gone => "This page is gone, or you can't see it any more",
            Why::NotAllowed => "Confluence doesn't allow you to change this",
            Why::LeftOut => "Confluence keeps leaving something out of this text",
            Why::NoTask => "This action item isn't on the page any more",
            Why::NoLabel => "Nothing has this label any more",
            Why::CantRestrict => {
                "Confluence doesn't let you restrict this. It needs a paid plan, and the right to \
                 edit the page"
            }
            Why::LocksYouOut => "You couldn't edit this page any more after this",
            Why::NotRestricted => {
                "This waited for a restriction that you took back. Try again if everyone who can \
                 see the page may see it"
            }
            Why::Unreadable => "Jirst can't read this change any more",
            Why::SpaceGone => "This space is gone, or you can't see it any more",
            Why::KeyTaken => "Another space has this key already",
            Why::NoSpaces => "Confluence doesn't allow you to make a space",
            Why::RolesStay => {
                "Confluence doesn't let you change who can use this space. It needs a paid plan \
                 with roles, and an administrator of the space"
            }
            Why::LastAdministrator => LAST_ADMINISTRATOR,
            Why::TitleTaken(_) => "There is a page with this title already",
            Why::NoPlace => "The place for this page is gone, or you can't see it any more",
            Why::AboveIsNew => "Publish the page above this one first",
            Why::NotHere => "Confluence doesn't allow you to make a page here",
            Why::FileChanged => crate::edits::FILE_CHANGED,
            Why::FileGone => "This file is gone or in the trash, or you can't see it any more",
            Why::FileTaken => "The page has another file with this name",
            Why::TooLarge => {
                "This file is larger than Confluence takes. That is 100 MB, unless an administrator \
                 of your site changed it"
            }
            Why::IntoItself => "This would go below itself, because someone moved it",
            Why::InBrowser => "This can only be done in Confluence itself",
            Why::NotInTrash => "This isn't in the trash any more",
            Why::NotADraft => "Someone published this page",
            Why::FolderTaken => "There is a folder with this title already",
            Why::AnswerFirst => "Another change of this page needs an answer first",
            Why::EntryGone => "This entry is gone",
            Why::FieldGone => "This field is gone",
            Why::DatabaseGone => {
                "This database is gone or in the trash, or you can't see it any more"
            }
            Why::NotOnThisSite => "On this site, entries can only be changed in the browser",
            Why::WordsGone => "The words that this comment is about aren't on the page any more",
            Why::PlaceGone => {
                "The words that it was made from aren't on the page any more, or are there more \
                 than once"
            }
            Why::CommentGone => "This comment is gone, or you can't see it any more",
            Why::HasReplies => "Someone answered this comment, so it wasn't deleted",
            Why::VersionGone => "Someone deleted this version",
            Why::NewerVersion => {
                "Someone published this page after you looked at it. Trying again puts the old \
                 version over theirs"
            }
            Why::CurrentVersion => CURRENT_VERSION,
            Why::Said(words) if words.is_empty() => "Confluence refused this",
            Why::Said(words) => words,
        })
    }
}

const CURRENT_VERSION: &str = "This is the version that everyone reads now, and that one stays";
const LAST_ADMINISTRATOR: &str = "Nobody could set up this space any more after this";

/// What a page says after something was published. It stays until someone read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Remark {
    /// Confluence changed or left out something. What it left out is still in the draft.
    ChangedByConfluence,
    /// Someone still has changes in the browser that started from an older version. Publishing
    /// those can undo this one.
    OldChangesInBrowser,
    /// What someone typed in a live doc doesn't go any more, because they took it back or because
    /// more people can see it now. Only here until they send it.
    TakenBack,
}

impl Remark {
    pub(super) const ALL: [Remark; 3] = [
        Remark::ChangedByConfluence,
        Remark::OldChangesInBrowser,
        Remark::TakenBack,
    ];

    pub(super) fn name(self) -> &'static str {
        match self {
            Remark::ChangedByConfluence => "changed by confluence",
            Remark::OldChangesInBrowser => "old changes in browser",
            Remark::TakenBack => "taken back",
        }
    }
}

/// A change made in Jirst that Confluence has not confirmed yet.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct WikiEdit {
    pub id: i64,
    pub content: u64,
    /// The kind of change, such as `publish`.
    pub step: String,
    /// What of the content it is about, such as the name of a label. Empty when there is one.
    pub about: String,
    pub data: Value,
    pub state: WikiState,
    pub made: DateTime<Utc>,
    /// Confluence gave an error on it, and it goes out again at this time.
    pub next_try: Option<DateTime<Utc>>,
    pub(crate) last_try: Option<DateTime<Utc>>,
    pub(crate) may_have_arrived: bool,
    pub(crate) tries: u32,
}

/// The names of all steps, for tests of the app.
#[doc(hidden)]
pub fn all_steps() -> impl Iterator<Item = &'static str> {
    STEPS.iter().map(|it| it.0)
}

impl WikiEdit {
    /// One that nobody made, for tests of the app.
    #[doc(hidden)]
    pub fn stand_in(step: &str) -> WikiEdit {
        WikiEdit {
            id: 1,
            content: 1,
            step: step.into(),
            about: String::new(),
            data: Value::Null,
            state: WikiState::Waiting,
            made: DateTime::UNIX_EPOCH,
            next_try: None,
            last_try: None,
            may_have_arrived: false,
            tries: 0,
        }
    }

    /// Confluence gave an error on it, and it waits for its next try.
    pub fn is_failing(&self, now: DateTime<Utc>) -> bool {
        self.state == WikiState::Waiting
            && self.tries > 0
            && self.next_try.is_some_and(|at| at > now)
    }

    /// It is about a comment or file, so it doesn't wait for the other edits of its page.
    pub fn goes_beside(&self) -> bool {
        rows::is_beside(&self.step)
    }

    /// Whether it can still be taken back or replaced.
    pub(super) fn is_here(&self) -> bool {
        !self.may_have_arrived && self.state != WikiState::Sending
    }

    pub(super) fn is_unreadable(&self) -> bool {
        self.state == WikiState::Refused(Why::Unreadable)
    }
}

/// Why an edit can't be made or taken back now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotNow {
    #[error("There is nothing to publish")]
    Nothing,
    /// Of the page, see [`Store::conflict`].
    #[error("Solve the conflict in this page first")]
    SolveFirst,
    #[error("This is on its way to Confluence")]
    OnItsWay,
    /// Of a page that Confluence doesn't have, see [`Store::create`].
    #[error("Choose where this page goes first")]
    NoPlace,
    #[error("Give this page a title first")]
    NoTitle,
    /// Confluence has it already, and only an unpublished page can still move there.
    #[error("This has a place in Confluence already, and can't get another one here")]
    HasPlace,
    /// A blog post isn't in the tree.
    #[error("There is something below this page, so it can't be a blog post")]
    HasBelow,
    #[error("Publish the page above this one first")]
    AboveIsNew,
    #[error("Only a published page has an owner that can change, and not the overview of a space")]
    NoOwner,
    /// See `locks_out` of [`Store::restrict`].
    #[error("You couldn't edit this page any more after this")]
    LocksYouOut,
    #[error("A label can't have {0} in it")]
    InLabel(char),
    #[error("This can't go below itself")]
    IntoItself,
    #[error("This isn't in the tree")]
    NotInTree,
    #[error("Only pages can be archived")]
    OnlyPages,
    /// The trash, a copy and the archive are for what Confluence has.
    #[error("Confluence doesn't have this yet")]
    OnlyHere,
    #[error("Another change of this page needs an answer first")]
    AnswerFirst,
    #[error("Type an address that starts with http:// or https://")]
    NotALink,
    #[error("Give this space a name first")]
    NoName,
    /// Confluence has the new space by now, is making it, or someone took it back.
    #[error("This new space isn't waiting for another try any more. Look in the list of spaces")]
    NotRefused,
    #[error("A key has only letters without accents and digits, and not {0}")]
    InKey(char),
    #[error("Publish this page first")]
    NotPublished,
    #[error("Jirst doesn't have this picture any more. Choose it again")]
    NoPicture,
    #[error("This space is being deleted")]
    BeingDeleted,
    #[error("{LAST_ADMINISTRATOR}")]
    LastAdministrator,
    /// See `own` of [`Store::set_role`].
    #[error("This takes away what you can do in this space")]
    OwnRole,
    #[error("Do this in the browser, because it can show the space to people outside your site")]
    OnlyInBrowser,
    #[error("Write something first")]
    NoText,
    /// Nothing is selected, or only text in a code block.
    #[error("Select some text first. Confluence has no comments on code")]
    NoWords,
    #[error("Confluence doesn't allow you to comment here")]
    NoComments,
    #[error("This comment is gone, or you can't see it any more")]
    CommentGone,
    #[error("Someone else wrote this comment")]
    NotYours,
    #[error("This comment has replies, so only an administrator of the space can delete it")]
    HasReplies,
    #[error("Confluence doesn't have this file, or not yet")]
    NoFile,
    #[error("Give this file a name first")]
    NoFileName,
    #[error("This name is too long. A file can have 255 letters")]
    LongFileName,
    #[error("The page has another file with this name")]
    FileTaken,
    #[error("Jirst doesn't know yet what you may do in this space. Try again in a moment")]
    NotKnown,
    #[error("{CURRENT_VERSION}")]
    CurrentVersion,
}

impl Store {
    /// The answer to an edit that [`asks`](WikiEdit::asks) who may see something. "Cancel" is
    /// [`drop_edit`](Store::drop_edit).
    pub fn answer_audience(&mut self, id: i64, agreed: &Agreed) -> Result<(), StoreError> {
        let change = self.change()?;
        if let Some(mut edit) = rows::edit(&change, id)?
            && edit.state == WikiState::Asks
            && edit.step != PUBLISH
            && let Some(data) = edit.data.as_object_mut()
        {
            data.remove("asks");
            data.insert("agreed".into(), serde_json::json!(agreed));
            rows::set_data(&change, id, &edit.data)?;
            rows::set_state(&change, id, &WikiState::Waiting)?;
        }
        Ok(change.commit()?)
    }

    /// Adds a change to the queue. It takes the place of an earlier one about the same thing when
    /// that is the last one of this content and didn't go out. Gives `None` when they cancel each
    /// other out.
    #[allow(dead_code, reason = "for later steps")]
    pub(crate) fn add_edit(
        &mut self,
        content: u64,
        about: (&str, &str),
        data: Value,
        now: DateTime<Utc>,
    ) -> Result<Option<i64>, StoreError> {
        let change = self.change()?;
        let id = add(&change, content, about, data, now)?;
        change.commit()?;
        Ok(id)
    }

    /// Gives a page or blog post another title, without publishing its draft.
    pub fn rename(
        &mut self,
        content: u64,
        to: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<i64>, StoreError> {
        let from = self.shown_title(content)?.unwrap_or_default();
        let change = self.change()?;
        // One that someone had to look at has its answer now, also when that is the old title.
        let (mut on_site, mut theirs) = (None, None);
        for mut old in rows::edits_of(&change, content)? {
            if old.step != RENAME || !old.is_here() {
                continue;
            }
            if old.state != WikiState::Waiting {
                theirs = old.data["theirs"].as_str().map(String::from);
                let was = || old.data["from"].as_str().map(String::from);
                on_site = theirs.clone().or(on_site).or_else(was);
                rows::remove(&change, old.id)?;
            } else if let Some(title) = on_site.take() {
                // It was made for after the one that never came.
                old.data["from"] = title.into();
                theirs = None;
                rows::set_data(&change, old.id, &old.data)?;
            }
        }
        // Their title can have changed again, so even the same one goes out to look.
        let is_same = from == to && theirs.is_none();
        let from = theirs.unwrap_or(from);
        let data = serde_json::json!({"from": from, "to": to});
        let id = match is_same {
            true => None,
            false => add(&change, content, (RENAME, ""), data, now)?,
        };
        change.commit()?;
        Ok(id)
    }

    /// The text as this person published it, also while Confluence doesn't have that yet.
    pub fn shown(&self, content: u64) -> Result<Option<Text>, StoreError> {
        let mut shown = read_text(&self.db, content)?;
        let mut publishes = layers(&self.db, content)?.into_iter();
        let edits = rows::edits_of(&self.db, content)?;
        for edit in &edits {
            // The page has none of a change that someone still has to look at.
            let is_going = edit.is_going();
            if edit.step == PUBLISH {
                let layer = publishes.find(|it| it.kind == LayerKind::Publish);
                let Some(layer) = layer.filter(|_| is_going) else {
                    continue;
                };
                let is_renamed = layer.on.is_none_or(|on| on.title != layer.text.title);
                let title = shown.map(|it| it.title).filter(|_| !is_renamed);
                shown = Some(Text {
                    title: title.unwrap_or(layer.text.title),
                    ..layer.text
                });
            } else if edit.step == RENAME
                && is_going
                && let (Some(shown), Some(to)) = (&mut shown, edit.data["to"].as_str())
            {
                shown.title = to.into();
            }
        }
        // A publish doesn't have a tick that waits before it.
        if let Some(shown) = &mut shown {
            around::lay_text(&edits, shown);
        }
        Ok(shown)
    }

    /// The title as this person gave it, also of something whose text isn't copied.
    pub fn shown_title(&self, content: u64) -> Result<Option<String>, StoreError> {
        if let Some(text) = self.shown(content)? {
            return Ok(Some(text.title));
        }
        let edits = rows::edits_of(&self.db, content)?.into_iter().rev();
        let mut going = edits.filter(|it| it.step == RENAME && it.is_going());
        let to = going.find_map(|it| it.data["to"].as_str().map(String::from));
        Ok(match to {
            Some(title) => Some(title),
            None => self.content(content)?.map(|it| it.title),
        })
    }

    /// "Try again". For a title in conflict that means that mine goes over theirs.
    pub fn retry(&mut self, id: i64) -> Result<(), StoreError> {
        let change = self.change()?;
        if let Some(mut edit) = rows::edit(&change, id)? {
            if edit.may_have_arrived {
                // It looks first whether it arrived.
                change.execute("UPDATE edit SET next_try = NULL WHERE id = ?1", [id])?;
            } else {
                rows::set_state(&change, id, &WikiState::Waiting)?;
            }
            if edit.step == CHANGE_ENTRIES && take_theirs(&mut edit.data) {
                rows::set_data(&change, id, &edit.data)?;
            }
            if edit.state == WikiState::Refused(Why::NewerVersion)
                && let Some(data) = edit.data.as_object_mut()
            {
                data.remove("seen");
                rows::set_data(&change, id, &edit.data)?;
            }
            if edit.state == WikiState::Refused(Why::FileGone)
                && let Some(data) = edit.data.as_object_mut()
                && data.remove("version_of").is_some()
            {
                rows::set_data(&change, id, &edit.data)?;
            }
            if edit.state == WikiState::Refused(Why::NotRestricted) {
                comments::retry_pictures(&change, &edit)?;
            }
            if let Some(theirs) = edit.data.as_object_mut().and_then(|it| it.remove("theirs")) {
                edit.data["from"] = theirs;
                rows::set_data(&change, id, &edit.data)?;
            }
        }
        Ok(change.commit()?)
    }

    /// Takes an edit back. The text of a publish goes into the draft, and so does one that waits
    /// for a restriction that is taken back. A page that isn't made yet is only a draft again. A
    /// picture whose file doesn't go becomes the name of that file. A later publish still goes out,
    /// see [`Store::back_to_draft`]. What an edit of a batch took the place of comes back.
    pub fn drop_edit(&mut self, id: i64) -> Result<Result<(), NotNow>, StoreError> {
        let change = self.change()?;
        let Some(edit) = rows::edit(&change, id)? else {
            return Ok(Ok(()));
        };
        let done = step_back(&change, &edit)?;
        if done.is_ok() {
            change.commit()?;
        }
        Ok(done)
    }

    /// Takes a publish back with the later ones of the page: these have its text too, so they would
    /// still publish it.
    pub fn back_to_draft(&mut self, id: i64) -> Result<Result<(), NotNow>, StoreError> {
        let change = self.change()?;
        let Some(edit) = rows::edit(&change, id)? else {
            return Ok(Ok(()));
        };
        let all = rows::edits_of(&change, edit.content)?.into_iter().rev();
        for edit in all.filter(|it| it.step == PUBLISH && it.id >= id) {
            if let Err(why) = drop(&change, &edit)? {
                return Ok(Err(why));
            }
        }
        change.commit()?;
        Ok(Ok(()))
    }
}

fn add(
    change: &Transaction,
    content: u64,
    about: (&str, &str),
    mut data: Value,
    now: DateTime<Utc>,
) -> Result<Option<i64>, StoreError> {
    let last = rows::edits_of(change, content)?.pop();
    let last = last.filter(|it| (&*it.step, &*it.about) == about && it.is_here());
    let mut is_left = true;
    if let Some(last) = last {
        rows::remove(change, last.id)?;
        is_left = step(about.0).is_none_or(|it| it.replace(&last.data, &mut data));
        is_left |= remember(change, &[last], &mut data, now, !is_left)?;
    }
    is_left
        .then(|| rows::insert(change, content, about, &data, now))
        .transpose()
}

/// What an edit of a batch took the place of. Someone made that by itself, so it comes back when
/// the batch stops.
#[derive(Serialize, Deserialize)]
struct Was {
    data: Value,
    made: i64,
    state: String,
    why: Option<Why>,
}

const WAS: &str = "was";
/// In the data of an edit that only cancels an earlier one, so Confluence has it that way already.
/// Nothing goes out for it. It is there for its [`WAS`].
const SAME: &str = "same";

/// Keeps these in the data of the edit of a batch that takes their place, as the one change that
/// they are together. With `is_same` nothing has to go out any more, and then it gives whether the
/// edit has to be there for "Stop".
fn remember(
    change: &Transaction,
    old: &[WikiEdit],
    data: &mut Value,
    now: DateTime<Utc>,
    is_same: bool,
) -> Result<bool, StoreError> {
    let Some((last, before)) = old.split_last() else {
        return Ok(false);
    };
    let Some(what) = kind_of_batch(change, now)? else {
        return Ok(false);
    };
    // Someone who takes a change back that waits has that at once.
    let stays = is_same && what != "undo";
    if time(last.made) == time(now) {
        // Twice in one batch.
        let Some(was) = last.data.get(WAS) else {
            return Ok(false);
        };
        data[WAS] = was.clone();
        if stays {
            data[SAME] = true.into();
        }
        return Ok(stays);
    }
    let mut was = last.data.clone();
    for it in before.iter().rev() {
        step(&it.step).map(|step| step.replace(&it.data, &mut was));
    }
    let why = match &last.state {
        WikiState::Refused(why) => Some(why.clone()),
        _ => None,
    };
    let was = Was {
        data: was,
        made: time(last.made),
        state: last.state.name().into(),
        why,
    };
    data[WAS] = serde_json::to_value(was).map_err(|_| StoreError::Damaged)?;
    if stays {
        data[SAME] = true.into();
    }
    Ok(stays)
}

impl WikiEdit {
    /// See [`SAME`].
    fn is_same(&self) -> bool {
        self.data.get(SAME).is_some_and(|it| *it == true)
    }

    /// When it was made, and what it took the place of, and what that did.
    pub(super) fn moments(&self) -> Vec<i64> {
        let mut all = vec![time(self.made)];
        let mut was = self.data.get(WAS);
        while let Some(it) = was {
            all.extend(it["made"].as_i64());
            was = it["data"].get(WAS);
        }
        all
    }
}

/// Takes this one back. What it took the place of in a batch is there again, as it was.
fn step_back(change: &Transaction, edit: &WikiEdit) -> Result<Result<(), NotNow>, StoreError> {
    let Some(was) = edit.data.get(WAS) else {
        return drop(change, edit);
    };
    if !edit.is_here() {
        return Ok(Err(NotNow::OnItsWay));
    }
    let was = Was::deserialize(was).map_err(|_| StoreError::Damaged)?;
    let state = WikiState::read(&was.state, was.why).ok_or(StoreError::Damaged)?;
    if let Err(why) = hold_behind(change, edit, &was.data["to"])? {
        return Ok(Err(why));
    }
    rows::set_data(change, edit.id, &was.data)?;
    rows::set_made(change, edit.id, from_time(was.made)?)?;
    rows::set_state(change, edit.id, &state)?;
    Ok(Ok(()))
}

/// Words behind it were meant for those who would see it then. `back` is what it goes back to.
fn hold_behind(
    change: &Transaction,
    edit: &WikiEdit,
    back: &Value,
) -> Result<Result<(), NotNow>, StoreError> {
    if !around::loosens(edit, back) && !move_content::hides(change, edit, back)? {
        return Ok(Ok(()));
    }
    let mut behind = rows::all_of(change, edit.content)?;
    behind.retain(|it| it.id > edit.id);
    around::hold_words(change, behind)
}

fn drop(change: &Transaction, edit: &WikiEdit) -> Result<Result<(), NotNow>, StoreError> {
    if !edit.is_here() {
        return Ok(Err(NotNow::OnItsWay));
    }
    if rows::is_beside(&edit.step) {
        return comments::take_back(change, edit);
    }
    let all = rows::edits_of(change, edit.content)?;
    let create = all.iter().find(|it| it.step == CREATE);
    let is_text = [CREATE, PUBLISH].contains(&&*edit.step);
    let publishes = all.iter().filter(|it| it.step == PUBLISH);
    // The text of the first one goes along with it.
    let first = publishes.clone().next().map(|it| it.id);
    let goes_along = edit.step == CREATE || first == Some(edit.id);
    if goes_along && create.is_some_and(|it| !it.is_here()) {
        return Ok(Err(NotNow::OnItsWay));
    }
    let is_gone = |it: &&WikiEdit| it.id == edit.id || edit.step == CREATE;
    // The last one first, so that each text goes into the one above it.
    for publish in publishes.clone().filter(is_gone).rev() {
        if let Err(why) = cancel(change, publish)? {
            return Ok(Err(why));
        }
        rows::remove(change, publish.id)?;
        if publish.is_live() {
            rows::put_remark(change, edit.content, Remark::TakenBack)?;
        }
    }
    if let Some(create) = create
        && is_text
        && publishes.clone().all(|it| is_gone(&it))
    {
        rows::remove(change, create.id)?;
    }
    spaces::drop_new(change, edit)?;
    if edit.step == FILE {
        files::take_back(change, edit)?;
    }
    if let Err(why) = hold_behind(change, edit, &edit.data["from"])? {
        return Ok(Err(why));
    }
    trash::take_back(change, edit)?;
    if edit.step == MAKE {
        // Nothing else about it can go either.
        for it in all.iter().filter(|it| it.id != edit.id) {
            rows::remove(change, it.id)?;
        }
        drop_new(change, edit.content)?;
    }
    rows::remove(change, edit.id)?;
    if is_text {
        send_pictures(change, edit.content, edit.made)?;
    }
    Ok(Ok(()))
}
