//! The theme of a space, and how secret its new pages are. The copy has neither, so a screen asks
//! with [`calls::spaces::theme`](crate::wiki::calls::spaces::theme) and
//! [`calls::classification::default_of`](crate::wiki::calls::classification::default_of).

use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use ureq::http::Method;

use super::{
    Arrived, NEW_LEVEL, Next, NotNow, Step, THEME, Undo, Why, WikiEdit, around::Set, refuse,
};
use crate::{
    store::StoreError,
    wiki::{
        Asked, Store,
        calls::{
            classification::{default_of, default_path},
            spaces::{theme, theme_path},
        },
        sync::{Halt, WikiSyncer},
    },
};

impl Store {
    /// Gives a space a theme by its key. `None` is Confluence's own look. `from` is what it had.
    pub fn set_theme(
        &mut self,
        space: u64,
        from: Option<&str>,
        to: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<Result<Undo, NotNow>, StoreError> {
        self.set(&[Set::new(space, THEME, json!(from), json!(to))], now)
    }

    /// The theme that waits to be sent. The outer one is `None` when none waits.
    pub fn theme(&self, space: u64) -> Result<Option<Option<String>>, StoreError> {
        let waiting = self.waiting(space, (THEME, ""))?;
        Ok(waiting.map(|it| it.as_str().map(String::from)))
    }

    /// The level by its id that new pages of a space get. `None` for none.
    pub fn set_default_classification(
        &mut self,
        space: u64,
        from: Option<&str>,
        to: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<Result<Undo, NotNow>, StoreError> {
        self.set(&[Set::new(space, NEW_LEVEL, json!(from), json!(to))], now)
    }

    /// The level that waits to be sent, in the same way as [`Store::theme`].
    pub fn default_classification(&self, space: u64) -> Result<Option<Option<String>>, StoreError> {
        let waiting = self.waiting(space, (NEW_LEVEL, ""))?;
        Ok(waiting.map(|it| it.as_str().map(String::from)))
    }
}

pub(super) struct Look;

impl Look {
    fn is_so(to: &mut WikiSyncer, edit: &WikiEdit, key: &str) -> Result<bool, Halt> {
        let there = to.ask(|client| theme(client, key))?;
        Ok(json!(there) == *edit.to())
    }
}

impl Step for Look {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let Some(key) = to.key_of(edit.content)? else {
            return Ok(refuse(Why::SpaceGone));
        };
        let path = theme_path(&key);
        match edit.to() {
            // Without one, there is nothing to take away.
            Value::Null if Look::is_so(to, edit, &key)? => {
                match to.space_is_there(edit.content)? {
                    true => Ok(Next::Done),
                    false => Ok(refuse(Why::SpaceGone)),
                }
            }
            Value::Null => {
                to.change_space(edit, Method::DELETE, &path, &Value::Null, Why::NotAllowed)
            }
            key => {
                let body = json!({"themeKey": key});
                to.change_space(edit, Method::PUT, &path, &body, Why::NotAllowed)
            }
        }
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        match to.key_of(edit.content)? {
            Some(key) => Ok(Arrived::when(Look::is_so(to, edit, &key)?)),
            None => Ok(Arrived::No),
        }
    }

    fn after(&self, _: &mut WikiSyncer, _: &WikiEdit) -> Result<Next, Halt> {
        Ok(Next::Done)
    }
}

pub(super) struct NewLevel;

impl Step for NewLevel {
    fn send(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Next, Halt> {
        let path = default_path(edit.content);
        match edit.to() {
            // Without one, there is nothing to take away.
            Value::Null if self.arrived(to, edit)? == Arrived::Yes => Ok(Next::Done),
            Value::Null => {
                to.change_space(edit, Method::DELETE, &path, &Value::Null, Why::NotAllowed)
            }
            level => {
                let body = json!({"id": level});
                to.change_space(edit, Method::PUT, &path, &body, Why::NotAllowed)
            }
        }
    }

    fn arrived(&self, to: &mut WikiSyncer, edit: &WikiEdit) -> Result<Arrived, Halt> {
        let level = match to.ask(|client| default_of(client, edit.content)) {
            Ok(level) => Some(level.id),
            // It has none, or the space is gone.
            Err(Halt::Asked(Asked::Gone)) if to.space_is_there(edit.content)? => None,
            Err(Halt::Asked(Asked::Gone)) => return Ok(Arrived::No),
            Err(halt) => return Err(halt),
        };
        Ok(Arrived::when(json!(level) == *edit.to()))
    }

    fn after(&self, _: &mut WikiSyncer, _: &WikiEdit) -> Result<Next, Halt> {
        Ok(Next::Done)
    }
}
