//! Work items of Jira in a page: lists and charts, drawn as a gadget of a dashboard is.

use std::{path::PathBuf, rc::Rc, sync::Arc};

use chrono::{Utc, Weekday};
use gpui_kit::{
    AnyElement, App, Context, Entity, Role, SharedString, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{ActiveTheme, Icon, h_flex, v_flex},
    div,
    prelude::*,
};
use jirst_core::{
    adf::{Block, Inline},
    dashboards::{
        Content, Gadget, GadgetColour, GadgetKind, Here, Kind, Setup, SetupFrom, SetupState, Shared,
    },
    facts::Index,
    jql::Names,
    reports::Days,
    site::SiteUrl,
    store::{DbKey, Store, StoreError},
    wiki::macros::{Work, WorkAsked},
};

use super::{MacroView, Ready, chart};
use crate::{
    dashboards::{Known, gadget::GadgetFrame},
    shell::{Reader, Shell},
    theme::ActiveRoles,
    ui,
};

/// What another thread needs to read the copy of Jira.
#[derive(Clone)]
pub struct Copy {
    pub(super) path: PathBuf,
    key: DbKey,
    me: String,
    reader: Reader,
}

/// The copy with all facts of the work items.
pub struct Away {
    pub copy: Copy,
    pub index: Index,
}

/// What Jirst found, with the names for it.
pub type Found = (Work, Arc<Known>);

impl Copy {
    pub fn new(shell: &Shell) -> Copy {
        let session = shell.session();
        Copy {
            path: session.db_path.clone(),
            key: session.db_key.clone(),
            me: session.account.account_id.clone(),
            reader: shell.copy.reader(),
        }
    }

    /// Only the copy, without its index. `None` when there is none, or it is closed.
    pub fn read<T>(
        &self,
        act: impl FnOnce(&Store) -> Result<T, StoreError>,
    ) -> Result<Option<T>, StoreError> {
        let read = || {
            let is_there = self.path.exists();
            is_there
                .then(|| act(&Store::open(&self.path, &self.key)?))
                .transpose()
        };
        self.reader.read(read).unwrap_or(Ok(None))
    }
}

impl Away {
    /// One answer for each. `None` is for Confluence.
    pub fn answer(
        self,
        asked: &[&WorkAsked],
        site: &SiteUrl,
    ) -> Result<Vec<Option<Found>>, StoreError> {
        self.read(|here, known| {
            let one = |it: &&WorkAsked| {
                let work = it.answer(here, site)?;
                Ok(work.map(|it| (it, known.clone())))
            };
            asked.iter().map(one).collect()
        })
    }

    pub fn read<T>(
        self,
        act: impl FnOnce(Here, &Arc<Known>) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let Away { copy, index } = self;
        let read = || {
            let store = Store::open(&copy.path, &copy.key)?;
            let names = Names::load(&store, &copy.me)?;
            let known = Arc::new(Known { index, names });
            let days = Days {
                zone: known.names.zone(),
                // As in a gadget.
                off: vec![Weekday::Sat, Weekday::Sun],
            };
            let (refused, shared) = (Default::default(), Shared::default());
            let here = Here {
                store: &store,
                index: &known.index,
                names: &known.names,
                days: &days,
                now: Utc::now(),
                refused: &refused,
                shared: &shared,
            };
            act(here, &known)
        };
        // Closed: nobody looks at it any more.
        copy.reader.read(read).unwrap_or(Err(StoreError::Damaged))
    }
}

/// A list or a chart, ready to draw.
pub struct Drawn {
    kind: &'static GadgetKind,
    setup: Setup,
    content: Rc<Content>,
    known: Arc<Known>,
}

impl Drawn {
    pub fn of((work, known): Found) -> Ready {
        match work {
            Work::Text(blocks) => Ready::Text(blocks.into(), None),
            Work::Gadget {
                kind,
                setup,
                content,
            } => Ready::Work(Box::new(Drawn {
                kind,
                setup: *setup,
                content: Rc::from(content),
                known,
            })),
        }
    }

    fn gadget(&self) -> Gadget {
        Gadget {
            id: 0,
            kind: Kind::Known(self.kind),
            title: None,
            colour: GadgetColour::White,
            row: 0,
            column: 0,
            setup: SetupState::Ready {
                setup: self.setup.clone(),
                from: SetupFrom::Jira,
            },
        }
    }
}

