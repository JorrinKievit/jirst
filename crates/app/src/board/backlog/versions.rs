//! What only versions have in the panel next to the backlog.

use gpui_kit::{AnyElement, Context};
use jirst_core::{
    backlog::SidePanel,
    query::{Choice, FieldFilter, Test},
};

use super::{
    BoardArea, BoardEvent,
    groups::{GroupEvent, field_of},
};
use crate::{
    board::{Connection, flip},
    releases::{OFFLINE, has_releases},
};

const FIELD: SidePanel = SidePanel::Versions;

impl BoardArea {
    /// The versions that someone filters on. `None` in it is "No version".
    fn chosen_versions(&self) -> &[Option<Choice>] {
        let more = self.open.iter().flat_map(|open| &open.view.filters.more);
        let filter = more.into_iter().find(|it| it.field == field_of(FIELD));
        match filter.map(|it| &it.test) {
            Some(Test::Any(choices)) => choices,
            _ => &[],
        }
    }

    pub(super) fn is_chosen_version(&self, id: Option<&str>) -> bool {
        let mut chosen = self.chosen_versions().iter();
        chosen.any(|choice| match (choice, id) {
            (Some(choice), Some(id)) => choice.ids.iter().any(|it| it == id),
            (None, None) => true,
            _ => false,
        })
    }

    /// A version as the filter in the bar has it: versions with the same name are one there.
    fn version_choice(&self, id: &str) -> Option<Choice> {
        let (page, open) = self.page().zip(self.open.as_ref())?;
        let (index, names) = (self.index.as_ref()?, self.names.as_ref()?);
        let settings = open.settings.as_ref()?;
        let all = page.options_for(field_of(FIELD), None, settings, index, names);
        let mut all = all.into_iter().filter_map(|it| it.choice);
        let known = all.find(|it| it.ids.iter().any(|it| it == id));
        // One without work isn't in that list.
        known.or_else(|| {
            let mut groups = page.versions.iter();
            let group = groups.find(|it| it.id.as_deref() == Some(id))?;
            Some(Choice {
                name: group.name.clone(),
                ids: vec![id.into()],
            })
        })
    }

    pub(super) fn choose_version(
        &mut self,
        id: Option<String>,
        more: bool,
        cx: &mut Context<Self>,
    ) {
        let choice = match &id {
            Some(id) => match self.version_choice(id) {
                Some(choice) => Some(choice),
                // Gone a moment ago.
                None => return,
            },
            None => None,
        };
        let is_on = self.is_chosen_version(id.as_deref());
        let mut chosen = self.chosen_versions().to_vec();
        match more {
            // The one in the filter can have been written down with other ids.
            true if is_on => chosen.retain(|it| match (it, &id) {
                (Some(it), Some(id)) => !it.ids.contains(id),
                (it, id) => it.is_some() != id.is_some(),
            }),
            true => flip(&mut chosen, choice),
            false if is_on && chosen.len() == 1 => chosen.clear(),
            false => chosen = vec![choice],
        }
        let filter = FieldFilter {
            field: field_of(FIELD).into(),
            test: Test::Any(chosen),
        };
        self.filter(filter, cx);
    }

    /// Whether a space has the screen with its versions.
    pub(super) fn has_release_page(&self, space: &str) -> bool {
        let store = self.copy.store.borrow();
        let features = store.as_ref().and_then(|it| it.features(space).ok());
        features.is_some_and(|it| has_releases(&it))
    }

    /// "Create version" at the bottom of the panel, for people who may.
    pub(super) fn new_version(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let page = self.page()?;
        let names = self.names.as_ref()?;
        let spaces = page.spaces.iter().filter(|it| self.may_in(it).versions);
        let spaces = spaces.filter_map(|id| names.space(id)).collect();
        let off = (self.connection != Connection::Fine).then_some(OFFLINE);
        self.create_button(
            "Create version",
            spaces,
            off,
            |_, space, _, cx| cx.emit(BoardEvent::Group(GroupEvent::CreateVersion(space))),
            cx,
        )
    }
}
