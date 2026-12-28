//! What every report has around it: its name, choices, chart, table, and the ways to take it
//! somewhere else.

use std::{
    cell::Cell as StdCell,
    collections::HashSet,
    env,
    marker::PhantomData,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use chrono::{DateTime, NaiveDate, Utc, Weekday};
use chrono_tz::Tz;
use gpui_kit::{
    AnyElement, AnyView, App, ClipboardItem, Context, Div, Entity, FontWeight, IntoElement,
    ListAlignment, ListState, Pixels, Render, Role, ScrollHandle, SharedString, Size, Subscription,
    Task, WeakEntity, Window,
    assets::IconName,
    base::TestSupportExt,
    component::{
        ActiveTheme, Disableable, ElementExt, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogEntrance,
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
        h_flex,
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        scroll::ScrollableElement,
        tooltip::Tooltip,
        v_flex,
    },
    div, list,
    prelude::*,
    px, rems,
};
use jirst_core::{
    query::{AnsweredBy, Plain, for_clipboard, write_table},
    reports::{Missing, Source::Space as OneSpace},
};
use serde::{Serialize, de::DeserializeOwned};

use super::{
    Opens, Report, Subject, go,
    known::{Known, Scope, Source, Trouble, days_off, set_days_off},
    list::opened,
};
use crate::{
    all_work::Search,
    board::{
        BoardArea,
        card::{shown_key, summary, work_type},
    },
    charts::{
        self, BarChart, BubbleChart, ChartState, Dot, DotChart, Marked, PieChart, TimeChart, Unit,
    },
    message::Notification,
    releases::{progress as progress_bar, work_items},
    screens::Screen,
    shell::{LocalCopy, Shell, ago, thousands},
    theme::{ActiveRoles, raised_shadow},
    ui::{
        self, Hint, Lozenge, Note, Priority, StatusCategory, WorkType, follows_focus, notes_below,
    },
    window_tabs::opens::*,
};

/// The setting with the choices of a report: this, the board and the report.
const OPTIONS: &str = "app.report.";
/// After this, an empty page says what it waits for.
const SLOW: Duration = Duration::from_millis(300);
const MINUTE: Duration = Duration::from_secs(60);
/// In the menu with working days.
const DAYS: [(Weekday, &str); 7] = [
    (Weekday::Mon, "Monday"),
    (Weekday::Tue, "Tuesday"),
    (Weekday::Wed, "Wednesday"),
    (Weekday::Thu, "Thursday"),
    (Weekday::Fri, "Friday"),
    (Weekday::Sat, "Saturday"),
    (Weekday::Sun, "Sunday"),
];

pub enum Chart {
    Time(TimeChart),
    Bars(BarChart),
    Pie(PieChart),
    /// The items of its dots are work items.
    Dots(DotChart),
    Bubbles(BubbleChart),
    /// Only a table.
    Nothing,
}

impl Chart {
    /// Without anything to open, a click does nothing and the pointer doesn't promise it. Dots say
    /// themselves what they are, because several can be one.
    pub fn on_open(
        self,
        open: Option<impl Fn(Marked, &mut Window, &mut App) + 'static>,
        open_dot: impl Fn(&Dot, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        match (self, open) {
            (Chart::Time(chart), Some(open)) => chart.on_open(open).into_any_element(),
            (Chart::Bars(chart), Some(open)) => chart.on_open(open).into_any_element(),
            (Chart::Pie(chart), Some(open)) => chart.on_open(open).into_any_element(),
            (Chart::Bubbles(chart), Some(open)) => chart.on_open(open).into_any_element(),
            (Chart::Time(chart), None) => chart.into_any_element(),
            (Chart::Bars(chart), None) => chart.into_any_element(),
            (Chart::Pie(chart), None) => chart.into_any_element(),
            (Chart::Bubbles(chart), None) => chart.into_any_element(),
            (Chart::Dots(chart), _) => chart.on_open(open_dot).into_any_element(),
            (Chart::Nothing, _) => div().into_any_element(),
        }
    }

    /// The same chart, this high. A pie has its own height.
    pub fn height(self, height: Pixels) -> Chart {
        match self {
            Chart::Time(chart) => Chart::Time(chart.height(height)),
            Chart::Bars(chart) => Chart::Bars(chart.height(height)),
            Chart::Bubbles(chart) => Chart::Bubbles(chart.height(height)),
            other => other,
        }
    }

    /// For a wallboard. The others fill what they are in, and a pie gets what there is of it.
    pub fn fill(self, room: Size<Pixels>) -> Chart {
        match self {
            Chart::Time(chart) => Chart::Time(chart.fill(room.height)),
            Chart::Bars(chart) => Chart::Bars(chart.fill(room.height)),
            Chart::Bubbles(chart) => Chart::Bubbles(chart.fill()),
            Chart::Pie(chart) => Chart::Pie(chart.fill(room)),
            other => other,
        }
    }

    fn picture(
        self,
        title: &str,
        notes: &[String],
        window: &mut Window,
        cx: &mut App,
    ) -> Option<String> {
        Some(match self {
            Chart::Time(chart) => chart.picture(title, notes, window, cx),
            Chart::Bars(chart) => chart.picture(title, notes, window, cx),
            Chart::Pie(chart) => chart.picture(title, notes, window, cx),
            Chart::Dots(chart) => chart.picture(title, notes, window, cx),
            // No report has bubbles.
            Chart::Bubbles(_) | Chart::Nothing => return None,
        })
    }
}

/// One report. [`Frame`] keeps it and does the rest.
pub trait ReportView: Sized + 'static {
    const REPORT: Report;
    /// Whether days without work make a difference, so someone can choose them.
    const HAS_DAYS_OFF: bool = true;
    const HAS_CHART: bool = true;
    /// Whether a click in the chart chooses something. See `press`.
    const CAN_PRESS: bool = false;
    /// Whether dragging over the chart chooses days. See `zoom`.
    const CAN_ZOOM: bool = false;
    /// What someone chose. Stored per board.
    type Options: Clone + Default + PartialEq + Serialize + DeserializeOwned + Send + 'static;
    type Numbers: Send + 'static;

    /// Opens with this instead of what was chosen last.
    fn choose(_: &mut Self::Options, _: &Subject) {}
    /// Which work items it is about.
    fn scope(_: &Self::Options) -> Scope {
        Scope::Board
    }
    /// Runs on another thread.
    fn compute(options: &Self::Options, known: &Known, now: DateTime<Utc>) -> Self::Numbers;
    fn missing(numbers: &Self::Numbers) -> Missing;
    /// What else someone has to know before they trust the numbers.
    fn notes(_: &Self::Numbers, _: &Known) -> Vec<String> {
        Vec::new()
    }
    /// What this shows, such as the name of the sprint. For the picture and the file.
    fn subject(_: &Self::Numbers) -> Option<String> {
        None
    }
    fn controls(
        options: &Self::Options,
        numbers: &Self::Numbers,
        known: &Known,
        frame: &WeakEntity<Frame<Self>>,
    ) -> Vec<AnyElement>;
    /// Above the chart.
    fn head(_: &Self::Numbers, _: &Known, _: &App) -> Option<AnyElement> {
        None
    }
    fn chart(
        options: &Self::Options,
        numbers: &Self::Numbers,
        known: &Known,
        state: &Entity<ChartState>,
    ) -> Chart;
    /// In the tile, below the chart.
    fn below(
        _: &Self::Options,
        _: &Self::Numbers,
        _: &Known,
        _: &WeakEntity<Frame<Self>>,
    ) -> Option<AnyElement> {
        None
    }
    /// Another chart in a tile of its own, with its name.
    fn second(
        _: &Self::Numbers,
        _: &Known,
        _: &Entity<ChartState>,
    ) -> Option<(SharedString, Chart)> {
        None
    }
    /// What a click on this place in the chart chooses. Without it, the click opens something.
    fn press(_: &Self::Numbers, _: Marked) -> Option<Box<Change<Self>>> {
        None
    }
    /// Someone dragged from the first of these days to the last one.
    fn zoom(_: &mut Self::Options, _: (NaiveDate, NaiveDate)) {}
    /// The queries of what someone chose that only Jira can answer.
    fn asks(_: &Self::Numbers) -> &[String] {
        &[]
    }
    /// The tables below the chart. All of them have the same columns.
    fn sections(numbers: &Self::Numbers, known: &Known) -> Vec<Section>;
    /// Where the points of the chart lead to, by their x.
    fn points(numbers: &Self::Numbers) -> Vec<(f64, Opens)>;
}

type Change<R> = dyn Fn(&mut <R as ReportView>::Options);

/// The name of a list. Two of them can have the same one, such as two people.
#[derive(Clone)]
pub struct Title {
    pub id: String,
    pub text: SharedString,
    /// What someone wants to know of it while it is folded, such as "4h left".
    pub detail: Option<String>,
    /// How many are to do, in progress and done, for a bar.
    pub progress: Option<[usize; 3]>,
}

/// A table below the chart.
pub struct Section {
    pub title: Option<Title>,
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
}

impl Section {
    /// Its work items, when each row is one.
    fn items(&self) -> Vec<u64> {
        let each = self.rows.iter().flat_map(|row| match &row.opens {
            Opens::Items(items) => &items[..],
            Opens::Sprint(_) | Opens::Search(_) | Opens::Point => &[],
        });
        each.copied().collect()
    }
}

#[derive(Clone)]
pub struct Column {
    pub name: SharedString,
    /// `None` takes the room that is left.
    pub width: Option<f32>,
    pub is_number: bool,
    /// Goes when there is little room.
    pub is_extra: bool,
}

impl Column {
    pub fn new(name: impl Into<SharedString>, width: Option<f32>) -> Column {
        Column {
            name: name.into(),
            width,
            is_number: false,
            is_extra: false,
        }
    }

    pub fn number(name: impl Into<SharedString>, width: f32) -> Column {
        Column {
            is_number: true,
            ..Column::new(name, Some(width))
        }
    }

    /// Whether this text can be too long for it, so it needs a tooltip.
    pub fn can_cut(&self, text: &str) -> bool {
        const SIGN: f32 = 7.;
        let room = self.width.map_or(ui::LONG_NAME, |it| (it / SIGN) as usize);
        text.len() >= room.min(ui::LONG_NAME)
    }

    pub fn extra(self) -> Column {
        Column {
            is_extra: true,
            ..self
        }
    }
}

pub struct Row {
    pub cells: Vec<Cell>,
    pub opens: Opens,
    /// The x of its point in the chart.
    pub at: Option<f64>,
    /// Of the rows above it.
    pub is_sum: bool,
}

pub enum Look {
    Plain,
    /// The way to open the row with the keyboard.
    Link,
    Type(WorkType),
    Status(StatusCategory),
    Priority(Priority),
    /// Good or bad news. Its text says which.
    Good,
    Bad,
}

pub struct Cell {
    pub text: SharedString,
    /// The same for a spreadsheet, when that can read it as a number or date.
    pub value: Option<String>,
    pub look: Look,
    /// A star, with what it means.
    pub star: Option<&'static str>,
}

impl Cell {
    pub fn new(text: impl Into<SharedString>, look: Look) -> Cell {
        Cell {
            text: text.into(),
            value: None,
            look,
            star: None,
        }
    }

    pub fn text(text: impl Into<SharedString>) -> Cell {
        Cell::new(text, Look::Plain)
    }

    /// Times go to a spreadsheet in hours.
    pub fn number(number: f64, unit: Unit) -> Cell {
        let value = match unit {
            Unit::Number | Unit::Days => number,
            Unit::Time { .. } => (number / 36.).round() / 100.,
        };
        Cell {
            value: Some(value.to_string()),
            ..Cell::text(unit.write(number))
        }
    }

    pub fn moment(at: DateTime<Utc>, zone: Tz) -> Cell {
        let at = at.with_timezone(&zone);
        Cell {
            value: Some(at.format("%Y-%m-%d %H:%M").to_string()),
            ..Cell::text(at.format("%-d %b %Y, %H:%M").to_string())
        }
    }

    fn plain(&self) -> Plain {
        match (&self.value, self.star) {
            (Some(value), _) => Plain::Value(value.clone()),
            (None, Some(star)) => Plain::Text(format!("{} ({star})", self.text)),
            (None, None) => Plain::Text(self.text.to_string()),
        }
    }
}

/// The names of the columns and then the rows, as they go to a spreadsheet.
fn plain_rows(sections: &[Section]) -> Vec<Vec<Plain>> {
    let Some(first) = sections.first() else {
        return Vec::new();
    };
    let has_titles = first.title.is_some();
    let name = |text: &str| Plain::Text(text.into());
    let head = has_titles.then(|| name("List")).into_iter();
    let head = head.chain(first.columns.iter().map(|it| name(&it.name)));
    let rows = sections.iter().flat_map(|section| {
        section.rows.iter().map(move |row| {
            let title = section.title.as_ref().map(|it| &it.text);
            let title = title.map(|title| Plain::Text(title.to_string()));
            let cells = row.cells.iter().map(Cell::plain);
            title.into_iter().chain(cells).collect()
        })
    });
    std::iter::once(head.collect()).chain(rows).collect()
}

/// A line of the page, below its head.
#[derive(Clone, Copy)]
enum Line {
    Chart,
    Title(usize),
    Columns(usize),
    Row(usize, usize),
}

/// A report that is worked out.
struct Worked<R: ReportView> {
    known: Arc<Known>,
    numbers: R::Numbers,
    sections: Vec<Section>,
    points: Vec<(f64, Opens)>,
    lines: Vec<Line>,
}

impl<R: ReportView> Worked<R> {
    /// With more lists than this only their names are there, until someone opens one.
    const MOST_OPEN: usize = 10;

    fn folds(&self) -> bool {
        self.sections.len() > Self::MOST_OPEN
    }
}

pub struct Frame<R: ReportView> {
    shell: WeakEntity<Shell>,
    copy: LocalCopy,
    board: String,
    source: Entity<Source>,
    area: Entity<BoardArea>,
    options: R::Options,
    /// Without the sprint that it was opened with, because that is only for this time.
    stored: R::Options,
    /// Stays on the screen until there is something newer.
    worked: Option<Worked<R>>,
    /// What that was made from, or what is being worked out now: which [`Known`], what was
    /// chosen, and the minute.
    asked: Option<(usize, R::Options, i64)>,
    list: ListState,
    chart: Entity<ChartState>,
    second: Entity<ChartState>,
    /// The ids of the titles of the lists that someone opened, when there are many.
    unfolded: HashSet<String>,
    /// How wide it was drawn.
    width: Rc<StdCell<Pixels>>,
    /// With `JIRST_TIMING=1`, prints how long after this moment the first chart is drawn.
    opened: Option<Instant>,
    is_offline: bool,
    /// It takes long enough to say so.
    is_slow: bool,
    _clock: Task<()>,
    _working: Task<()>,
    _listening: [Subscription; 4],
    _report: PhantomData<R>,
}

impl<R: ReportView> Frame<R> {
    /// For a button that goes when someone presses it.
    pub(super) fn focus_chart(&self, window: &mut Window, cx: &mut App) {
        self.chart.read(cx).focus_handle().focus(window, cx);
    }

    pub fn view(
        shell: &Shell,
        board: &str,
        about: Option<&Subject>,
        _: &mut Window,
        cx: &mut Context<Shell>,
    ) -> AnyView {
        let (this, area) = (cx.weak_entity(), shell.board_area.clone());
        let (copy, source) = (shell.copy.clone(), shell.reports.clone());
        let board = board.to_string();
        opened(&copy, R::REPORT);
        let stored = copy.store.borrow().as_ref().and_then(|store| {
            let stored = store.setting(&setting::<R>(&board)).ok().flatten()?;
            serde_json::from_str(&stored).ok()
        });
        let stored: R::Options = stored.unwrap_or_default();
        let mut options = stored.clone();
        match about {
            Some(Subject::Choices(chosen)) => {
                options = serde_json::from_str(chosen).unwrap_or(options);
            }
            Some(about) => R::choose(&mut options, about),
            None => {}
        }
        source.update(cx, |source, cx| source.ask_again(cx));
        let view = cx.new(|cx| {
            let chart = cx.new(|cx| ChartState::new(cx));
            let second = cx.new(|cx| ChartState::new(cx));
            let listening = [
                cx.observe(&source, |_, _, cx| cx.notify()),
                // It asks for what is new when it is drawn, so a hidden one does nothing.
                cx.observe(&area, |this: &mut Frame<R>, area, cx| this.news(&area, cx)),
                cx.observe(&chart, |_, _, cx| cx.notify()),
                cx.observe(&second, |_, _, cx| cx.notify()),
            ];
            let clock = cx.spawn(async move |this: WeakEntity<Frame<R>>, cx| {
                cx.background_executor().timer(SLOW).await;
                let _ = this.update(cx, |this, cx| {
                    this.is_slow = true;
                    cx.notify();
                });
                // "Now" goes on in a sprint that is running.
                loop {
                    cx.background_executor().timer(MINUTE).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        return;
                    }
                }
            });
            Frame {
                shell: this,
                copy,
                board,
                source,
                options,
                stored,
                worked: None,
                asked: None,
                list: ListState::new(0, ListAlignment::Top, px(400.)),
                chart,
                second,
                unfolded: HashSet::new(),
                width: Rc::new(StdCell::new(px(0.))),
                opened: env::var_os("JIRST_TIMING").map(|_| Instant::now()),
                is_offline: area.read(cx).is_offline(),
                area,
                is_slow: false,
                _clock: clock,
                _working: Task::ready(()),
                _listening: listening,
                _report: PhantomData,
            }
        });
        view.into()
    }

    fn news(&mut self, area: &Entity<BoardArea>, cx: &mut Context<Self>) {
        self.is_offline = area.read(cx).is_offline();
        cx.notify();
    }

    /// Someone chose something else.
    pub fn change(&mut self, change: impl Fn(&mut R::Options), cx: &mut Context<Self>) {
        change(&mut self.options);
        change(&mut self.stored);
        // Without it, only the next time is different.
        if let (Ok(options), Some(store)) = (
            serde_json::to_string(&self.stored),
            self.copy.store.borrow_mut().as_mut(),
        ) {
            let _ = store.set_setting(&setting::<R>(&self.board), &options);
        }
        cx.notify();
    }

    /// Has it worked out again when there is something new.
    fn follow(&mut self, cx: &mut Context<Self>) -> Option<Trouble> {
        let (board, scope) = (self.board.clone(), R::scope(&self.options));
        let latest = self
            .source
            .update(cx, |source, cx| source.latest(&board, scope, cx));
        let known = match latest {
            Ok(known) => known,
            Err(trouble) => return Some(trouble),
        };
        let now = Utc::now();
        // A sprint that goes on ends at this moment.
        let minute = now.timestamp() / 60;
        let asked = (Arc::as_ptr(&known) as usize, self.options.clone(), minute);
        if self.asked.as_ref() == Some(&asked) {
            return None;
        }
        let options = self.options.clone();
        self.asked = Some(asked);
        let working = cx.background_spawn(async move {
            let numbers = R::compute(&options, &known, now);
            let mut sections = R::sections(&numbers, &known);
            sections.retain(|section| !section.rows.is_empty());
            (known, numbers, sections)
        });
        self._working = cx.spawn(async move |this, cx| {
            let (known, numbers, sections) = working.await;
            let _ = this.update(cx, |this, cx| this.show(known, numbers, sections, cx));
        });
        None
    }

    fn show(
        &mut self,
        known: Arc<Known>,
        numbers: R::Numbers,
        sections: Vec<Section>,
        cx: &mut Context<Self>,
    ) {
        let asks = R::asks(&numbers).to_vec();
        let (area, board) = (self.area.clone(), self.board.clone());
        // It tells this page when there is news, so not while this is busy.
        cx.defer(move |cx| area.update(cx, |area, cx| area.ask_too(&board, asks, cx)));
        self.worked = Some(Worked {
            points: R::points(&numbers),
            known,
            numbers,
            sections,
            lines: Vec::new(),
        });
        self.lay_out(cx);
    }

    fn lay_out(&mut self, cx: &mut Context<Self>) {
        let Some(worked) = &mut self.worked else {
            return;
        };
        let folds = worked.folds();
        let mut lines = vec![Line::Chart];
        for (at, section) in worked.sections.iter().enumerate() {
            if let Some(title) = &section.title {
                lines.push(Line::Title(at));
                if folds && !self.unfolded.contains(&title.id) {
                    continue;
                }
            }
            lines.push(Line::Columns(at));
            lines.extend((0..section.rows.len()).map(|row| Line::Row(at, row)));
        }
        let top = self.list.logical_scroll_top();
        self.list.reset(lines.len());
        self.list.scroll_to(top);
        worked.lines = lines;
        cx.notify();
    }

    /// What a control needs to find more to choose from.
    pub fn place(&self, cx: &App) -> (LocalCopy, Entity<BoardArea>) {
        (self.copy.clone(), self.source.read(cx).area())
    }

    fn open(&self, opens: &Opens, window: &mut Window, cx: &mut App) {
        match opens {
            Opens::Items(items) => {
                let (shell, items) = (self.shell.clone(), items.clone());
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| shell.open_items(&items, window, cx));
                });
            }
            Opens::Search(jql) => {
                let (shell, jql) = (self.shell.clone(), jql.clone());
                let search = Search { jql, base: None };
                window.defer(cx, move |window, cx| {
                    let _ = shell.update(cx, |shell, cx| shell.search_for(search, window, cx));
                });
            }
            // Only a gadget has these.
            Opens::Point => {}
            Opens::Sprint(id) => {
                let to = Screen::Reports {
                    board: self.board.clone(),
                    report: Some(Report::Sprint),
                    about: Some(Subject::Sprint(*id)),
                };
                go(&self.shell, to, window, cx);
            }
        }
    }

    /// Several things can happen at the same moment. They are one point.
    fn open_point(&mut self, marked: Marked, window: &mut Window, cx: &mut Context<Self>) {
        let Some(worked) = &self.worked else { return };
        if let Some(change) = R::press(&worked.numbers, marked) {
            return self.change(change, cx);
        }
        let here = worked.points.iter().filter(|(x, _)| *x == marked.x);
        let mut items = Vec::new();
        for (_, opens) in here {
            match opens {
                Opens::Items(own) => items.extend(own),
                other => return self.open(other, window, cx),
            }
        }
        let mut seen = HashSet::new();
        items.retain(|item| seen.insert(*item));
        self.open(&Opens::Items(items), window, cx);
    }

    /// One work item, or a list of the ones that are one dot, with what the table says last about
    /// each: its time.
    fn open_dot(&self, items: &[u64], window: &mut Window, cx: &mut App) {
        let worked = match (&self.worked, items) {
            (Some(worked), [_, _, ..]) => worked,
            _ => return self.open(&Opens::Items(items.into()), window, cx),
        };
        let rows = worked.sections.iter().flat_map(|it| &it.rows);
        let own = |row: &&Row| match &row.opens {
            Opens::Items(own) => own.len() == 1 && items.contains(&own[0]),
            _ => false,
        };
        let lines = rows.filter(own).filter_map(|row| {
            let [key, summary, .., time] = &row.cells[..] else {
                return None;
            };
            let texts = [key, summary, time].map(|cell| cell.text.clone());
            Some((texts, row.opens.clone()))
        });
        let lines: Rc<[_]> = lines.collect();
        let columns = worked.sections.first().map(|it| &it.columns);
        let time = columns.and_then(|it| Some(it.last()?.name.clone()));
        let (title, all) = (work_items(items.len()), items.to_vec());
        let shell = self.shell.clone();
        let scroll = ScrollHandle::new();
        window.open_dialog(cx, move |dialog, window, cx| {
            let roles = cx.roles();
            let go = |to: Opens| {
                let shell = shell.clone();
                move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                    window.close_dialog(cx);
                    let (shell, to) = (shell.clone(), to.clone());
                    window.defer(cx, move |window, cx| {
                        let Opens::Items(items) = &to else { return };
                        let _ = shell.update(cx, |shell, cx| shell.open_items(items, window, cx));
                    });
                }
            };
            let rows = lines.iter().enumerate();
            let rows = rows.map(|(at, ([key, summary, time], opens))| {
                let row = h_flex()
                    .id(("in-dot", at))
                    .role(Role::Row)
                    .aria_label(format!("{key}, {summary}, {time}"))
                    .test_support()
                    .min_h_8()
                    .gap_3()
                    .text_sm()
                    .border_b_1()
                    .border_color(roles.line)
                    .child(
                        h_flex().w(px(112.)).flex_shrink_0().child(
                            Button::new(("open-in-dot", at))
                                .link()
                                .label(key.clone())
                                .on_open(go(opens.clone())),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(ui::name("name", summary.clone())),
                    )
                    .child(div().flex_shrink_0().child(time.clone()));
                follows_focus(("in-dot-row", at), row, &scroll, window, cx)
            });
            let rows: Vec<_> = rows.collect();
            let head = h_flex()
                .justify_between()
                .text_xs()
                .text_color(roles.text_muted)
                .child("Work item")
                .children(time.clone());
            let all = Button::new("list-dot")
                .label("Open in All work")
                .on_open(go(Opens::Items(all.clone())));
            dialog
                .bg(roles.menu)
                .title(title.clone())
                .entrance(DialogEntrance::None)
                .w(px(560.))
                .child(
                    v_flex()
                        .gap_2()
                        .child(head)
                        .child(
                            v_flex()
                                .mx_neg_1()
                                .child(
                                    v_flex()
                                        .id("in-dot-list")
                                        .role(Role::Table)
                                        .aria_label(title.clone())
                                        .test_support()
                                        .max_h(px(360.))
                                        // Room for the ring around a key.
                                        .px_1()
                                        .overflow_y_scroll()
                                        .track_scroll(&scroll)
                                        .children(rows),
                                )
                                .vertical_scrollbar(&scroll),
                        )
                        .child(h_flex().pt_2().justify_end().child(all)),
                )
        });
    }

    // Taking it somewhere else.

    /// Such as "Burndown chart, Sprint 12".
    fn full_name(&self) -> String {
        let worked = self.worked.as_ref();
        let subject = worked.and_then(|it| R::subject(&it.numbers));
        match subject {
            Some(subject) => format!("{}, {subject}", R::REPORT.name()),
            None => R::REPORT.name().into(),
        }
    }

    fn copied(&self, text: &'static str, cx: &mut App) {
        let done = Notification::success(text);
        let _ = self.shell.update(cx, |shell, cx| shell.notify(done, cx));
    }

    fn copy_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(worked) = &self.worked else { return };
        let chart = R::chart(&self.options, &worked.numbers, &worked.known, &self.chart);
        let notes = self.about_numbers(worked, cx).into_iter();
        let notes: Vec<_> = notes.map(|note| note.text.to_string()).collect();
        let Some(svg) = chart.picture(&self.full_name(), &notes, window, cx) else {
            return;
        };
        let renderer = cx.svg_renderer();
        let drawing = cx.background_spawn(async move { charts::png(&svg, &renderer) });
        cx.spawn(async move |this, cx| {
            let image = drawing.await;
            let _ = this.update(cx, |this, cx| match image {
                Some(image) => {
                    cx.write_to_clipboard(ClipboardItem::new_image(&image));
                    this.copied("Copied the chart as a picture", cx);
                }
                None => {
                    let failed = Notification::error("Jirst couldn't make a picture of this chart");
                    let _ = this.shell.update(cx, |shell, cx| shell.notify(failed, cx));
                }
            });
        })
        .detach();
    }

    fn copy_table(&mut self, cx: &mut Context<Self>) {
        let Some(worked) = &self.worked else { return };
        let text = for_clipboard(&plain_rows(&worked.sections));
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied("Copied the table", cx);
    }

    fn save_table(&mut self, cx: &mut Context<Self>) {
        let Some(worked) = &self.worked else { return };
        let rows = plain_rows(&worked.sections);
        // Signs that Windows doesn't allow in the name of a file.
        let name = self.full_name().replace(
            |it: char| it.is_control() || r#"<>:"/\|?*"#.contains(it),
            "-",
        );
        let folder = env::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let asking = cx.prompt_for_new_path(&folder, Some(&format!("{name}.csv")));
        let shell = self.shell.clone();
        cx.spawn(async move |_, cx| {
            let path = match asking.await {
                Ok(Ok(Some(path))) => path,
                // Someone cancelled it.
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(error)) => {
                    let _ = shell.update(cx, |shell, cx| not_saved(shell, &error, cx));
                    return;
                }
            };
            let writing = cx.background_spawn(async move {
                let mut file = std::io::BufWriter::new(std::fs::File::create(&path)?);
                write_table(&mut file, &rows)
            });
            let written = writing.await;
            let _ = shell.update(cx, |shell, cx| match written {
                Ok(()) => shell.notify(Notification::success("Saved the table"), cx),
                Err(error) => not_saved(shell, &error, cx),
            });
        })
        .detach();
    }

    pub(super) fn turn_day(&mut self, day: Weekday, cx: &mut Context<Self>) {
        let saved = match self.copy.store.borrow_mut().as_mut() {
            None => return,
            Some(store) => {
                let mut off = days_off(store, &self.board);
                match off.iter().position(|it| *it == day) {
                    Some(at) => drop(off.remove(at)),
                    None => off.push(day),
                }
                set_days_off(store, &self.board, &off)
            }
        };
        match saved {
            Ok(()) => self.source.update(cx, |source, cx| source.read_again(cx)),
            Err(error) => {
                let _ = self
                    .shell
                    .update(cx, |shell, cx| not_saved(shell, &error, cx));
            }
        }
    }

    #[cfg(test)]
    pub fn look<T>(&self, look: impl FnOnce(&R::Numbers, &R::Options, &Known) -> T) -> T {
        let worked = self.worked.as_ref().expect("it isn't worked out");
        look(&worked.numbers, &self.options, &worked.known)
    }

    #[cfg(test)]
    pub fn chart_focus(&self, cx: &App) -> gpui_kit::FocusHandle {
        self.chart.read(cx).focus_handle()
    }

    // How it looks.

    fn menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<R> {
        let this = cx.weak_entity();
        let (copy, board) = (self.copy.clone(), self.board.clone());
        let is_empty = self.worked.as_ref().is_none_or(|it| it.sections.is_empty());
        Button::new("more-report")
            .ghost()
            .icon(IconName::Ellipsis)
            .accessibility_label("More actions")
            .hint("More actions")
            .dropdown_menu(move |menu, window, cx| {
                type Act<R> = fn(&mut Frame<R>, &mut Window, &mut Context<Frame<R>>);
                let entry = |name: &'static str, act: Act<R>| {
                    let this = this.clone();
                    let item = PopupMenuItem::new(name).disabled(is_empty);
                    item.on_click(move |_, window, cx| {
                        let _ = this.update(cx, |this, cx| act(this, window, cx));
                    })
                };
                let store = copy.store.borrow();
                let off = store.as_ref().map(|store| days_off(store, &board));
                let off = off.unwrap_or_default();
                let this = this.clone();
                let days = move |menu: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
                    DAYS.into_iter().fold(menu, |menu, (day, name)| {
                        let this = this.clone();
                        let item = PopupMenuItem::new(name).checked(!off.contains(&day));
                        menu.item(item.on_click(move |_, _, cx| {
                            let _ = this.update(cx, |this, cx| this.turn_day(day, cx));
                        }))
                    })
                };
                menu.when(R::HAS_CHART, |menu| {
                    menu.item(entry("Copy as picture", Frame::copy_picture))
                })
                .item(entry("Copy as table", |this, _, cx| this.copy_table(cx)))
                .item(entry("Save as CSV…", |this, _, cx| this.save_table(cx)))
                .when(R::HAS_DAYS_OFF, |menu| {
                    menu.separator()
                        .submenu("Working days of this board", window, cx, days)
                })
            })
    }

    fn head(&self, cx: &mut Context<Self>) -> AnyElement {
        let back = Button::new("to-reports")
            .ghost()
            .small()
            .icon(IconName::ArrowLeft)
            .label("Reports")
            .on_click(cx.listener(|this, _, window, cx| {
                let to = Screen::Reports {
                    board: this.board.clone(),
                    report: None,
                    about: None,
                };
                go(&this.shell, to, window, cx);
            }));
        let name = R::REPORT.name();
        let title = div()
            .id("report-title")
            .role(Role::Heading)
            .aria_label(name)
            .test_support()
            .flex_shrink_0()
            .child(name);
        let history = self.worked.as_ref().and_then(|it| self.history_note(it));
        let history = notes_below(history.into_iter().collect(), cx);
        let this = cx.weak_entity();
        let controls = self
            .worked
            .as_ref()
            .map(|worked| R::controls(&self.options, &worked.numbers, &worked.known, &this));
        v_flex()
            .flex_shrink_0()
            .px_4()
            .pt_1()
            .pb_3()
            .gap_1()
            .child(
                h_flex()
                    .ml(px(-8.))
                    .child(back)
                    // It goes by itself, and the chart shouldn't move then.
                    .child(div().flex_1().min_w_0().pt_2().children(history))
                    // Not next to the choices, because they wrap in a narrow window.
                    .child(self.menu(cx)),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_x_4()
                    .gap_y_2()
                    .justify_between()
                    .child(ui::title(title))
                    // They stay together when they don't fit next to the name.
                    .child(
                        h_flex()
                            .max_w_full()
                            .flex_wrap()
                            .gap_x_4()
                            .gap_y_2()
                            .children(controls.into_iter().flatten()),
                    ),
            )
            .into_any_element()
    }

    fn ask_again(cx: &mut Context<Self>) -> Button {
        let again = cx.listener(|this, _, _, cx| {
            this.source.update(cx, |source, cx| source.ask_again(cx));
        });
        Button::new("ask-again").label("Ask again").on_click(again)
    }

    /// What has to be known before someone trusts the numbers.
    fn about_numbers(&self, worked: &Worked<R>, cx: &mut Context<Self>) -> Vec<Note> {
        let mut notes: Vec<_> = self.history_note(worked).into_iter().collect();
        notes.extend(self.lasting_notes(worked, cx));
        notes
    }

    fn history_note(&self, worked: &Worked<R>) -> Option<Note> {
        let missing = R::missing(&worked.numbers).history;
        let text = history_text(missing, self.is_offline, "This report");
        (missing > 0).then(|| note(text, "", self.is_offline))
    }

    fn lasting_notes(&self, worked: &Worked<R>, cx: &mut Context<Self>) -> Vec<Note> {
        let mut notes = Vec::new();
        if let Some(trouble) = self
            .source
            .read(cx)
            .trouble(&self.board, &R::scope(&self.options))
        {
            let detail = match trouble {
                Trouble::Broken(reason) => reason.as_str(),
                _ => "Jira has to answer the filter of this board first.",
            };
            notes.push(note("This report misses the last changes", detail, true));
        }
        if let Some(reason) = self.area.read(cx).failure() {
            let text = "Jirst couldn't refresh this board. It may be out of date.";
            notes.push(note(text, reason, true));
        }
        let not_copied = R::missing(&worked.numbers).not_copied;
        if not_copied > 0 {
            notes.push(note(
                format!("{} not counted", work_items(not_copied)),
                "They are in a space that Jirst doesn't copy.",
                true,
            ));
        }
        let known = &worked.known;
        let found = known.found.as_ref();
        if let Some(found) = found.filter(|_| known.problem.is_none()) {
            if !found.complete {
                let here = thousands(known.items.len() as u64);
                let text = format!("This counts only the first {here} work items that Jira found");
                let why = match found.failed {
                    true => "Jira stopped halfway. Ask again for the rest.",
                    false => "",
                };
                notes.push(note(text, why, true));
            }
            if found.only_copied_spaces && !matches!(known.source, Some(OneSpace(_))) {
                notes.push(note("Only the spaces you copied are here", "", false));
            }
        }
        let own = R::notes(&worked.numbers, known).into_iter();
        notes.extend(own.map(|text| note(text, "", false)));
        if self.source.read(cx).is_asking() {
            notes.push(note("Jira is answering this", "", false));
        } else if let Some(AnsweredBy::Jira { part, at }) = found.map(|it| &it.by) {
            let detail = format!("Jirst can't answer this part itself: {part}");
            let text = format!("Jira answered this {}", ago(*at, Utc::now()));
            notes.push(Note {
                button: (!self.is_offline).then(|| Self::ask_again(cx).link().xsmall()),
                ..note(text, &detail, false)
            });
        }
        notes
    }

    /// Whether the query of the report is what is wrong.
    fn has_problem(&self) -> bool {
        let worked = self.worked.as_ref();
        worked.is_some_and(|it| it.known.problem.is_some())
    }

    /// Instead of the chart and the table.
    fn nothing(&self, trouble: Option<Trouble>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let waits = |text| match self.is_offline {
            true => "It needs a connection once.",
            false => text,
        };
        let has_history = |worked: &Worked<R>| {
            let missing = R::missing(&worked.numbers).history;
            missing == 0 || worked.known.past.has_history()
        };
        let mut button = None;
        let problem = self.worked.as_ref().and_then(|it| it.known.problem.clone());
        if let Some((title, text)) = problem
            && matches!(trouble, None | Some(Trouble::Reading | Trouble::Asking))
        {
            let source = self.source.read(cx);
            if source.is_asking() {
                return Some(nothing_here(ASKING.0, ASKING.1.into(), None));
            }
            let can_ask = source.has_failed() && !self.is_offline;
            let again = can_ask.then(|| Self::ask_again(cx).small());
            return Some(nothing_here(title, text, again));
        }
        let (title, text) = match (&self.worked, trouble) {
            // Nothing is known about what someone chose now, so the old numbers would mislead.
            (_, Some(Trouble::NoBoard | Trouble::AskJira))
                if self.area.read(cx).failure().is_some() =>
            {
                return refused(&self.area, cx);
            }
            (_, Some(Trouble::NoBoard)) => (
                "Getting this board from Jira",
                waits("Its reports show up in a moment.").to_string(),
            ),
            (_, Some(Trouble::AskJira)) => (
                "Jira has to answer the filter of this board",
                waits("This report shows up as soon as it did.").to_string(),
            ),
            (_, Some(Trouble::Broken(reason))) => {
                let again = Button::new("try-again").label("Try again");
                button = Some(again.on_click(cx.listener(|this, _, _, cx| {
                    this.source.update(cx, |source, cx| source.read_again(cx));
                })));
                ("Jirst can't read its copy of this board", reason)
            }
            (_, Some(Trouble::Asking)) => (ASKING.0, ASKING.1.into()),
            (Some(worked), _) if has_history(worked) => return None,
            (Some(_), _) => (
                "Reading the history of your work items",
                waits("This report shows up as soon as some of it is here.").to_string(),
            ),
            // Too short to say anything about.
            (None, None | Some(Trouble::Reading)) if !self.is_slow => {
                return Some(div().into_any_element());
            }
            (None, None | Some(Trouble::Reading)) => (
                "Working out this report",
                "This takes longer on a board with a lot of work.".into(),
            ),
        };
        Some(nothing_here(title, text, button))
    }

    fn line(&self, at: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let line = self.worked.as_ref().and_then(|worked| {
            let line = *worked.lines.get(at)?;
            Some((worked, line))
        });
        let Some((worked, line)) = line else {
            return div().into_any_element();
        };
        let roles = cx.roles();
        let is_roomy =
            |section: usize| self.width.get() >= roomy(&worked.sections[section].columns);
        match line {
            Line::Chart => {
                let this = cx.weak_entity();
                let chart = R::chart(&self.options, &worked.numbers, &worked.known, &self.chart);
                let zoomed = this.clone();
                let chart = match chart {
                    Chart::Dots(chart) if R::CAN_ZOOM => {
                        Chart::Dots(chart.on_days(move |days, _, cx| {
                            let _ = zoomed.update(cx, |this, cx| {
                                this.change(|options| R::zoom(options, days), cx);
                            });
                        }))
                    }
                    chart => chart,
                };
                let below = R::below(&self.options, &worked.numbers, &worked.known, &this);
                let second = R::second(&worked.numbers, &worked.known, &self.second);
                let draw = |chart: Chart| {
                    let (this, dots) = (this.clone(), this.clone());
                    let open = move |marked, window: &mut Window, cx: &mut App| {
                        let _ = this.update(cx, |this, cx| this.open_point(marked, window, cx));
                    };
                    let opens = R::CAN_PRESS || !worked.points.is_empty();
                    chart.on_open(opens.then_some(open), move |dot, window, cx| {
                        let _ = dots.update(cx, |it, cx| it.open_dot(&dot.items, window, cx));
                    })
                };
                let shadow = raised_shadow(cx);
                let radius = cx.theme().radius_lg;
                let tile = || {
                    let tile = v_flex().p_4().gap_3().rounded(radius);
                    tile.bg(roles.raised).shadow(shadow.clone())
                };
                let second = second.map(|(name, chart)| {
                    let title = div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(name);
                    tile().child(title).child(draw(chart))
                });
                let tile = tile().child(draw(chart)).children(below);
                v_flex()
                    .px_4()
                    // Room for the shadow, which the list would cut off.
                    .pt_0p5()
                    .pb_4()
                    .gap_4()
                    .children(R::head(&worked.numbers, &worked.known, cx))
                    .when(R::HAS_CHART, |page| page.child(tile))
                    .children(second)
                    .into_any_element()
            }
            Line::Title(section) => {
                let is_roomy = is_roomy(section);
                let section = &worked.sections[section];
                let Some(Title {
                    id,
                    text: title,
                    detail,
                    progress,
                }) = section.title.clone()
                else {
                    return div().into_any_element();
                };
                let folds = worked.folds();
                let is_open = !folds || self.unfolded.contains(&id);
                let items = section.items();
                let count = work_items(items.len());
                let count = match detail {
                    Some(detail) => format!("{count}, {detail}"),
                    None => count,
                };
                let list = (!items.is_empty()).then(|| {
                    Button::new(SharedString::from(format!("list-{at}-{title}")))
                        .link()
                        .small()
                        .label("Open in All work")
                        .accessibility_label(format!("{title}: open in All work"))
                        .on_open(cx.listener(move |this, _, window, cx| {
                            let (shell, items) = (this.shell.clone(), items.clone());
                            window.defer(cx, move |window, cx| {
                                let _ = shell.update(cx, |shell, cx| {
                                    shell.list_items(&items, window, cx);
                                });
                            });
                        }))
                });
                let name = div()
                    .id(SharedString::from(format!("title-{at}")))
                    .role(Role::Heading)
                    .aria_label(format!("{title}: {count}"))
                    .test_support()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title.clone());
                let name = match folds {
                    false => name.into_any_element(),
                    true => {
                        let icon = match is_open {
                            true => IconName::ChevronDown,
                            false => IconName::ChevronRight,
                        };
                        let act = if is_open { "Close" } else { "Open" };
                        Button::new(SharedString::from(format!("fold-{at}")))
                            .ghost()
                            .small()
                            .ml(px(-8.))
                            .min_w_0()
                            .flex_shrink(1.)
                            .accessibility_label(format!("{act} {title}"))
                            .aria_expanded(is_open)
                            .child(Icon::new(icon).xsmall())
                            .child(name)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.unfolded.remove(&id) {
                                    this.unfolded.insert(id.clone());
                                }
                                this.lay_out(cx);
                            }))
                            .into_any_element()
                    }
                };
                h_flex()
                    .px_4()
                    // Closed ones are a list by themselves.
                    .when(folds, |line| line.py_0p5())
                    .when(!folds, |line| line.pt_4().pb_1())
                    .gap_2()
                    .items_center()
                    .child(name)
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(roles.text_muted)
                            .child(count),
                    )
                    .child(div().flex_1())
                    // Below each other, so they can be compared.
                    .children(progress.filter(|_| is_roomy).map(|counts| {
                        let id = SharedString::from(format!("progress-{at}"));
                        let bar = progress_bar(id, counts, cx);
                        div().w_24().mr_4().flex_shrink_0().child(bar)
                    }))
                    .children(list)
                    .into_any_element()
            }
            Line::Columns(at) => {
                let is_roomy = is_roomy(at);
                let columns = worked.sections[at].columns.iter();
                let columns = columns.filter(|column| is_roomy || !column.is_extra);
                let columns = columns.enumerate().map(|(n, column)| {
                    let name = column.name.clone();
                    sized(column)
                        .id(SharedString::from(format!("column-{at}-{n}")))
                        .role(Role::ColumnHeader)
                        .aria_label(name.clone())
                        .child(div().w_full().truncate().child(name.clone()))
                        .when(column.can_cut(&name), |cell| {
                            cell.tooltip(move |window, cx| {
                                Tooltip::new(name.clone()).build(window, cx)
                            })
                        })
                });
                h_flex()
                    .mx_4()
                    .h_7()
                    .px_2()
                    .gap_3()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(roles.text_muted)
                    .border_b_1()
                    .border_color(roles.line)
                    .children(columns)
                    .into_any_element()
            }
            Line::Row(section, row) => {
                let marked = |chart: &Entity<ChartState>| chart.read(cx).marked(window);
                let marked = marked(&self.second).or_else(|| marked(&self.chart));
                let marked = marked.map(|it| it.x);
                self.row(worked, (section, row), marked, is_roomy(section), cx)
            }
        }
    }

    fn row(
        &self,
        worked: &Worked<R>,
        (section, at): (usize, usize),
        marked: Option<f64>,
        is_roomy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = cx.roles();
        let section_at = section;
        let section = &worked.sections[section];
        let row = &section.rows[at];
        let can_open = !row.opens.is_nothing();
        let is_marked = row.at.is_some() && row.at == marked;
        let both = section.columns.iter().zip(&row.cells);
        let cells = both.filter(|(column, _)| is_roomy || !column.is_extra);
        let cells: Vec<AnyElement> = cells
            .enumerate()
            .map(|(n, (column, cell))| {
                let opens = row.opens.clone();
                sized(column)
                    .child(self.cell((n, column), cell, opens, is_roomy, cx))
                    .into_any_element()
            })
            .collect();
        let label = section.columns.iter().zip(&row.cells);
        let label = label.filter(|(_, cell)| !cell.text.is_empty());
        let label = label.map(|(column, cell)| match (column.is_number, cell.star) {
            (true, _) => format!("{}: {}", column.name, cell.text),
            (_, Some(star)) => format!("{}, {star}", cell.text),
            _ => cell.text.to_string(),
        });
        let label = label.collect::<Vec<_>>().join(", ");
        let (opens, is_sum) = (row.opens.clone(), row.is_sum);
        let row = h_flex()
            .id(SharedString::from(format!("row-{section_at}-{at}")))
            .role(Role::Row)
            .aria_label(label)
            .aria_selected(is_marked)
            .test_support();
        row.mx_4()
            .min_h_8()
            .px_2()
            .gap_3()
            .text_sm()
            .border_b_1()
            .border_color(roles.line)
            .when(is_sum, |row| row.font_weight(FontWeight::SEMIBOLD))
            .when(is_marked, |row| row.bg(roles.selected))
            .when(can_open, |row| {
                row.cursor_pointer()
                    .when(!is_marked, |row| row.hover(|row| row.bg(roles.hover)))
                    .on_open(cx.listener(move |this, _, window, cx| {
                        this.open(&opens, window, cx);
                    }))
            })
            .children(cells)
            .into_any_element()
    }

    fn cell(
        &self,
        (at, column): (usize, &Column),
        cell: &Cell,
        opens: Opens,
        is_roomy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = cx.roles();
        let text = cell.text.clone();
        let cut = |text: SharedString| {
            let all = text.clone();
            div()
                .id(("cell", at))
                .min_w_0()
                // Without room it goes on below.
                .when(is_roomy, |cell| cell.truncate())
                .when(!is_roomy, |cell| cell.py_1().whitespace_normal())
                .child(text)
                .when(column.can_cut(&all), |line| {
                    line.tooltip(move |window, cx| Tooltip::new(all.clone()).build(window, cx))
                })
        };
        let content = match &cell.look {
            Look::Plain => cut(text).into_any_element(),
            Look::Good => cut(text).text_color(roles.success).into_any_element(),
            Look::Bad => cut(text).text_color(roles.danger).into_any_element(),
            Look::Link if opens.is_nothing() => cut(text).into_any_element(),
            Look::Link => Button::new(("open", at))
                .link()
                .min_w_0()
                .max_w_full()
                .when(column.can_cut(&text), |button| button.tooltip(text.clone()))
                .child(div().min_w_0().truncate().child(text))
                .on_open(cx.listener(move |this, _, window, cx| {
                    // The row would open it too.
                    cx.stop_propagation();
                    this.open(&opens, window, cx);
                }))
                .into_any_element(),
            Look::Type(kind) => h_flex()
                .min_w_0()
                .gap_1p5()
                .child(kind.icon(cx).flex_shrink_0())
                .child(cut(text))
                .into_any_element(),
            Look::Status(category) => Lozenge::new(text, *category).into_any_element(),
            Look::Priority(priority) => h_flex()
                .min_w_0()
                .gap_1p5()
                .child(priority.icon(cx).flex_shrink_0())
                .child(cut(text))
                .into_any_element(),
        };
        let star = cell.star.map(|star| {
            div()
                .id("star")
                .flex_shrink_0()
                .role(Role::Image)
                .aria_label(star)
                .tooltip(move |window, cx| Tooltip::new(star).build(window, cx))
                .child(
                    Icon::new(IconName::Star)
                        .size_3()
                        .text_color(roles.text_muted),
                )
                .test_support()
        });
        h_flex()
            .min_w_0()
            .max_w_full()
            .gap_1()
            .child(content)
            .children(star)
            .into_any_element()
    }
}

