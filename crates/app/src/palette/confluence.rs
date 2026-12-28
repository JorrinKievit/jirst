//! What the palette finds in Confluence.

use std::{cell::OnceCell, rc::Rc};

use gpui_kit::{App, Context, Entity, SharedString, assets::IconName};
use jirst_core::{
    adf,
    search::around,
    store::StoreError,
    wiki::find::{Known, Of, Quick, quick},
};

use super::{IN_TEXT, Kind, Line, Look, Page, Palette, Piece, Row, plain};
use crate::{
    screens::Screen,
    wiki::{copy::WikiCopy, finder::Finder, results::look, screens::WikiScreen},
};

/// What was found in Confluence for the text in the field.
pub(super) struct Wiki {
    pub finder: Entity<Finder>,
    /// The page on the main screen.
    pub open: Option<u64>,
    pub found: Quick,
}

impl Kind {
    pub(super) fn is_of_confluence(self) -> bool {
        matches!(
            self,
            Kind::Content | Kind::WikiSpaces | Kind::People | Kind::Files
        )
    }
}

impl Row {
    /// Whether it opens something that can be in a tab.
    pub(super) fn opens(&self) -> bool {
        matches!(
            self,
            Row::Item(_)
                | Row::Board(_)
                | Row::Go(_)
                | Row::Filter(_)
                | Row::Link(_)
                | Row::Found(..)
                | Row::Search(_)
        )
    }

    /// Whether it can open at the side.
    pub(super) fn opens_beside(&self) -> bool {
        matches!(self, Row::Found(..) | Row::Link(_))
    }
}

impl Palette {
    /// Looks once for all kinds, at most `max` of each. It takes a few milliseconds, so the answer is
    /// always about the letters in the field.
    pub(super) fn look_in_confluence(&mut self, text: &str, max: usize, cx: &App) {
        let Some(wiki) = &mut self.wiki else { return };
        let looks = match self.page {
            Page::Everything => true,
            Page::Only(kind) => kind.is_of_confluence(),
            _ => false,
        };
        let finder = wiki.finder.read(cx);
        let known = finder.known().filter(|_| looks);
        let found = known.map(|known| {
            let found = finder.copy.read(|store| quick(store, known, text, max));
            // A copy that can't be read says so elsewhere.
            found.ok().flatten().unwrap_or_default()
        });
        wiki.found = found.unwrap_or_default();
        if text.is_empty() {
            // Going to where someone is already is no use.
            wiki.found.content.retain(|it| Some(it.0) != wiki.open);
        }
    }

    pub(super) fn in_confluence(&self, kind: Kind, text: &str, cx: &App) -> Vec<Line> {
        let Some(wiki) = &self.wiki else {
            return Vec::new();
        };
        let finder = wiki.finder.read(cx);
        let Some(known) = finder.known() else {
            return Vec::new();
        };
        match kind {
            Kind::Content => {
                let content = wiki.found.content.iter();
                let lines = content.filter_map(|(id, fit)| {
                    let piece = fit.is_none().then(|| in_text(&finder.copy, *id, text));
                    content_line(known, *id, fit.unwrap_or(IN_TEXT), piece)
                });
                lines.collect()
            }
            Kind::WikiSpaces => {
                let spaces = wiki.found.spaces.iter();
                let lines = spaces.filter_map(|(id, fit)| {
                    let space = known.space(*id)?;
                    let of = Of::Space {
                        key: space.key.clone(),
                    };
                    let address = format!("{}/wiki/spaces/{}", finder.site, space.key);
                    let row = Row::Found(of, Some(address));
                    let mut line = plain(row, &space.name, Some(IconName::LayoutGrid), *fit);
                    line.about(space.key.clone());
                    Some(line)
                });
                lines.collect()
            }
            Kind::People => {
                let people = wiki.found.people.iter();
                let lines = people.filter_map(|(id, fit)| {
                    let name = known.person(id)?;
                    let row = Row::Go(Screen::Wiki(WikiScreen::Person { id: id.clone() }));
                    Some(plain(row, name, Some(IconName::User), *fit))
                });
                lines.collect()
            }
            Kind::Files => {
                let files = wiki.found.files.iter();
                let lines = files.filter_map(|(at, fit)| {
                    let file = known.files.get(*at)?;
                    let of = Of::File {
                        id: file.id.clone(),
                        page: Some(file.page),
                    };
                    let icon = Some(look(&of).0);
                    let mut line = plain(Row::Found(of, None), &file.name, icon, *fit);
                    line.about(known.get(file.page)?.title.clone());
                    Some(line)
                });
                lines.collect()
            }
            _ => Vec::new(),
        }
    }

    /// The way to the page "Search". It is only chosen by itself when there is nothing else.
    pub(super) fn search_line(&self, text: &str) -> Option<Line> {
        self.wiki.as_ref().filter(|_| !text.is_empty())?;
        let label = format!("Search Confluence for “{text}”");
        let icon = Some(IconName::Search);
        Some(plain(Row::Search(text.into()), label, icon, i64::MAX))
    }

    /// What someone has to know about what was found in Confluence.
    pub(super) fn about_confluence(&self, cx: &App) -> Option<SharedString> {
        let finder = self.wiki.as_ref()?.finder.read(cx);
        let looks = match self.page {
            Page::Everything => !self.query.trim().is_empty(),
            Page::Only(kind) => kind.is_of_confluence(),
            _ => false,
        };
        if !looks {
            return None;
        }
        match finder.known() {
            None if finder.is_reading() => Some("Reading Confluence".into()),
            Some(known) if !known.is_whole => {
                Some("Still copying Confluence. Some pages may be missing.".into())
            }
            _ => None,
        }
    }

    pub(super) fn follow_finder(finder: &Entity<Finder>, cx: &mut Context<Self>) {
        finder.update(cx, |finder, cx| finder.start(cx));
        cx.observe(finder, |this: &mut Palette, _, cx| this.refresh(cx))
            .detach();
    }
}

fn content_line(known: &Known, id: u64, fit: i64, piece: Option<Rc<Piece>>) -> Option<Line> {
    let it = known.get(id)?;
    let of = Of::Content {
        id,
        kind: it.kind,
        live: it.live,
    };
    let (icon, kind) = look(&of);
    let mut line = plain(Row::Found(of, None), it.title.clone(), Some(icon), fit);
    line.label = format!("{}, {kind}", it.title).into();
    if let Some(space) = known.space(it.space) {
        line.about(space.name.clone());
    }
    if let Look::Plain { piece: here, .. } = &mut line.look {
        *here = piece;
    }
    Some(line)
}

/// The words around what someone typed, read when the row is drawn.
fn in_text(copy: &WikiCopy, id: u64, typed: &str) -> Rc<Piece> {
    let (copy, typed) = (copy.clone(), typed.to_string());
    let read = move || {
        let text = copy.read(|store| -> Result<_, StoreError> { store.text(id) });
        around(&typed, &adf::plain(&text.ok()???.doc))
    };
    Rc::new(Piece {
        read: Box::new(read),
        text: OnceCell::new(),
    })
}