/// The gadget in one place of the text, and what it shows now.
pub struct WorkPart {
    frame: Entity<GadgetFrame>,
    of: Rc<Ready>,
}

impl MacroView {
    pub(super) fn draw_work(
        &mut self,
        ready: &Rc<Ready>,
        drawn: &Drawn,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_new = |it: &WorkPart| !Rc::ptr_eq(&it.of, ready);
        if self.work.as_ref().is_none_or(is_new) {
            let old = self.work.take().map(|it| it.frame);
            // Another chart starts again.
            let same = |it: &Entity<GadgetFrame>| matches!(&it.read(cx).gadget.kind, Kind::Known(kind) if kind.id == drawn.kind.id);
            let frame = old.filter(same).unwrap_or_else(|| {
                let shell: WeakEntity<Shell> = self.works.read(cx).shell.clone();
                let gadget = drawn.gadget();
                cx.new(|cx| GadgetFrame::in_text(shell, gadget, window, cx))
            });
            frame.update(cx, |frame, cx| {
                frame.set_gadget(drawn.gadget(), cx);
                frame.show(drawn.content.clone(), drawn.known.clone(), cx);
            });
            self.work = Some(WorkPart {
                frame,
                of: ready.clone(),
            });
        }
        let Some(part) = &self.work else {
            return div().into_any_element();
        };
        let frame = part.frame.clone();
        if drawn.kind.id == "filter-results-gadget" {
            return v_flex()
                .id("work-list")
                .test_support()
                .w_full()
                .child(frame)
                .into_any_element();
        }
        // The other ones say by themselves what they count.
        let field = drawn.setup.field.as_deref();
        let field = field.filter(|_| drawn.kind.id == "pie-chart-gadget");
        let title = SharedString::from(match field {
            Some(field) => format!("Work items by {}", drawn.known.names.field_name(field)),
            None => drawn.kind.name.into(),
        });
        let (as_table, has_chart) = {
            let frame = frame.read(cx);
            (frame.as_table, frame.has_chart())
        };
        let flipped = frame.clone();
        let flip = has_chart.then(|| {
            chart::flip_button(as_table, &title).on_click(cx.listener(move |_, _, _, cx| {
                flipped.update(cx, |frame, cx| {
                    frame.as_table = !frame.as_table;
                    frame.draw_again(cx);
                });
                cx.notify();
            }))
        });
        chart::tile(
            title.clone(),
            Some(title),
            None,
            flip,
            frame.into_any_element(),
            self.chart.seen.clone(),
            cx,
        )
    }

    /// A list of today that isn't in the copy, which Confluence only gives in the browser.
    pub(super) fn draw_card(
        &self,
        url: Option<&SharedString>,
        needs_jira: bool,
        cx: &App,
    ) -> AnyElement {
        let link = url.map(|url| {
            let line = vec![Inline::Link {
                url: url.to_string(),
            }];
            self.text("card", [Block::paragraph(line)].into())
        });
        let note = needs_jira.then(|| {
            let why = "Jirst can't answer this search from its copy of Jira.";
            self.note("needs-jira", why, cx)
        });
        let browser = link.is_none().then(|| self.in_browser("Work items"));
        v_flex()
            .items_start()
            .gap_1()
            .children(link)
            .children(note)
            .children(browser)
            .into_any_element()
    }

    /// Its name, because nothing can say more about it.
    pub(super) fn draw_gadget(&self, called: &SharedString, cx: &App) -> AnyElement {
        let roles = cx.roles();
        let says = "Confluence doesn't show gadgets any more.";
        h_flex()
            .id("old-gadget")
            .role(Role::Group)
            .aria_label(format!("{called}. {says}"))
            .test_support()
            .flex_wrap()
            .gap_x_3()
            .px_3()
            .py_2()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(roles.line)
            .text_xs()
            .text_color(roles.text_muted)
            .child(
                h_flex()
                    .min_w_0()
                    .gap_1()
                    .child(Icon::new(IconName::Puzzle).size_3().flex_shrink_0())
                    .child(ui::name("macro-name", called.clone())),
            )
            .child(div().min_w_0().child(says))
            .child(div().flex_1())
            .child(self.in_browser(called))
            .into_any_element()
    }
}