fn note(text: impl Into<SharedString>, detail: &str, is_problem: bool) -> Note {
    Note {
        text: text.into(),
        detail: detail.to_string().into(),
        is_problem,
        button: None,
    }
}

/// Why `what` can change by itself.
pub fn history_text(missing: usize, is_offline: bool, what: &str) -> String {
    match is_offline {
        true => format!(
            "The history of {} isn't here yet. It needs a connection.",
            work_items(missing)
        ),
        false => format!(
            "Reading the history of {} more {}. {what} may change.",
            thousands(missing as u64),
            if missing == 1 {
                "work item"
            } else {
                "work items"
            }
        ),
    }
}

/// The width that shows all columns, and still something of the one that takes what is left.
pub fn roomy(columns: &[Column]) -> Pixels {
    let fixed = columns.iter().filter_map(|it| it.width).sum::<f32>();
    let between = 12. * columns.len().saturating_sub(1) as f32;
    // Twice the space beside the table, and beside its rows.
    px(fixed + between + 48. + 180.)
}

/// The columns of a list of work items, for [`item_cells`].
pub fn item_columns() -> Vec<Column> {
    vec![
        Column::new("Key", Some(112.)),
        Column::new("Summary", None),
        Column::new("Work type", Some(112.)).extra(),
        Column::new("Priority", Some(96.)).extra(),
        Column::new("Status", Some(120.)),
    ]
}

/// What a list says about a work item. `status` is the id of the one it had then, or else it is
/// the one of now.
pub fn item_cells(id: u64, status: Option<&str>, known: &Known) -> Vec<Cell> {
    let names = &known.names;
    let Some(item) = known.index.item(id) else {
        return item_columns().iter().map(|_| Cell::text("")).collect();
    };
    let kind = item.first("issuetype").map(|it| {
        let now = names.work_type(&it.id).map(|it| it.name.to_string());
        now.unwrap_or_else(|| it.name.to_string())
    });
    let priority = item.first("priority").map(|it| {
        let look = names.priority_level(&it.id);
        let look = look.map_or(Look::Plain, |at| Look::Priority(Priority::ALL[at]));
        Cell::new(it.name.to_string(), look)
    });
    let status = status.or_else(|| Some(&*item.first("status")?.id));
    let status = status.and_then(|id| {
        let category = StatusCategory::of(names.status_category(id));
        let name = names.status_name(id)?.to_string();
        Some(Cell::new(name, Look::Status(category)))
    });
    vec![
        Cell::new(shown_key(&item.key), Look::Link),
        Cell::text(summary(item)),
        Cell::new(kind.unwrap_or_default(), Look::Type(work_type(item, names))),
        priority.unwrap_or_else(|| Cell::text("")),
        status.unwrap_or_else(|| Cell::text("")),
    ]
}

fn setting<R: ReportView>(board: &str) -> String {
    format!("{OPTIONS}{board}.{:?}", R::REPORT)
}

const ASKING: (&str, &str) = (
    "Jira is answering the query of this report",
    "It shows up as soon as the answer is here.",
);

/// Says why there is nothing on the page.
pub(super) fn nothing_here(
    title: &'static str,
    text: String,
    button: Option<Button>,
) -> AnyElement {
    let label = format!("{title}. {text}");
    let header = EmptyHeader::new()
        .title(EmptyTitle::new().child(title))
        .description(EmptyDescription::new().child(text));
    div()
        .id("nothing")
        .role(Role::Group)
        .aria_label(label)
        .test_support()
        .size_full()
        .child(Empty::new().header(header).children(button))
        .into_any_element()
}

/// When Jira didn't give this board.
pub(super) fn refused(area: &Entity<BoardArea>, cx: &App) -> Option<AnyElement> {
    let reason = area.read(cx).failure()?.to_string();
    let area = area.clone();
    let again = Button::new("try-again").label("Try again");
    let again = again.on_click(move |_, _, cx| area.update(cx, |area, cx| area.try_again(cx)));
    let title = "Jirst couldn't get this board from Jira";
    Some(nothing_here(title, reason, Some(again)))
}

fn not_saved(shell: &Shell, reason: &dyn std::fmt::Display, cx: &mut Context<Shell>) {
    let message = Notification::error(reason.to_string()).title("This isn't saved");
    shell.notify(message, cx);
}

/// The room of a cell.
pub fn sized(column: &Column) -> Div {
    let cell = h_flex().min_w_0();
    let cell = match column.width {
        // A board can have more columns than fit.
        Some(width) if column.is_number => cell.w(rems(width / 16.)),
        Some(width) => cell.w(rems(width / 16.)).flex_shrink_0(),
        None => cell.flex_1(),
    };
    cell.when(column.is_number, |cell| cell.justify_end().text_right())
}

/// A name with a button that shows what is chosen, and opens the other choices.
pub fn picker<R: ReportView, T: Clone + PartialEq + 'static>(
    id: &'static str,
    label: &'static str,
    all: Vec<(SharedString, T)>,
    now: &T,
    set: fn(&mut R::Options, T),
    frame: &WeakEntity<Frame<R>>,
) -> AnyElement {
    let text = all.iter().find(|(_, value)| value == now);
    let text = text.map(|(text, _)| text.clone()).unwrap_or_default();
    let (frame, now) = (frame.clone(), now.clone());
    let button = Button::new(id)
        .max_w(px(260.))
        .accessibility_label(format!("{label}: {text}"))
        .disabled(all.len() < 2)
        .child(div().min_w_0().truncate().child(text.clone()))
        .child(Icon::new(IconName::ChevronDown).xsmall())
        .hint(ui::if_long(&text))
        .dropdown_menu(move |menu, _, _| {
            let menu = menu.scrollable(true).max_h(px(400.)).max_w(px(360.));
            all.iter().fold(menu, |menu, (text, value)| {
                let (frame, value) = (frame.clone(), value.clone());
                let item = PopupMenuItem::new(text.clone()).checked(value == now);
                menu.item(item.on_click(move |_, _, cx| {
                    let value = value.clone();
                    let _ = frame.update(cx, |frame, cx| {
                        frame.change(|options| set(options, value.clone()), cx);
                    });
                }))
            })
        });
    h_flex()
        .gap_2()
        .text_sm()
        .child(label)
        .child(button)
        .into_any_element()
}

impl<R: ReportView> Render for Frame<R> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let trouble = self.follow(cx);
        if self.worked.is_some()
            && let Some(opened) = self.opened.take()
        {
            window.on_next_frame(move |_, _| {
                println!("report drawn after {} ms", opened.elapsed().as_millis());
            });
        }
        let notes = self.worked.as_ref();
        let notes = notes.map(|worked| self.lasting_notes(worked, cx));
        let notes = notes.and_then(|notes| notes_below(notes, cx));
        let nothing = self.nothing(trouble, cx);
        let (width, this) = (self.width.clone(), cx.weak_entity());
        let page = v_flex()
            .id("report")
            .role(Role::Group)
            .aria_label(R::REPORT.name())
            .test_support()
            .size_full()
            .on_prepaint(move |bounds, _, cx| {
                let old = width.replace(bounds.size.width);
                if old != bounds.size.width {
                    let this = this.clone();
                    cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
                }
            })
            .child(self.head(cx));
        match nothing {
            Some(nothing) => page
                .children(notes.filter(|_| self.has_problem()))
                .child(div().flex_1().min_h_0().child(nothing)),
            None => {
                let lines = list(
                    self.list.clone(),
                    cx.processor(|this, at, window: &mut Window, cx| {
                        // Otherwise it is as wide as its text.
                        v_flex()
                            .w_full()
                            .child(this.line(at, window, cx))
                            .into_any_element()
                    }),
                );
                let lines = div()
                    .id("rows")
                    .role(Role::Table)
                    .aria_label(R::REPORT.name())
                    .flex_1()
                    .min_h_0()
                    .child(lines.size_full());
                page.children(notes)
                    .child(lines.vertical_scrollbar(&self.list))
            }
        }
    }
}
